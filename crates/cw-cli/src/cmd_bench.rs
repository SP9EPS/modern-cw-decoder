//! `cw-cli bench`: quality table for a decoder on the synthetic-v1 suite.

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{
    bootstrap_ratio_ci, callsign_candidates, callsign_hits, callsign_precision,
    precision_at_coverage, CerAccum,
};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::bench::{
    bench_scenario, bench_silence_scenario, BenchCond, BENCH_CONDS, BENCH_SEED, BENCH_SNRS,
    BENCH_WPMS,
};
use cw_sim::render::render;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Default neural model of `bench` (kept equal to the default model of the wide-band tools, which
/// a test in the data-tools crate checks).
pub const DEFAULT_MODEL_DIR: &str = "models/cw-v1-s-v7";

const SILENCE_CLIPS: u32 = 10;
/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// Coverages of the callsign precision-versus-coverage measure (T11.6).
pub(crate) const COVERAGES: [f64; 3] = [0.5, 0.8, 1.0];

impl BenchArgs {
    /// The file of `--active-calls`, checked (see [`crate::engine_args::active_calls`]).
    pub(crate) fn active_list(&self) -> Result<Option<PathBuf>> {
        crate::engine_args::active_calls(self.active_calls.as_deref(), self.scp.is_some())
    }

    /// The callsign tracker settings given on the command line.
    pub(crate) fn tracker_config(&self) -> cw_lang::calltracker::TrackerConfig {
        cw_lang::calltracker::TrackerConfig {
            min_conf: self.tracker.tracker_min_conf,
            max_freq_diff_hz: self.tracker.tracker_freq_hz,
            max_gap_s: self.tracker.tracker_gap_s,
            report_numbers: false,
        }
    }

    /// `Some(true)`, `Some(false)` or `None` (mode default) from the capture flags.
    pub(crate) fn capture_override(&self) -> Option<bool> {
        if self.afc_capture {
            Some(true)
        } else if self.no_afc_capture {
            Some(false)
        } else {
            None
        }
    }
}

impl BenchArgs {
    /// Clips per cell as `bench` measures them (`--quick` means 2; at least 1).
    pub fn clips_per_cell(&self) -> u32 {
        if self.quick { 2 } else { self.clips }.max(1)
    }

    /// Whether `--auto-tune` was given (the decoder finds the signal instead of a fixed channel).
    pub fn auto_tune(&self) -> bool {
        self.auto_tune
    }
}

/// Arguments of `bench`.
#[derive(Args)]
pub struct BenchArgs {
    /// Benchmark suite.
    #[arg(long, default_value = "synthetic-v1")]
    pub suite: String,
    /// Decoder to measure (classic or neural).
    #[arg(long, default_value = "classic")]
    decoder: String,
    /// Model directory for `--decoder neural` (default: the product's default model).
    #[arg(long, default_value = DEFAULT_MODEL_DIR)]
    model: PathBuf,
    /// Clips per cell.
    #[arg(long, default_value_t = 10)]
    clips: u32,
    /// First clip index (`pileup-v1`/`pileup-v2`, `pause-v1`, `stress-v1`, and the context suites
    /// with `--context`; tune only on indices >= 1000, SPEC §11).
    #[arg(long, default_value_t = 0)]
    pub clip_start: u32,
    /// Tracker options (multi-channel suites).
    #[command(flatten)]
    pub tracker: TrackerArgs,
    /// Shortcut for --clips 2.
    #[arg(long)]
    pub(crate) quick: bool,
    /// Let the detector find the signal (Single mode) instead of a fixed channel.
    #[arg(long)]
    pub(crate) auto_tune: bool,
    /// Force AFC capture mode on (default: on in single/multi, off in fixed).
    #[arg(long, conflicts_with = "no_afc_capture")]
    pub(crate) afc_capture: bool,
    /// Force AFC capture mode off (for comparisons with older results).
    #[arg(long)]
    pub(crate) no_afc_capture: bool,
    /// Comma-separated conditions (awgn,hand,qsb,qrm,qrn,rx); for `stress-v1` the groups
    /// (speed,gap,detune,text,qrm,stream); for `clean-v1` an informational list of noise
    /// conditions in dB or `none` (`50,55,none`); default all.
    #[arg(long)]
    pub conds: Option<String>,
    /// Measure with the comfort noise of the feature path (SPEC §8.7) switched off (T21.2); the
    /// result JSON then has `"comfort_noise": false`.
    #[arg(long)]
    pub(crate) no_comfort_noise: bool,
    /// Rule against invented prosigns and `<ERR>` (T21.22), off by default; every engine of
    /// the run gets it (suites that build their own decoder, such as `callrep-v1`, do not).
    #[command(flatten)]
    pub prosign: crate::engine_args::ProsignArgs,
    /// Copy guard of multi mode (T26.3), off by default; every multi-mode engine of the run gets
    /// it (suites that decode in other modes ignore it).
    #[command(flatten)]
    pub guard: crate::engine_args::CopyGuardArgs,
    /// Interference guard of multi mode (T31.2), off by default; every multi-mode engine of the
    /// run gets it (suites that decode in other modes ignore it).
    #[command(flatten)]
    pub qrn_guard: crate::engine_args::QrnGuardArgs,
    /// Only `--suite ragchew-open-v1-draft`, not with `--tune` (T47 preparation): silence before
    /// the first mark of every clip, 0 to 20 seconds (default: the 1.5 s of the suite, which leaves
    /// every clip as it is without this option). The text, the keying and the noise seed of a clip
    /// are the same; only the lead-in changes, so the clip is longer or shorter by the difference
    /// (the noise under the keying is then another stretch of the same noise stream). `--out`
    /// records the value; other suites refuse the option.
    #[arg(long, value_name = "SECONDS")]
    pub lead_in_s: Option<f64>,
    /// Only `--suite ragchew-open-v1-draft`, not with `--tune` (T47.17): rotate the phase of the
    /// lead-in over the clips. The lead-in of a clip is `base + 0.004 * (clip mod 4)` seconds,
    /// where `base` is `--lead-in-s` if given, else the 1.5 s of the suite and `clip` is the clip's
    /// index in its cell (counted from `--clip-start`); the four phases are the four 4 ms offsets
    /// of the 16 ms output frame. Without this option nothing changes. `--out` records
    /// `lead_in_rotate: true`; other suites refuse the option.
    #[arg(long)]
    pub lead_in_rotate: bool,
    /// Only `--suite ragchew-open-v1-draft` with `--context`, not with `--tune` (T74.5): the clips with other texts, for a language that the suite does
    /// not have. A few sentences a line, joined by `=`, with the slots of the suite (`{name}`, `{myqth}`, `{rst}`, ...); lines with `#` are left out.
    /// The speeds, the SNRs and the seeds of the clips stay.
    #[arg(long, value_name = "FILE")]
    pub open_texts: Option<PathBuf>,
    /// Write the result JSON here.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// `pause-v1`, `pileup-v1`, `pileup-v2`, `dxpile-v1-draft`, `callrep-v1`, `tokens-v1`, `clean-v1`, `stress-v1`, `gap-v1`, `fist-v1`, `leak-v1`, `qrn-v1`, the profile suites (`contest-zone-v1`, `contest-serial-v1`, `dx-v1`, `ragchew-v1`, `ragchew-open-v1-draft`, `ragchew-open-v1`, `ragchew-long-v1-draft`; with `--context`: `decoded` is the revised text, `decoded_raw` the raw one) and `real:DIR`: write the reference and the decoded characters of every clip
    /// here (JSON; does not change any bench number).
    #[arg(long)]
    pub(crate) dump_clips: Option<PathBuf>,
    /// With `--dump-clips`: only cells whose name contains this text (all are still measured).
    #[arg(long, requires = "dump_clips")]
    pub(crate) dump_cell: Option<String>,
    /// With `--dump-clips` and `--suite qrn-v1`: extra horizons (seconds, comma separated) at
    /// which the dump also holds the envelope features of every channel (names `h<seconds>`).
    #[arg(long, requires = "dump_clips", value_name = "LIST")]
    pub(crate) dump_horizons: Option<String>,
    /// `oov-v1` and the profile suites (`contest-zone-v1`, `contest-serial-v1`, `dx-v1`, `ragchew-v1`,
    /// `ragchew-open-v1-draft`, `ragchew-long-v1-draft`): write the timeline of every clip here (JSON
    /// lines, one per clip in the order of `--dump-clips`, with `--dump-cell` the same cells): the sent
    /// characters with their times, every character and revision event with the stream time at which
    /// the engine handed it out, and the decoded texts. The context searches are settled after every
    /// block of 1024 samples, so the times do not depend on the load of the machine. Works without
    /// `--context` too (no revisions). Does not change any measure or any other output.
    #[arg(long)]
    pub(crate) timeline_out: Option<PathBuf>,
    /// Worker threads (default: available parallelism).
    #[arg(long)]
    threads: Option<usize>,
    /// Measure raw and revised-with-context results (needs `--decoder neural` and `--lm`).
    #[arg(long)]
    pub context: bool,
    /// With `--context` on a context suite: write one record per clip here (JSON, same clips
    /// in the same order for the same suite and seed, so two runs can be paired clip by clip;
    /// does not change any measure).
    #[arg(long, requires = "context")]
    pub(crate) clips_out: Option<PathBuf>,
    /// Tune `lm_weight` and `call_bonus` on the validation set (different seeds than the suites).
    #[arg(long)]
    pub(crate) tune: bool,
    /// n-gram language model file.
    #[arg(long)]
    pub lm: Option<PathBuf>,
    /// Callsign book (`MASTER.SCP`); `oov-v1` callsigns are guaranteed not to be in it.
    #[arg(long)]
    pub scp: Option<PathBuf>,
    /// Callsigns of ordinary traffic with their weights (`databases/active-calls.txt`, T67.68), with `--context` and `--scp`, for the
    /// general profile. The clips are the same with and without it. Off by default.
    #[arg(long, value_name = "FILE", requires = "context")]
    pub active_calls: Option<PathBuf>,
    /// Context profile: general (default), contest or dx.
    #[arg(long, default_value = "general")]
    pub profile: String,
    /// Contest exchange after the report: zone, serial, any or list:FILE (with `--profile contest`).
    #[arg(long)]
    pub exchange: Option<String>,
    /// The expedition's callsign (with `--profile dx`).
    #[arg(long)]
    pub(crate) dx_call: Option<String>,
    /// Weight of the language model.
    #[arg(long, default_value_t = 0.1, allow_negative_numbers = true)]
    pub lm_weight: f32,
    /// Bonus for a known callsign.
    #[arg(long, default_value_t = 4.0)]
    pub call_bonus: f32,
    /// Log-score per token added to the revision search (0 to 3; 0 = off, the default).
    #[arg(long, default_value_t = 0.0)]
    pub(crate) length_bonus: f32,
    /// Beam width of the revision search (1 to 256).
    #[arg(long, default_value_t = cw_engine::DEFAULT_BEAM)]
    pub beam: usize,
    /// Hypotheses kept by the revision search (1 to the beam).
    #[arg(long, default_value_t = cw_engine::DEFAULT_N_BEST)]
    pub(crate) n_best: usize,
    /// Tokens of the corpus `--lm` was trained on (to keep `oov-v1` callsigns out of it). With
    /// `--lm-mode` and `--known-mode-calls` also the tokens of the mode corpus (the mode models
    /// are trained with the same count).
    #[arg(long, default_value_t = 3_000_000)]
    pub(crate) lm_corpus_tokens: usize,
    /// The language model was trained with `lm-train --scp` (same book as `--scp`).
    #[arg(long)]
    pub(crate) lm_scp: bool,
    /// Seed of the corpus `--lm` was trained on. The mode corpora (`--lm-mode`,
    /// `--known-mode-calls`) do not use it: their seeds are fixed in the code.
    #[arg(long, default_value_t = 1)]
    pub(crate) lm_corpus_seed: u64,
    /// Language model of the profile's traffic (T38.4, stage 3), with `--context` / `--tune`: the
    /// file next to `--lm` named for the profile (`lm-contest-v1.json`, `lm-dx-v1.json`,
    /// `lm-ragchew-v1.json`). Its corpus has `--lm-corpus-tokens` tokens. Also turns on
    /// `--known-mode-calls`. Off by default.
    #[arg(long)]
    pub(crate) lm_mode: bool,
    /// Memory of the channel (T38.4, stage 4), with `--context` / `--tune`: the callsign-shaped
    /// words of the finished transmissions of a channel give a bonus to the later revisions on it
    /// (see `cw-cli decode --memory`). Off by default.
    #[arg(long)]
    pub memory: bool,
    /// Revise while a long transmission goes on (M48, T48.4), with `--context` on `synthetic-v1`,
    /// `oov-v1`, `callrep-v1`, `tokens-v1`, `pause-v1` and the profile suites, and the general profile (with another profile
    /// it is ignored, with a warning): the context cuts a transmission into segments of about 8 s.
    /// The context searches are settled after every block of audio (1024 samples; 256 in
    /// `callrep-v1`), so the moment a revision comes out does not depend on the load of the
    /// machine. `--out` gets `rolling`, `rolling_late` (revisions dropped for being older than 12 s,
    /// all clips) and `rolling_settled` (`Settled` events, all clips), the clip records (`--clips-out`;
    /// in `callrep-v1` the `clips` of `--out`) the two counts per clip, `--timeline-out` the list
    /// `settled`; the line of the counts is printed. Without the flag every output is as before.
    /// Not with `--tune`.
    #[arg(long)]
    pub rolling: bool,
    /// Second opinion (T67.7), with `--context` on `synthetic-v1`, `oov-v1`, `callrep-v1`, `tokens-v1`, `pause-v1` and the profile
    /// suites: as in `cw-cli decode --second-lm`. `--out` gets `second` (transmissions read again, all clips), the clip records the number per clip.
    /// Not with `--tune`.
    #[arg(long, value_name = "FILE")]
    pub second_lm: Option<PathBuf>,
    /// With `--rolling --second-lm`: a segment is read again when two seconds of the sound after it have come, not as soon as it is over (T74.1b; SPEC §35,
    /// "Dźwięk za granicą"). For the general profile. Off by default, as in the programs.
    #[arg(long)]
    pub later_sound: bool,
    /// Conversations that are not in English, for `--second-lm` with `--rolling` (T74.5), as in `cw-cli decode`. The clip records get `foreign`: how many of the
    /// second readings of the clip were made with this model.
    #[arg(long, value_name = "FILE")]
    pub second_foreign: Option<PathBuf>,
    /// The word scorer (T48.7), with `--context` and the general profile (see `cw-cli decode
    /// --words`); not with `--tune`. `--out` gets a `words` object only when it is on.
    #[command(flatten)]
    pub(crate) words: crate::engine_args::WordsArgs,
    /// With `--context` / `--tune`: the callsigns of the profile's mode corpus are known to
    /// `oov-v1` (as with `--lm-mode`), but the language model stays `--lm`. Only the set of
    /// known callsigns changes, so the reference clips of the profile suites are the same with
    /// and without `--lm-mode`. Off by default.
    #[arg(long)]
    pub(crate) known_mode_calls: bool,
    #[command(flatten)]
    pub(crate) callrep: CallrepArgs,
}

/// Options of the callsign tracker (pileup and callrep suites).
#[derive(Args)]
pub struct TrackerArgs {
    /// Callsign tracker (pileup suites): confidence below which a character is `?`.
    #[arg(long, default_value_t = 0.6)]
    pub(crate) tracker_min_conf: f32,
    /// Callsign tracker: largest frequency distance of merged words, Hz.
    #[arg(long, default_value_t = 50.0)]
    pub(crate) tracker_freq_hz: f64,
    /// Callsign tracker: largest time gap of merged words, s.
    #[arg(long, default_value_t = 60.0)]
    pub(crate) tracker_gap_s: f64,
}

/// Options of the `callrep-v1` suite (cells, gate, ceiling and the `CallPosterior` of T21.7).
#[derive(Args)]
pub(crate) struct CallrepArgs {
    /// `callrep-v1`: the n-best ceiling (beam search) is measured on the first this many clips
    /// of every cell only (default: all clips; the raw, tracker and context measures use all).
    #[arg(long)]
    pub(crate) callrep_ceiling_clips: Option<u32>,
    /// `callrep-v1`: measure only the cells with these names (comma separated, e.g.
    /// `r2-9-machine-none`).
    #[arg(long)]
    pub(crate) callrep_cells: Option<String>,
}

/// One clip of the grid of a benchmark: condition, SNR and speed cell, clip index.
pub struct Job {
    /// Condition of the cell.
    pub cond: BenchCond,
    /// Index into the SNR list.
    pub snr_idx: usize,
    /// Index into the speed list.
    pub wpm_idx: usize,
    /// Clip index within the cell.
    pub clip: u32,
}

#[derive(Clone, Default)]
/// The measures of one decoded clip.
pub struct JobResult {
    /// Character errors.
    pub errors: u64,
    /// Characters of the reference text.
    pub ref_len: u64,
    /// Callsigns found.
    pub found: usize,
    /// Callsigns in the reference.
    pub total: usize,
    /// Seconds of audio decoded.
    pub audio_s: f64,
    pub(crate) decode_s: f64,
    /// Characters decoded where nothing was keyed.
    pub false_chars: u64,
    /// Character errors without spaces.
    pub ns_errors: u64,
    /// Reference characters without spaces.
    pub ns_ref_len: u64,
    pub(crate) prec_ok: u64,
    pub(crate) prec_total: u64,
    /// (confidence, correct) of the callsign-shaped words (T11.6).
    pub candidates: Vec<(f32, bool)>,
    /// Runner-up readings of the characters (T15.14).
    pub(crate) alt: crate::alt_stats::AltCounts,
}

/// The name of a condition in results.
pub fn cond_name(c: BenchCond) -> &'static str {
    match c {
        BenchCond::Awgn => "awgn",
        BenchCond::Hand => "hand",
        BenchCond::Qsb => "qsb",
        BenchCond::Qrm => "qrm",
        BenchCond::Qrn => "qrn",
        BenchCond::Rx => "rx",
    }
}

fn parse_conds(s: &Option<String>) -> Result<Vec<BenchCond>> {
    let Some(s) = s else {
        return Ok(BENCH_CONDS.to_vec());
    };
    let mut v = Vec::new();
    for name in s.split(',') {
        let c = BENCH_CONDS
            .iter()
            .find(|c| cond_name(**c) == name.trim())
            .ok_or_else(|| anyhow!("unknown condition '{name}'"))?;
        if !v.contains(c) {
            v.push(*c);
        }
    }
    Ok(v)
}

/// Decode a rendered scenario; returns (text, decode time).
pub(crate) fn decode_scenario(
    audio: &[f32],
    mode: Mode,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<(String, f64)> {
    let (chars, dt) = decode_scenario_chars(audio, mode, decoder, afc_capture)?;
    Ok((chars_to_string(&chars), dt))
}

/// Decode a rendered scenario; returns (characters of all channels in time order, decode time).
pub(crate) fn decode_scenario_chars(
    audio: &[f32],
    mode: Mode,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<(Vec<DecodedChar>, f64)> {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: decoder.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .map_err(|e| anyhow!("{e}"))?;
    if let Some(on) = afc_capture {
        e.set_afc_capture(on);
    }
    crate::engine_args::apply_bench_prosign_rule(&mut e);
    crate::engine_args::apply_bench_copy_guard(&mut e);
    crate::engine_args::apply_bench_qrn_guard(&mut e);
    // model loading is not decode time
    let t0 = Instant::now();
    let mut ev = Vec::new();
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let mut chars: Vec<_> = ev
        .into_iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch),
            _ => None,
        })
        .collect();
    chars.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    Ok((chars, t0.elapsed().as_secs_f64()))
}

/// Renders and decodes one clip of the grid and scores it.
pub fn run_job(
    j: &Job,
    auto_tune: bool,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<JobResult> {
    let sc = bench_scenario(j.cond, j.snr_idx, j.wpm_idx, j.clip);
    let (audio, labels) = render(&sc);
    let mode = if auto_tune {
        Mode::Single {
            target_hz: sc.primary.tx.freq_hz,
            capture_hz: 100.0,
        }
    } else {
        Mode::Fixed {
            freq_hz: sc.primary.tx.freq_hz + sc.tune_err_hz,
        }
    };
    let (chars, dt) = decode_scenario_chars(&audio, mode, decoder, afc_capture)?;
    let text = chars_to_string(&chars);
    let mut acc = CerAccum::default();
    acc.add(&labels.text, &text);
    let mut ns = CerAccum::default();
    ns.add_no_space(&labels.text, &text);
    let (found, total) = callsign_hits(&sc.callsigns, &text);
    let (prec_ok, prec_total) = callsign_precision(&labels.text, &text);
    Ok(JobResult {
        errors: acc.errors,
        ref_len: acc.ref_len,
        found,
        total,
        audio_s: labels.duration_s,
        decode_s: dt,
        false_chars: 0,
        ns_errors: ns.errors,
        ns_ref_len: ns.ref_len,
        prec_ok: prec_ok as u64,
        prec_total: prec_total as u64,
        candidates: callsign_candidates(&labels.text, &chars),
        alt: crate::alt_stats::alt_counts(&chars, &labels.tokens),
    })
}

/// Decodes a clip of silence and noise; every decoded character is a false one.
pub fn run_silence(clip: u32, decoder: &DecoderKind) -> Result<JobResult> {
    let sc = bench_silence_scenario(clip);
    let (audio, labels) = render(&sc);
    let (text, dt) = decode_scenario(&audio, Mode::Fixed { freq_hz: 600.0 }, decoder, None)?;
    let n = cw_core::token::encode_lossy(&text)
        .iter()
        .filter(|&&t| t != SPACE)
        .count();
    Ok(JobResult {
        audio_s: labels.duration_s,
        decode_s: dt,
        false_chars: n as u64,
        ..JobResult::default()
    })
}

/// Run `n` independent tasks on `threads` workers; results in task order.
pub fn parallel<T: Send>(
    n: usize,
    threads: usize,
    f: impl Fn(usize) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<T>>>> = (0..n).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= n {
                    break;
                }
                let r = f(i);
                if let Ok(mut g) = slots[i].lock() {
                    *g = Some(r);
                }
            });
        }
    });
    let mut out = Vec::with_capacity(n);
    for s in slots {
        let r = s
            .into_inner()
            .map_err(|_| anyhow!("worker panicked"))?
            .ok_or_else(|| anyhow!("missing result"))?;
        out.push(r?);
    }
    Ok(out)
}

/// Short hash of the current commit (empty when git is not available).
pub fn git_commit() -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn pct(v: f64) -> String {
    format!("{:.1}", 100.0 * v)
}

/// How `bench` measures a named suite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runner {
    /// `synthetic-v1`: the conditions × SNR × speed table of this module.
    Synthetic,
    /// `oov-v1`: with `--context` / `--tune` only.
    Oov,
    Stress,
    Pileup,
    /// FUNC3.1: who of a pile-up can be read when the DX station answers.
    DxPile,
    Pause,
    MyCall,
    Glue,
    Gap,
    Fist,
    Leak,
    Qrn,
    Tokens,
    Clean,
    CallRep,
    /// Context profile suites (`bench_ctx::profile_suite`), with `--context` / `--tune` only.
    Profile,
}

impl Runner {
    /// The text of the context is measured with `--context`.
    fn takes_context(self) -> bool {
        matches!(
            self,
            Runner::Synthetic
                | Runner::Oov
                | Runner::CallRep
                | Runner::Profile
                | Runner::Tokens
                | Runner::Pause
        )
    }

    /// The suite's module writes per-clip results with `--dump-clips`.
    fn dumps_clips(self) -> bool {
        matches!(
            self,
            Runner::Stress
                | Runner::Pileup
                | Runner::DxPile
                | Runner::Pause
                | Runner::Gap
                | Runner::Fist
                | Runner::Leak
                | Runner::Qrn
                | Runner::Tokens
                | Runner::Clean
                | Runner::CallRep
                | Runner::Profile
        )
    }
}

/// The named suites in the order of the help and error texts (`real:DIR` is extra).
const SUITES: &[(&str, Runner)] = &[
    ("synthetic-v1", Runner::Synthetic),
    ("oov-v1", Runner::Oov),
    ("stress-v1", Runner::Stress),
    ("pileup-v1", Runner::Pileup),
    ("pileup-v2", Runner::Pileup),
    // a draft (FUNC3.1): not frozen, may change until a verdict depends on it
    ("dxpile-v1-draft", Runner::DxPile),
    ("pause-v1", Runner::Pause),
    ("mycall-v1", Runner::MyCall),
    ("mycall-v2", Runner::MyCall),
    ("glue-v1", Runner::Glue),
    ("gap-v1", Runner::Gap),
    ("fist-v1", Runner::Fist),
    ("leak-v1", Runner::Leak),
    ("qrn-v1", Runner::Qrn),
    ("tokens-v1", Runner::Tokens),
    ("clean-v1", Runner::Clean),
    ("callrep-v1", Runner::CallRep),
    ("contest-zone-v1", Runner::Profile),
    ("contest-serial-v1", Runner::Profile),
    ("dx-v1", Runner::Profile),
    ("ragchew-v1", Runner::Profile),
    // a draft (T47.2): not frozen, may change until a verdict depends on it
    ("ragchew-open-v1-draft", Runner::Profile),
    // T47.17: the clips of the draft with the lead-in phase rotated by clip (1.5 + 0.004 * (clip mod 4) s)
    ("ragchew-open-v1", Runner::Profile),
    // a draft (T48.1): long transmissions of the same text
    ("ragchew-long-v1-draft", Runner::Profile),
];

/// Signature of the suite modules' `run`.
type SuiteRun = fn(&BenchArgs, &DecoderKind, &str, u32, usize) -> Result<()>;

/// The runner of a named suite.
fn suite_runner(name: &str) -> Option<Runner> {
    SUITES.iter().find(|(n, _)| *n == name).map(|&(_, r)| r)
}

/// Names of the suites whose runner passes `keep`, in table order.
fn suite_names(keep: impl Fn(Runner) -> bool) -> Vec<&'static str> {
    SUITES
        .iter()
        .filter(|&&(_, r)| keep(r))
        .map(|&(n, _)| n)
        .collect()
}

/// `--lead-in-s` and `--lead-in-rotate` apply to `--suite ragchew-open-v1-draft` (not to `ragchew-open-v1`, which has its own fixed rotation) without `--tune`
/// only: every other runner, and `--tune` (which draws its own validation clips), would ignore
/// them silently.
fn check_lead_in(
    suite: &str,
    tune: bool,
    lead_in_s: Option<f64>,
    lead_in_rotate: bool,
) -> Result<()> {
    if lead_in_s.is_none() && !lead_in_rotate {
        return Ok(());
    }
    let opt = if lead_in_rotate {
        "--lead-in-rotate"
    } else {
        "--lead-in-s"
    };
    if !crate::bench_ctx::is_open_suite(suite) || crate::bench_ctx::is_open_rotated_suite(suite) {
        bail!(
            "{opt} applies to --suite ragchew-open-v1-draft only (ragchew-open-v1 has a fixed rotation of the lead-in phase)"
        );
    }
    if tune {
        bail!("{opt} does not apply to --tune");
    }
    Ok(())
}

/// Run the command.
pub fn run(a: &BenchArgs) -> Result<()> {
    if a.context {
        crate::engine_args::check_context_weights(a.lm_weight, a.call_bonus)?;
    }
    if !a.quick && a.clips == 0 {
        bail!("--clips must be at least 1 (0 would silently measure 1 clip per cell)");
    }
    check_lead_in(&a.suite, a.tune, a.lead_in_s, a.lead_in_rotate)?;
    let search_set = a.length_bonus != 0.0
        || a.beam != cw_engine::DEFAULT_BEAM
        || a.n_best != cw_engine::DEFAULT_N_BEST;
    if search_set && !(a.context || a.tune) {
        bail!("--length-bonus, --beam and --n-best need --context or --tune");
    }
    if a.context || a.tune {
        cw_engine::check_search(a.length_bonus, a.beam, a.n_best).map_err(|e| anyhow!("{e}"))?;
    }
    if a.lm_mode && !(a.context || a.tune) {
        bail!("--lm-mode needs --context or --tune");
    }
    if a.memory && !(a.context || a.tune) {
        bail!("--memory needs --context or --tune");
    }
    if a.rolling && !a.context {
        bail!("--rolling needs --context");
    }
    if a.rolling && a.tune {
        bail!("--rolling does not apply to --tune");
    }
    if a.second_lm.is_some() && (!a.context || a.tune) {
        bail!("--second-lm needs --context and does not apply to --tune");
    }
    if a.later_sound && !(a.rolling && a.second_lm.is_some()) {
        bail!("--later-sound needs --rolling and --second-lm");
    }
    if a.second_foreign.is_some() && a.second_lm.is_none() {
        bail!("--second-foreign needs --second-lm");
    }
    if a.open_texts.is_some() && (a.suite != cw_sim::ragchew_open::OPEN_SUITE || a.tune) {
        bail!("--open-texts applies to --suite ragchew-open-v1-draft only, without --tune");
    }
    if a.words.is_set() {
        if a.tune {
            bail!("--words, --abbrev and the word bonuses do not apply to --tune");
        }
        if !a.context {
            a.words.need_context()?;
        }
        a.words.check()?;
    }
    if a.known_mode_calls && !(a.context || a.tune) {
        bail!("--known-mode-calls needs --context or --tune");
    }
    if a.no_comfort_noise {
        cw_dsp::features::set_comfort_noise_default(false);
    }
    let real_dir = a.suite.strip_prefix("real:").map(PathBuf::from);
    let runner = match &real_dir {
        Some(_) => None,
        None => Some(suite_runner(&a.suite).ok_or_else(|| {
            anyhow!(
                "unknown suite '{}' (known: {}, real:DIR)",
                a.suite,
                suite_names(|_| true).join(", ")
            )
        })?),
    };
    if a.dump_clips.is_some() && runner.is_some_and(|r| !r.dumps_clips()) {
        bail!(
            "--dump-clips applies to {} and real:DIR only",
            suite_names(Runner::dumps_clips).join(", ")
        );
    }
    if a.timeline_out.is_some() {
        let with_times = |r| matches!(r, Runner::Oov | Runner::Profile);
        if !runner.is_some_and(with_times) {
            bail!(
                "--timeline-out applies to the suites {} only",
                suite_names(with_times).join(", ")
            );
        }
        if a.tune {
            bail!("--timeline-out does not apply to --tune");
        }
    }
    if matches!(runner, Some(Runner::Oov | Runner::Profile))
        && !a.context
        && !a.tune
        && a.timeline_out.is_none()
    {
        bail!(
            "--suite {} is only meaningful with --context or --tune",
            a.suite
        );
    }
    if a.rolling && !runner.is_some_and(Runner::takes_context) {
        bail!(
            "--rolling applies to the suites {}",
            suite_names(Runner::takes_context).join(", ")
        );
    }
    if a.second_lm.is_some() && !runner.is_some_and(Runner::takes_context) {
        bail!(
            "--second-lm applies to the suites {}",
            suite_names(Runner::takes_context).join(", ")
        );
    }
    if a.words.is_set() && !runner.is_some_and(Runner::takes_context) {
        bail!(
            "--words, --abbrev and the word bonuses apply to the suites {}",
            suite_names(Runner::takes_context).join(", ")
        );
    }
    let resolved = crate::engine_args::resolve_decoder(&a.decoder, Some(&a.model))?;
    a.prosign.check_decoder(resolved.model_name.is_some())?;
    crate::engine_args::set_bench_prosign_rule(a.prosign.rule()?);
    crate::engine_args::set_bench_copy_guard(a.guard.config()?);
    crate::engine_args::set_bench_qrn_guard(a.qrn_guard.config()?);
    let (kind, decoder_name) = (resolved.kind.clone(), resolved.label());
    let clips = if a.quick { 2 } else { a.clips }.max(1);
    let threads = a
        .threads
        .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(1);
    let suite_run = match runner {
        Some(Runner::Stress) => Some(crate::bench_stress::run as SuiteRun),
        Some(Runner::MyCall) => Some(crate::bench_mycall::run as SuiteRun),
        Some(Runner::CallRep) => Some(crate::bench_callrep::run as SuiteRun),
        Some(Runner::Glue) => Some(crate::bench_glue::run as SuiteRun),
        Some(Runner::Gap) => Some(crate::bench_gap::run as SuiteRun),
        Some(Runner::Fist) => Some(crate::bench_fist::run as SuiteRun),
        Some(Runner::Leak) => Some(crate::bench_leak::run as SuiteRun),
        Some(Runner::Qrn) => Some(crate::bench_qrn::run as SuiteRun),
        Some(Runner::Tokens) => Some(crate::bench_tokens::run as SuiteRun),
        Some(Runner::Clean) => Some(crate::bench_clean::run as SuiteRun),
        Some(Runner::Pause) => Some(crate::bench_pause::run as SuiteRun),
        Some(Runner::Pileup) => Some(crate::bench_pileup::run as SuiteRun),
        Some(Runner::DxPile) => Some(crate::bench_dxpile::run as SuiteRun),
        Some(Runner::Synthetic | Runner::Oov | Runner::Profile) | None => None,
    };
    if let Some(run) = suite_run {
        return run(a, &kind, &decoder_name, clips, threads);
    }
    if let Some(dir) = &real_dir {
        if a.context || a.tune {
            bail!("--suite real:DIR does not take --context or --tune");
        }
        return crate::bench_real::run(a, dir, &kind, &decoder_name, threads);
    }
    let conds = parse_conds(&a.conds)?;
    if a.context || a.tune || a.timeline_out.is_some() {
        return crate::bench_ctx::run(a, &kind, &conds, clips, threads);
    }
    let mut jobs = Vec::new();
    for &cond in &conds {
        for snr_idx in 0..BENCH_SNRS.len() {
            for wpm_idx in 0..BENCH_WPMS.len() {
                for clip in 0..clips {
                    jobs.push(Job {
                        cond,
                        snr_idx,
                        wpm_idx,
                        clip,
                    });
                }
            }
        }
    }
    let results = parallel(jobs.len(), threads, |i| {
        run_job(&jobs[i], a.auto_tune, &kind, a.capture_override())
    })?;
    let silence = parallel(SILENCE_CLIPS as usize, threads, |i| {
        run_silence(i as u32, &kind)
    })?;

    // aggregate per cell and per (cond, snr)
    let mut cells = Vec::new();
    let mut by = Vec::new();
    let mut table_cer = vec![vec![0.0f64; conds.len()]; BENCH_SNRS.len()];
    let mut table_call = table_cer.clone();
    let mut table_ns = table_cer.clone();
    let mut coverage = Vec::new();
    let mut table_cov = vec![vec![None::<f64>; conds.len()]; COVERAGES.len()];
    for (ci, &cond) in conds.iter().enumerate() {
        for (si, &snr) in BENCH_SNRS.iter().enumerate() {
            let mut agg = CerAccum::default();
            let (mut f_all, mut t_all) = (0usize, 0usize);
            for (wi, &wpm) in BENCH_WPMS.iter().enumerate() {
                let base = ((ci * BENCH_SNRS.len() + si) * BENCH_WPMS.len() + wi) * clips as usize;
                let mut acc = CerAccum::default();
                let (mut f, mut t) = (0usize, 0usize);
                for r in &results[base..base + clips as usize] {
                    acc.errors += r.errors;
                    acc.ref_len += r.ref_len;
                    f += r.found;
                    t += r.total;
                }
                cells.push(json!({
                    "cond": cond_name(cond), "snr_db": snr, "wpm": wpm,
                    "cer": acc.cer(), "ref_tokens": acc.ref_len, "errors": acc.errors,
                    "calls_found": f, "calls_total": t,
                }));
                agg.merge(&acc);
                f_all += f;
                t_all += t;
            }
            let call_acc = if t_all == 0 {
                0.0
            } else {
                f_all as f64 / t_all as f64
            };
            // all clips of this (condition, SNR): every speed
            let first = (ci * BENCH_SNRS.len() + si) * BENCH_WPMS.len() * clips as usize;
            let r = &results[first..first + BENCH_WPMS.len() * clips as usize];
            let col = |f: fn(&JobResult) -> u64| -> Vec<u64> { r.iter().map(f).collect() };
            let interval = |k: u64, num: &[u64], den: &[u64]| {
                let mut rng = Rng::from_seed(mix(BENCH_SEED ^ 0xB007))
                    .fork((ci * BENCH_SNRS.len() + si) as u64 * 10 + k);
                bootstrap_ratio_ci(num, den, REPS, &mut rng)
            };
            let cer_ci = interval(0, &col(|x| x.errors), &col(|x| x.ref_len));
            let ns_ci = interval(1, &col(|x| x.ns_errors), &col(|x| x.ns_ref_len));
            let (ns_e, ns_r): (u64, u64) = (
                r.iter().map(|x| x.ns_errors).sum(),
                r.iter().map(|x| x.ns_ref_len).sum(),
            );
            let (p_ok, p_tot): (u64, u64) = (
                r.iter().map(|x| x.prec_ok).sum(),
                r.iter().map(|x| x.prec_total).sum(),
            );
            let ns_cer = ns_e as f64 / ns_r.max(1) as f64;
            by.push(json!({
                "cond": cond_name(cond), "snr_db": snr, "cer": agg.cer(), "call_acc": call_acc,
                "cer_ci": [cer_ci.0, cer_ci.1],
                "cer_nospace": ns_cer, "cer_nospace_ci": [ns_ci.0, ns_ci.1],
                "call_precision_ok": p_ok, "call_precision_total": p_tot,
                "clips_with_errors": r.iter().filter(|x| x.errors > 0).count(),
            }));
            table_cer[si][ci] = agg.cer();
            table_call[si][ci] = call_acc;
            table_ns[si][ci] = ns_cer;
        }
        // precision versus coverage over all SNRs of the condition (too few callsigns per SNR)
        let first = ci * BENCH_SNRS.len() * BENCH_WPMS.len() * clips as usize;
        let n = BENCH_SNRS.len() * BENCH_WPMS.len() * clips as usize;
        let cands: Vec<(f32, bool)> = results[first..first + n]
            .iter()
            .flat_map(|r| r.candidates.iter().copied())
            .collect();
        for (k, &c) in COVERAGES.iter().enumerate() {
            let (ok, taken) = precision_at_coverage(&cands, c);
            let p = (taken > 0).then_some(ok as f64 / taken as f64);
            coverage.push(json!({
                "cond": cond_name(cond), "coverage": c, "correct": ok, "taken": taken,
                "precision": p,
            }));
            table_cov[k][ci] = p;
        }
    }
    let sil_audio: f64 = silence.iter().map(|r| r.audio_s).sum();
    let sil_chars: u64 = silence.iter().map(|r| r.false_chars).sum();
    let false_per_min = sil_chars as f64 / (sil_audio / 60.0).max(1e-9);
    let audio_total: f64 = results.iter().chain(&silence).map(|r| r.audio_s).sum();
    let decode_total: f64 = results.iter().chain(&silence).map(|r| r.decode_s).sum();
    let realtime = audio_total / decode_total.max(1e-9);

    let mut alt_total = crate::alt_stats::AltCounts::default();
    for r in &results {
        alt_total.add(&r.alt);
    }
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "auto_tune": a.auto_tune, "afc_capture": a.capture_override(), "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "cells": cells, "by_cond_snr": by, "call_precision_at_coverage": coverage,
        "false_chars_per_min": false_per_min, "realtime_factor": realtime,
    });
    // only the neural decoder has runner-ups: the result of the others stays as it was
    if decoder_name.starts_with("neural") {
        result["alternatives"] = crate::alt_stats::alt_json(&alt_total, &decoder_name);
    }
    if a.no_comfort_noise {
        result["comfort_noise"] = json!(false);
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let header = |title: &str| {
        let mut s = format!("\n{title}\n\n| SNR dB |");
        for c in &conds {
            s += &format!(" {} |", cond_name(*c));
        }
        s += "\n|---:|";
        for _ in &conds {
            s += "---:|";
        }
        s
    };
    for (title, t) in [
        ("CER [%]", &table_cer),
        ("CER without spaces [%]", &table_ns),
        ("Callsign accuracy [%]", &table_call),
    ] {
        println!("{}", header(title));
        for (si, snr) in BENCH_SNRS.iter().enumerate() {
            let mut row = format!("| {snr:+.0} |");
            for v in &t[si] {
                row += &format!(" {} |", pct(*v));
            }
            println!("{row}");
        }
    }
    {
        let mut s = String::from(
            "\nCallsign precision at coverage [%] (most confident first, all SNRs)\n\n| coverage |",
        );
        for c in &conds {
            s += &format!(" {} |", cond_name(*c));
        }
        s += "\n|---:|";
        for _ in &conds {
            s += "---:|";
        }
        println!("{s}");
        for (k, c) in COVERAGES.iter().enumerate() {
            let mut row = format!("| {:.0}% |", c * 100.0);
            for v in &table_cov[k] {
                row += &match v {
                    Some(p) => format!(" {} |", pct(*p)),
                    None => " – |".to_string(),
                };
            }
            println!("{row}");
        }
    }
    println!("\nFalse characters per minute (noise only): {false_per_min:.2}");
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_suite_name_is_unique_and_has_a_runner() {
        let mut names = suite_names(|_| true);
        assert_eq!(names.len(), SUITES.len());
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SUITES.len(), "duplicate suite name");
        assert_eq!(suite_runner("pileup-v2"), Some(Runner::Pileup));
        assert_eq!(suite_runner("synthetic-v1"), Some(Runner::Synthetic));
        assert_eq!(suite_runner("real:x"), None);
        assert_eq!(suite_runner("nope"), None);
    }

    #[test]
    fn profile_suites_agree_with_bench_ctx() {
        for &(name, runner) in SUITES {
            assert_eq!(
                runner == Runner::Profile,
                crate::bench_ctx::profile_suite(name).is_some()
                    || crate::bench_ctx::is_open_suite(name)
                    || crate::bench_ctx::is_long_suite(name),
                "{name}"
            );
        }
    }

    #[test]
    fn lead_in_is_refused_outside_the_open_suite_and_with_tune() {
        let open = "ragchew-open-v1-draft";
        assert!(check_lead_in(open, false, Some(3.0), false).is_ok());
        assert!(check_lead_in(open, true, None, false).is_ok());
        assert!(check_lead_in("synthetic-v1", false, None, false).is_ok());
        assert!(check_lead_in(open, true, Some(3.0), false).is_err());
        // the rotation: the same refusals
        assert!(check_lead_in(open, false, None, true).is_ok());
        assert!(check_lead_in(open, false, Some(1.5), true).is_ok());
        assert!(check_lead_in(open, true, None, true).is_err());
        assert!(check_lead_in(open, true, Some(1.5), true).is_err());
        // the rotated suite has its own fixed lead-in: no option applies, none is needed
        assert!(check_lead_in("ragchew-open-v1", false, None, false).is_ok());
        assert!(check_lead_in("ragchew-open-v1", false, Some(3.0), false).is_err());
        assert!(check_lead_in("ragchew-open-v1", false, None, true).is_err());
        for other in [
            "synthetic-v1",
            "stress-v1",
            "ragchew-v1",
            "ragchew-long-v1-draft",
            "real:x",
        ] {
            assert!(
                check_lead_in(other, false, Some(3.0), false).is_err(),
                "{other}"
            );
            assert!(check_lead_in(other, false, None, true).is_err(), "{other}");
        }
    }

    #[test]
    fn dump_clips_suites_are_the_ones_with_per_clip_output() {
        assert_eq!(
            suite_names(Runner::dumps_clips),
            [
                "stress-v1",
                "pileup-v1",
                "pileup-v2",
                "dxpile-v1-draft",
                "pause-v1",
                "gap-v1",
                "fist-v1",
                "leak-v1",
                "qrn-v1",
                "tokens-v1",
                "clean-v1",
                "callrep-v1",
                "contest-zone-v1",
                "contest-serial-v1",
                "dx-v1",
                "ragchew-v1",
                "ragchew-open-v1-draft",
                "ragchew-open-v1",
                "ragchew-long-v1-draft"
            ]
        );
    }
}
