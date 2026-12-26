//! `cw-cli bench --suite pileup-v1` (T14.1): the start of short transmissions, fixed vs multi.
//!
//! The measures come from the engine events of one clip, recorded with the stream time at which
//! each character was emitted (samples pushed so far, not the wall clock), so they are
//! deterministic and testable on fake events (`measure_clip`).

use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs, COVERAGES};
use anyhow::{anyhow, bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{
    bootstrap_ratio_ci, callsign_candidates, callsign_hits, callsign_precision,
    precision_at_coverage, CerAccum,
};
use cw_core::token::SPACE;
use cw_engine::{ContextConfig, DecoderKind, Engine, EngineConfig, EngineEvent, EngineParts, Mode};
use cw_lang::calltracker::{CallTracker, TrackerConfig};
use cw_sim::bench::bench_silence_scenario;
use cw_sim::keying::CharSpan;
use cw_sim::pileup::{
    pileup_cells_for, pileup_scenario, PileupCell, PileupSuite, PileupTune, PILEUP_CLIPS,
};
use cw_sim::render::render;
use serde_json::json;
use std::time::Instant;

const SILENCE_CLIPS: u32 = 10;
/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// Channels of `Multi` (the `cw-cli decode` default).
pub(crate) const MULTI_CHANNELS: usize = 8;
/// A channel opened within this distance of the primary is the primary's channel.
pub(crate) const PRIMARY_TOL_HZ: f64 = 75.0;
/// Characters earlier than this before the primary's first mark are false (lead-in).
pub(crate) const ONSET_SLACK_S: f64 = 0.5;
/// Samples per `push_audio` call: the resolution of the emission time (32 ms at 8 kHz).
const CHUNK: usize = 256;
const FS: f64 = 8000.0;

/// One decoded character as the bench saw it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Observed {
    /// Channel id.
    pub(crate) channel: u32,
    /// Frequency the channel was opened at.
    pub(crate) freq_hz: f64,
    /// The character (`time_s` is stream time).
    pub(crate) ch: DecodedChar,
    /// Stream time at which the engine emitted it (end of the chunk that produced it).
    pub(crate) emit_s: f64,
}

/// What a clip is scored against.
pub(crate) struct Truth<'a> {
    pub(crate) text: &'a str,
    pub(crate) callsigns: &'a [String],
    pub(crate) freq_hz: f64,
    /// Start of the primary's first mark (stream time).
    pub(crate) t_first: f64,
}

/// Per-clip measurements.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ClipMeasure {
    pub(crate) errors: u64,
    pub(crate) ref_len: u64,
    pub(crate) found: u64,
    pub(crate) total: u64,
    pub(crate) prec_ok: u64,
    pub(crate) prec_total: u64,
    /// Time of the primary's first decoded character minus `t_first` (none: no output).
    pub(crate) first_char_delay_s: Option<f64>,
    /// Emission time minus character time of every primary character.
    pub(crate) emit_lag_s: Vec<f64>,
    /// Characters on any channel before `t_first - ONSET_SLACK_S`.
    pub(crate) lead_in_false: u64,
    /// Length of that window.
    pub(crate) lead_in_s: f64,
    /// (confidence, correct) of the callsign-shaped words of the primary text (T11.6).
    pub(crate) candidates: Vec<(f32, bool)>,
    /// Callsign tracker (T14.8), candidates of the primary's frequency band with no `?` and
    /// `seen >= 2`: how many, how many are not the primary's callsign.
    pub(crate) tr_eval: u64,
    pub(crate) tr_eval_wrong: u64,
    /// 1 if one of them is the primary's callsign.
    pub(crate) tr_covered: u64,
    /// Candidates of the band with no `?` (`seen >= 1`) and how many are wrong.
    pub(crate) tr_any: u64,
    pub(crate) tr_any_wrong: u64,
    /// Merged candidates (`seen >= 2`) made of words inside and outside the band.
    pub(crate) tr_wrong_merges: u64,
}

/// The characters of the channels opened within `PRIMARY_TOL_HZ` of `freq_hz`, as the product
/// shows them: one stream per channel (characters in time order), channels in the order of their
/// first character, successive channels separated by a space character (confidence 1). A channel
/// that closed ends its text (`ChannelClosed`), and the channel that opens later at the same
/// frequency starts a new row/paragraph in `cw-app`/`cw-web` and a new line in the text sink, so
/// its first characters are never glued to the end of the old one (T14.18, T21.16, T21.17).
/// `pause-v1`, `pileup-v1/v2` and `callrep-v1` score this stream.
pub(crate) fn station_chars(obs: &[Observed], freq_hz: f64) -> Vec<DecodedChar> {
    let mut ids: Vec<u32> = Vec::new();
    let mut near: Vec<&Observed> = Vec::new();
    for o in obs {
        if (o.freq_hz - freq_hz).abs() <= PRIMARY_TOL_HZ {
            near.push(o);
            if !ids.contains(&o.channel) {
                ids.push(o.channel);
            }
        }
    }
    let first = |id: u32| {
        near.iter()
            .filter(|o| o.channel == id)
            .map(|o| o.ch.time_s)
            .fold(f64::INFINITY, f64::min)
    };
    ids.sort_by(|&a, &b| first(a).total_cmp(&first(b)).then(a.cmp(&b)));
    let mut out: Vec<DecodedChar> = Vec::new();
    for (k, &id) in ids.iter().enumerate() {
        let mut of: Vec<&Observed> = near.iter().copied().filter(|o| o.channel == id).collect();
        of.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
        if k > 0 {
            out.push(DecodedChar::new(SPACE, first(id), 1.0));
        }
        out.extend(of.iter().map(|o| o.ch.clone()));
    }
    out
}

/// The text of `station_chars`: channels at the station separated by a space.
pub(crate) fn station_text(obs: &[Observed], freq_hz: f64) -> String {
    chars_to_string(&station_chars(obs, freq_hz))
}

/// Score one clip from its observed characters. The primary text is that of the channels opened
/// within `PRIMARY_TOL_HZ` of the primary, per channel, channels separated by a space
/// (`station_chars`); the timing measures use the characters in time order.
pub(crate) fn measure_clip(obs: &[Observed], truth: &Truth, tr_cfg: &TrackerConfig) -> ClipMeasure {
    let cut = truth.t_first - ONSET_SLACK_S;
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - truth.freq_hz).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars = station_chars(obs, truth.freq_hz);
    let text = chars_to_string(&chars);
    let mut acc = CerAccum::default();
    acc.add(truth.text, &text);
    let (found, total) = callsign_hits(truth.callsigns, &text);
    let (prec_ok, prec_total) = callsign_precision(truth.text, &text);
    let first_char_delay_s = prim
        .iter()
        .filter(|o| o.ch.token != SPACE && o.ch.time_s >= cut)
        .map(|o| o.ch.time_s - truth.t_first)
        .next();
    let emit_lag_s = prim
        .iter()
        .filter(|o| o.ch.token != SPACE)
        .map(|o| o.emit_s - o.ch.time_s)
        .collect();
    let lead_in_false = obs
        .iter()
        .filter(|o| o.ch.token != SPACE && o.ch.time_s < cut)
        .count() as u64;
    // the callsign tracker sees every channel, as it would live
    let mut tracker = CallTracker::new(tr_cfg.clone(), None);
    for o in obs {
        tracker.push(o.channel, o.freq_hz, &o.ch);
    }
    tracker.finish();
    let (lo, hi) = (
        truth.freq_hz - PRIMARY_TOL_HZ,
        truth.freq_hz + PRIMARY_TOL_HZ,
    );
    let call = truth.callsigns.first().map(String::as_str).unwrap_or("");
    let (mut tr_eval, mut tr_eval_wrong, mut tr_covered) = (0u64, 0u64, 0u64);
    let (mut tr_any, mut tr_any_wrong, mut tr_wrong_merges) = (0u64, 0u64, 0u64);
    for c in tracker.candidates() {
        let inside = c.freq_min_hz >= lo && c.freq_max_hz <= hi;
        let overlaps = c.freq_min_hz <= hi && c.freq_max_hz >= lo;
        if c.seen >= 2 && overlaps && !inside {
            tr_wrong_merges += 1;
        }
        if !inside || c.text.contains('?') {
            continue;
        }
        let ok = c.text == call;
        tr_any += 1;
        tr_any_wrong += u64::from(!ok);
        if c.seen >= 2 {
            tr_eval += 1;
            tr_eval_wrong += u64::from(!ok);
            tr_covered = tr_covered.max(u64::from(ok));
        }
    }
    ClipMeasure {
        tr_eval,
        tr_eval_wrong,
        tr_covered,
        tr_any,
        tr_any_wrong,
        tr_wrong_merges,
        errors: acc.errors,
        ref_len: acc.ref_len,
        found: found as u64,
        total: total as u64,
        prec_ok: prec_ok as u64,
        prec_total: prec_total as u64,
        first_char_delay_s,
        emit_lag_s,
        lead_in_false,
        lead_in_s: cut.max(0.0),
        candidates: callsign_candidates(truth.text, &chars),
    }
}

/// What the decoder wrote for one clip around the station (`bench --dump-clips`, T21.17): every
/// channel with its frequency, character count, first and last character time and text, the text
/// that is scored (`text`), the text of the channels near the station per channel
/// (`text_per_channel`) and merged in time order (`text_merged`), and, when more than one channel
/// is near the station, the reference characters with their times. Writes nothing the measures
/// depend on. `chars` lists every character of every channel (`t`, `text`, `conf`, `channel`) like
/// the `pause-v1` dump; the caller adds `t_first`.
pub(crate) fn station_dump(
    cell: &str,
    clip: u32,
    reference: &str,
    callsigns: &[String],
    freq_hz: f64,
    ref_chars: &[CharSpan],
    obs: &[Observed],
) -> serde_json::Value {
    let mut ids: Vec<u32> = obs.iter().map(|o| o.channel).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut near_channels = 0u32;
    let channels: Vec<serde_json::Value> = ids
        .iter()
        .map(|&id| {
            let mut of: Vec<&Observed> = obs.iter().filter(|o| o.channel == id).collect();
            of.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
            let near = (of[0].freq_hz - freq_hz).abs() <= PRIMARY_TOL_HZ;
            near_channels += u32::from(near);
            let chars: Vec<DecodedChar> = of.iter().map(|o| o.ch.clone()).collect();
            json!({
                "channel": id, "freq_hz": of[0].freq_hz, "near": near, "chars": of.len(),
                "first_s": of[0].ch.time_s, "last_s": of[of.len() - 1].ch.time_s,
                "text": chars_to_string(&chars),
            })
        })
        .collect();
    // every character of every channel with its time, confidence and channel (as `pause-v1`'s dump);
    // lets a view rule that needs the per-character confidence be checked on this suite
    let chars: Vec<serde_json::Value> = obs
        .iter()
        .map(|o| {
            json!({
                "t": o.ch.time_s, "text": chars_to_string(std::slice::from_ref(&o.ch)),
                "conf": o.ch.confidence, "channel": o.channel,
            })
        })
        .collect();
    let mut rec = json!({
        "cell": cell, "clip": clip, "reference": reference, "callsigns": callsigns,
        "freq_hz": freq_hz, "near_channels": near_channels,
        "text": station_text(obs, freq_hz),
        "text_merged": merged_text(obs, freq_hz),
        "text_per_channel": station_text(obs, freq_hz),
        "channels": channels,
        "chars": chars,
    });
    if near_channels > 1 {
        let spans: Vec<serde_json::Value> = ref_chars
            .iter()
            .map(|c| {
                json!({
                    "c": cw_core::token::decode(&[c.token]),
                    "t0": c.t_start, "t1": c.t_end,
                })
            })
            .collect();
        rec["ref_chars"] = json!(spans);
    }
    rec
}

/// The characters of the channels near the station merged in time order, as text: what
/// `measure_clip` scored before T21.17 (kept for the diagnostic dump, which shows both).
pub(crate) fn merged_text(obs: &[Observed], freq_hz: f64) -> String {
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - freq_hz).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars: Vec<DecodedChar> = prim.iter().map(|o| o.ch.clone()).collect();
    chars_to_string(&chars)
}

/// Decode audio and record every character with its channel frequency and emission time.
/// Returns (observed characters, decode time in seconds).
pub(crate) fn decode_observed(
    audio: &[f32],
    mode: Mode,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<(Vec<Observed>, f64)> {
    let (obs, _, seconds) = engine_events(audio, mode, decoder, afc_capture, None)?;
    Ok((obs, seconds))
}

/// The same with a context and its data: the characters, the other events and the decode time. With the rolling option of the
/// context the searches are settled after every block, so what comes too late does not depend on the load of the machine.
pub(crate) fn engine_events(
    audio: &[f32],
    mode: Mode,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
    context: Option<(&ContextConfig, EngineParts)>,
) -> Result<(Vec<Observed>, Vec<EngineEvent>, f64)> {
    let rolling = context.as_ref().is_some_and(|c| c.0.rolling);
    let cfg = EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: decoder.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: context.as_ref().map(|c| c.0.clone()),
    };
    let e = match context {
        Some((_, parts)) => Engine::with_parts(cfg, parts),
        None => Engine::new(cfg),
    };
    let mut e = e.map_err(|e| anyhow!("{e}"))?;
    if let Some(on) = afc_capture {
        e.set_afc_capture(on);
    }
    crate::engine_args::apply_bench_prosign_rule(&mut e);
    crate::engine_args::apply_bench_copy_guard(&mut e);
    crate::engine_args::apply_bench_qrn_guard(&mut e);
    let t0 = Instant::now();
    let mut freqs: Vec<(u32, f64)> = Vec::new();
    let mut out = Vec::new();
    let mut others = Vec::new();
    let mut ev = Vec::new();
    let mut pushed = 0usize;
    let mut take = |ev: &mut Vec<EngineEvent>, emit_s: f64, out: &mut Vec<Observed>| {
        for x in ev.drain(..) {
            match x {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => freqs.push((channel, freq_hz)),
                EngineEvent::Char { channel, ch } => {
                    let freq_hz = freqs
                        .iter()
                        .find(|(c, _)| *c == channel)
                        .map_or(f64::NAN, |(_, f)| *f);
                    out.push(Observed {
                        channel,
                        freq_hz,
                        ch,
                        emit_s,
                    });
                }
                x => others.push(x),
            }
        }
    };
    for b in audio.chunks(CHUNK) {
        e.push_audio(b, &mut ev);
        if rolling {
            e.settle_context(&mut ev);
        }
        pushed += b.len();
        take(&mut ev, pushed as f64 / FS, &mut out);
    }
    e.finish(&mut ev);
    take(&mut ev, pushed as f64 / FS, &mut out);
    let seconds = t0.elapsed().as_secs_f64();
    Ok((out, others, seconds))
}

fn mode_of(tune: PileupTune, freq_hz: f64) -> Mode {
    match tune {
        PileupTune::Fixed => Mode::Fixed { freq_hz },
        PileupTune::Multi => Mode::Multi {
            max_channels: MULTI_CHANNELS,
        },
    }
}

struct ClipResult {
    m: ClipMeasure,
    audio_s: f64,
    decode_s: f64,
    /// `--dump-clips`: what the decoder wrote around the station (no number is derived from it).
    dump: Option<serde_json::Value>,
}

fn run_clip(
    cell: &PileupCell,
    clip: u32,
    decoder: &DecoderKind,
    tr_cfg: &TrackerConfig,
    afc_capture: Option<bool>,
    dump: bool,
) -> Result<ClipResult> {
    let sc = pileup_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    let freq = sc.primary.tx.freq_hz;
    let (obs, dt) = decode_observed(&audio, mode_of(cell.tune, freq), decoder, afc_capture)?;
    let t_first = labels.chars.first().map_or(sc.lead_in_s, |c| c.t_start);
    let m = measure_clip(
        &obs,
        &Truth {
            text: &labels.text,
            callsigns: &sc.callsigns,
            freq_hz: freq,
            t_first,
        },
        tr_cfg,
    );
    let dump = dump.then(|| {
        let mut d = station_dump(
            cell.name,
            clip,
            &labels.text,
            &sc.callsigns,
            freq,
            &labels.chars,
            &obs,
        );
        d["t_first"] = json!(t_first);
        d
    });
    Ok(ClipResult {
        m,
        audio_s: labels.duration_s,
        decode_s: dt,
        dump,
    })
}

/// (false characters, audio seconds, decode seconds) of one noise-only clip.
fn run_silence(
    clip: u32,
    tune: PileupTune,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<(u64, f64, f64)> {
    let sc = bench_silence_scenario(clip);
    let (audio, labels) = render(&sc);
    let (obs, dt) = decode_observed(&audio, mode_of(tune, 600.0), decoder, afc_capture)?;
    let n = obs.iter().filter(|o| o.ch.token != SPACE).count() as u64;
    Ok((n, labels.duration_s, dt))
}

/// Linear-interpolated quantile `q` in 0..=1 of `v` (sorted inside); `None` when empty.
pub(crate) fn quantile(v: &[f64], q: f64) -> Option<f64> {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return None;
    }
    s.sort_by(f64::total_cmp);
    let pos = q.clamp(0.0, 1.0) * (s.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    Some(s[lo] + (s[hi] - s[lo]) * (pos - lo as f64))
}

fn ratio(n: u64, d: u64) -> f64 {
    n as f64 / d.max(1) as f64
}

fn opt(v: Option<f64>, digits: usize) -> String {
    v.map_or("–".to_string(), |x| format!("{x:.digits$}"))
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune || a.auto_tune || a.conds.is_some() {
        bail!(
            "--context, --tune, --auto-tune and --conds do not apply to {}",
            a.suite
        );
    }
    if clips < PILEUP_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; intervals are reliable from {PILEUP_CLIPS} (use --clips {PILEUP_CLIPS})"
        );
    }
    let suite = if a.suite == "pileup-v2" {
        PileupSuite::V2
    } else {
        PileupSuite::V1
    };
    let cells = pileup_cells_for(suite);
    let tr_cfg = a.tracker_config();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(
            &cells[ci],
            a.clip_start + k,
            kind,
            &tr_cfg,
            a.capture_override(),
            a.dump_clips.is_some(),
        )
    })?;
    if let Some(p) = &a.dump_clips {
        // `audio_s` (T21.21) lets a report turn counts into rates per minute of audio
        let all: Vec<serde_json::Value> = results
            .iter()
            .filter_map(|r| r.dump.as_ref().map(|d| (d, r.audio_s)))
            .filter(|(d, _)| {
                a.dump_cell
                    .as_deref()
                    .is_none_or(|n| d["cell"].as_str().is_some_and(|c| c.contains(n)))
            })
            .map(|(d, audio_s)| {
                let mut d = d.clone();
                d["audio_s"] = json!(audio_s);
                d
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&all)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let sil_jobs: Vec<(PileupTune, u32)> = [PileupTune::Fixed, PileupTune::Multi]
        .into_iter()
        .flat_map(|t| (0..SILENCE_CLIPS).map(move |k| (t, k)))
        .collect();
    let silence = parallel(sil_jobs.len(), threads, |i| {
        run_silence(sil_jobs[i].1, sil_jobs[i].0, kind, a.capture_override())
    })?;

    let mut out_cells = Vec::new();
    let mut out_clips = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r: Vec<&ClipMeasure> = results[ci * clips as usize..(ci + 1) * clips as usize]
            .iter()
            .map(|x| &x.m)
            .collect();
        let sum = |f: fn(&ClipMeasure) -> u64| -> u64 { r.iter().map(|x| f(x)).sum() };
        let col = |f: fn(&ClipMeasure) -> u64| -> Vec<u64> { r.iter().map(|x| f(x)).collect() };
        let interval = |k: u64, num: &[u64], den: &[u64]| {
            let mut rng = Rng::from_seed(mix(suite.seed() ^ 0xB007)).fork(c.id * 10 + k);
            bootstrap_ratio_ci(num, den, REPS, &mut rng)
        };
        let (errors, ref_len) = (sum(|x| x.errors), sum(|x| x.ref_len));
        let (found, total) = (sum(|x| x.found), sum(|x| x.total));
        let (prec_ok, prec_total) = (sum(|x| x.prec_ok), sum(|x| x.prec_total));
        let cer_ci = interval(0, &col(|x| x.errors), &col(|x| x.ref_len));
        let call_ci = interval(2, &col(|x| x.found), &col(|x| x.total));
        let delays: Vec<f64> = r.iter().filter_map(|x| x.first_char_delay_s).collect();
        let no_output = r.len() - delays.len();
        let lags: Vec<f64> = r
            .iter()
            .flat_map(|x| x.emit_lag_s.iter().copied())
            .collect();
        let lead_false = sum(|x| x.lead_in_false);
        let lead_s: f64 = r.iter().map(|x| x.lead_in_s).sum();
        let lead_per_min = lead_false as f64 / (lead_s / 60.0).max(1e-9);
        let cands: Vec<(f32, bool)> = r
            .iter()
            .flat_map(|x| x.candidates.iter().copied())
            .collect();
        let at_coverage: Vec<_> = COVERAGES
            .iter()
            .map(|&cov| {
                let (ok, taken) = precision_at_coverage(&cands, cov);
                json!({"coverage": cov, "correct": ok, "taken": taken,
                       "precision": (taken > 0).then_some(ok as f64 / taken as f64)})
            })
            .collect();
        let (d50, d90) = (quantile(&delays, 0.5), quantile(&delays, 0.9));
        let (l50, l90) = (quantile(&lags, 0.5), quantile(&lags, 0.9));
        out_cells.push(json!({
            "id": c.id, "seed_id": c.seed_id, "name": c.name, "mode": c.tune.name(),
            "snr_db": c.snr_db, "repeats": c.repeats, "others": c.others,
            "call_acc": ratio(found, total), "call_acc_ci": [call_ci.0, call_ci.1],
            "calls_found": found, "calls_total": total,
            "cer": ratio(errors, ref_len), "cer_ci": [cer_ci.0, cer_ci.1],
            "errors": errors, "ref_tokens": ref_len,
            "call_precision_raw": ratio(prec_ok, prec_total),
            "call_precision_ok": prec_ok, "call_precision_total": prec_total,
            "call_precision_at_coverage": at_coverage,
            "tracker": {
                "eval": sum(|x| x.tr_eval), "eval_wrong": sum(|x| x.tr_eval_wrong),
                "clips_covered": sum(|x| x.tr_covered), "clips": r.len(),
                "any": sum(|x| x.tr_any), "any_wrong": sum(|x| x.tr_any_wrong),
                "wrong_merges": sum(|x| x.tr_wrong_merges),
            },
            "first_char_delay_s": {"median": d50, "p90": d90, "clips": delays.len(),
                                    "clips_without_output": no_output},
            "emit_lag_s": {"median": l50, "p90": l90, "chars": lags.len()},
            "lead_in_false_chars": lead_false, "lead_in_s": lead_s,
            "lead_in_false_per_min": (c.others == 0).then_some(lead_per_min),
        }));
        for (k, x) in r.iter().enumerate() {
            out_clips.push(json!({
                "cell": c.name, "clip": a.clip_start + k as u32, "errors": x.errors, "ref_tokens": x.ref_len,
                "calls_found": x.found, "first_char_delay_s": x.first_char_delay_s,
                "lead_in_false_chars": x.lead_in_false,
            }));
        }
        rows.push(format!(
            "| {} | {} | {:+.0} | {} [{}–{}] | {} [{}–{}] | {} | {} / {} | {} / {} | {} | {} |",
            c.name,
            c.tune.name(),
            c.snr_db,
            pct(ratio(found, total)),
            pct(call_ci.0),
            pct(call_ci.1),
            pct(ratio(errors, ref_len)),
            pct(cer_ci.0),
            pct(cer_ci.1),
            if prec_total == 0 {
                "–".to_string()
            } else {
                pct(ratio(prec_ok, prec_total))
            },
            opt(d50, 2),
            opt(d90, 2),
            opt(l50, 2),
            opt(l90, 2),
            no_output,
            if c.others == 0 {
                format!("{lead_per_min:.2}")
            } else {
                "–".to_string()
            },
        ));
    }
    let mut sil = Vec::new();
    for t in [PileupTune::Fixed, PileupTune::Multi] {
        let s: Vec<&(u64, f64, f64)> = sil_jobs
            .iter()
            .zip(&silence)
            .filter(|(j, _)| j.0 == t)
            .map(|(_, r)| r)
            .collect();
        let n: u64 = s.iter().map(|x| x.0).sum();
        let audio: f64 = s.iter().map(|x| x.1).sum();
        sil.push((t, n as f64 / (audio / 60.0).max(1e-9)));
    }
    let audio_total: f64 =
        results.iter().map(|r| r.audio_s).sum::<f64>() + silence.iter().map(|r| r.1).sum::<f64>();
    let decode_total: f64 =
        results.iter().map(|r| r.decode_s).sum::<f64>() + silence.iter().map(|r| r.2).sum::<f64>();
    let realtime = audio_total / decode_total.max(1e-9);
    let result = json!({
        "suite": a.suite, "afc_capture": a.capture_override(), "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "tracker_config": {"min_conf": tr_cfg.min_conf, "max_freq_diff_hz": tr_cfg.max_freq_diff_hz, "max_gap_s": tr_cfg.max_gap_s},
        "multi_channels": MULTI_CHANNELS, "primary_tol_hz": PRIMARY_TOL_HZ,
        "onset_slack_s": ONSET_SLACK_S, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "cells": out_cells, "clips": out_clips,
        "false_chars_per_min": {
            "fixed": sil[0].1, "multi": sil[1].1,
        },
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| cell | mode | SNR dB | call acc % [95% CI] | CER % [95% CI] | raw call precision % | first char delay s (median / p90) | emit lag s (median / p90) | clips without output | lead-in false chars/min |\n|---|---|---:|---|---|---:|---|---|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!(
        "\nFalse characters per minute (noise only): fixed {:.2}, multi {:.2}",
        sil[0].1, sil[1].1
    );
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;
    use cw_sim::pileup::pileup_cells;

    fn obs(channel: u32, freq_hz: f64, c: char, time_s: f64, emit_s: f64) -> Observed {
        let token = if c == ' ' {
            SPACE
        } else {
            encode(&c.to_string()).unwrap()[0]
        };
        Observed {
            channel,
            freq_hz,
            ch: DecodedChar::new(token, time_s, 0.9),
            emit_s,
        }
    }

    fn word(channel: u32, f: f64, w: &str, t0: f64, emit_delay: f64) -> Vec<Observed> {
        w.chars()
            .enumerate()
            .map(|(i, c)| {
                let t = t0 + 0.3 * i as f64;
                obs(channel, f, c, t, t + emit_delay)
            })
            .collect()
    }

    #[test]
    fn measures_of_a_clean_clip() {
        let calls = vec!["SP9ABC".to_string()];
        let truth = Truth {
            text: "SP9ABC",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 10.0,
        };
        let o = word(0, 600.0, "SP9ABC", 10.05, 0.4);
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        assert_eq!((m.found, m.total, m.errors, m.ref_len), (1, 1, 0, 6));
        assert_eq!((m.prec_ok, m.prec_total), (1, 1));
        assert!((m.first_char_delay_s.unwrap() - 0.05).abs() < 1e-9);
        assert_eq!(m.emit_lag_s.len(), 6);
        assert!(m.emit_lag_s.iter().all(|x| (x - 0.4).abs() < 1e-9));
        assert_eq!(m.lead_in_false, 0);
        assert!((m.lead_in_s - 9.5).abs() < 1e-9);
    }

    #[test]
    fn a_channel_reopened_after_a_pause_is_a_new_word() {
        // class (a): the first channel closes in a long pause, the second opens at the same
        // frequency; the product shows two rows, so the texts must not be glued together
        let calls = vec!["SP9ABC".to_string(), "DL1XYZ".to_string()];
        let truth = Truth {
            text: "SP9ABC DL1XYZ",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 1.0,
        };
        let mut o = word(0, 600.0, "SP9ABC", 1.05, 0.2);
        o.extend(word(1, 601.0, "DL1XYZ", 30.0, 0.2));
        assert_eq!(station_text(&o, 600.0), "SP9ABC DL1XYZ");
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        // glued ("SP9ABCDL1XYZ") neither callsign would be a whole word
        assert_eq!((m.found, m.total, m.errors, m.ref_len), (2, 2, 0, 13));
        assert_eq!((m.prec_ok, m.prec_total), (2, 2));
        // the timing measures still see every character of the station in time order
        assert_eq!(m.emit_lag_s.len(), 12);
        // channels are ordered by their first character, not by their id
        for x in &mut o {
            x.channel = 1 - x.channel;
        }
        assert_eq!(station_text(&o, 600.0), "SP9ABC DL1XYZ");
    }

    #[test]
    fn one_transmission_split_over_two_channels_is_shown_split() {
        // class (b): the channel dropped and reopened in the middle of the callsign. Glued, the
        // word happened to come back; the product shows two rows, and the measure now says so.
        let calls = vec!["SP9ABC".to_string()];
        let truth = Truth {
            text: "SP9ABC",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 1.0,
        };
        let mut o = word(0, 600.0, "SP9", 1.05, 0.2);
        o.extend(word(1, 600.5, "ABC", 2.0, 0.2));
        assert_eq!(merged_text(&o, 600.0), "SP9ABC");
        assert_eq!(station_text(&o, 600.0), "SP9 ABC");
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        assert_eq!((m.found, m.total), (0, 1));
        assert_eq!(m.errors, 1, "one inserted space");
        // overlapping channels (class c) are not interleaved: each channel keeps its own text
        let mut ov = word(0, 600.0, "AB", 1.0, 0.1);
        ov.extend(word(1, 610.0, "CD", 1.1, 0.1));
        assert_eq!(station_text(&ov, 600.0), "AB CD");
        // a single channel is unchanged, and a channel outside the tolerance is not part of it
        let mut one = word(0, 600.0, "SP9ABC", 1.0, 0.1);
        assert_eq!(station_text(&one, 600.0), merged_text(&one, 600.0));
        one.extend(word(3, 900.0, "K", 2.0, 0.1));
        assert_eq!(station_text(&one, 600.0), "SP9ABC");
    }

    #[test]
    fn tracker_measures_repeats_wrong_words_and_wrong_merges() {
        let calls = vec!["SP9ABC".to_string()];
        let truth = Truth {
            text: "SP9ABC SP9ABC",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 10.0,
        };
        let sp = |t: f64| obs(0, 600.0, ' ', t, t);
        let cfg = TrackerConfig::default();
        // two correct repeats: one candidate with seen 2, correct, covered
        let mut o = word(0, 600.0, "SP9ABC", 10.0, 0.4);
        o.push(sp(12.0));
        o.extend(word(0, 600.0, "SP9ABC", 14.0, 0.4));
        o.push(sp(16.0));
        let m = measure_clip(&o, &truth, &cfg);
        assert_eq!((m.tr_eval, m.tr_eval_wrong, m.tr_covered), (1, 0, 1));
        assert_eq!((m.tr_any, m.tr_any_wrong, m.tr_wrong_merges), (1, 0, 0));
        // two repeats that agree on a wrong call: counted, wrong, not covered
        let mut o = word(0, 600.0, "SP9ABD", 10.0, 0.4);
        o.push(sp(12.0));
        o.extend(word(0, 600.0, "SP9ABD", 14.0, 0.4));
        o.push(sp(16.0));
        let m = measure_clip(&o, &truth, &cfg);
        assert_eq!((m.tr_eval, m.tr_eval_wrong, m.tr_covered), (1, 1, 0));
        // heard once: candidate, but not evaluated (needs seen >= 2)
        let mut o = word(0, 600.0, "SP9ABC", 10.0, 0.4);
        o.push(sp(12.0));
        let m = measure_clip(&o, &truth, &cfg);
        assert_eq!((m.tr_eval, m.tr_any, m.tr_covered), (0, 1, 0));
        // a station 200 Hz away is outside the band: not counted at all
        let mut o = word(1, 800.0, "DL1XYZ", 10.0, 0.4);
        o.push(obs(1, 800.0, ' ', 12.0, 12.0));
        o.extend(word(1, 800.0, "DL1XYZ", 14.0, 0.4));
        o.push(obs(1, 800.0, ' ', 16.0, 16.0));
        let m = measure_clip(&o, &truth, &cfg);
        assert_eq!((m.tr_eval, m.tr_any, m.tr_wrong_merges), (0, 0, 0));
        // with a very wide frequency limit the primary's word is merged with the neighbour's
        // repeat: a merge across the band edge
        let wide = TrackerConfig {
            max_freq_diff_hz: 500.0,
            ..TrackerConfig::default()
        };
        let mut o = word(0, 600.0, "SP9ABC", 10.0, 0.4);
        o.push(sp(12.0));
        o.extend(word(1, 800.0, "SP9ABC", 14.0, 0.4));
        o.push(obs(1, 800.0, ' ', 16.0, 16.0));
        let m = measure_clip(&o, &truth, &wide);
        assert_eq!(m.tr_wrong_merges, 1);
        assert_eq!(m.tr_eval, 0); // not inside the band as a whole
    }

    #[test]
    fn late_channel_loses_the_start() {
        // multi: the channel opens late, the first two characters are lost
        let calls = vec!["SP9ABC".to_string()];
        let truth = Truth {
            text: "SP9ABC",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 10.0,
        };
        let o = word(3, 604.0, "9ABC", 10.6, 0.2);
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        assert_eq!((m.found, m.total), (0, 1));
        assert_eq!((m.errors, m.ref_len), (2, 6));
        assert_eq!((m.prec_ok, m.prec_total), (0, 1));
        assert!((m.first_char_delay_s.unwrap() - 0.6).abs() < 1e-9);
    }

    #[test]
    fn other_stations_and_lead_in_noise() {
        let calls = vec!["DL1XYZ".to_string()];
        let truth = Truth {
            text: "DL1XYZ DL1XYZ",
            callsigns: &calls,
            freq_hz: 700.0,
            t_first: 8.0,
        };
        let mut o = Vec::new();
        // noise characters on the primary's channel before it starts: false, and counted in
        // the text, but not as the first character
        o.push(obs(0, 700.0, 'E', 3.0, 3.1));
        o.push(obs(0, 700.0, 'T', 7.6, 7.7)); // inside the slack: not false
        o.extend(word(0, 700.0, "DL1XYZ", 8.1, 0.3));
        o.push(obs(0, 700.0, ' ', 10.0, 10.3));
        o.extend(word(0, 700.0, "DL1XYZ", 10.2, 0.3));
        // another station 200 Hz away, before and during: not the primary's text
        o.extend(word(1, 900.0, "K1ABC", 2.0, 0.3));
        o.extend(word(1, 900.0, "TEST", 9.0, 0.3));
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        assert_eq!((m.found, m.total), (1, 1));
        // reference 13 tokens; the hypothesis starts with the noise characters E and T
        assert_eq!(m.ref_len, 13);
        assert!(m.errors >= 2);
        // the first character at or after t_first - 0.5 is the 'T' at 7.6
        assert!((m.first_char_delay_s.unwrap() + 0.4).abs() < 1e-9);
        // E at 3.0 on the primary, K1ABC (5) at 2.0..3.2 on the other station
        assert_eq!(m.lead_in_false, 6);
        // emission lags of the primary's 14 non-space characters (E, T and two callsigns)
        assert_eq!(m.emit_lag_s.len(), 14);
    }

    #[test]
    fn no_output_has_no_delay() {
        let calls = vec!["SP9ABC".to_string()];
        let truth = Truth {
            text: "SP9ABC",
            callsigns: &calls,
            freq_hz: 600.0,
            t_first: 10.0,
        };
        let o = word(1, 900.0, "TEST", 11.0, 0.3);
        let m = measure_clip(&o, &truth, &TrackerConfig::default());
        assert_eq!(m.first_char_delay_s, None);
        assert_eq!((m.errors, m.found), (6, 0));
        assert!(m.emit_lag_s.is_empty());
    }

    #[test]
    fn quantiles() {
        assert_eq!(quantile(&[], 0.5), None);
        let v = [3.0, 1.0, 2.0, 4.0, 5.0];
        assert!((quantile(&v, 0.5).unwrap() - 3.0).abs() < 1e-12);
        assert!((quantile(&v, 0.9).unwrap() - 4.6).abs() < 1e-12);
        assert!((quantile(&[7.0], 0.9).unwrap() - 7.0).abs() < 1e-12);
    }

    #[test]
    fn dump_lists_channels_and_texts_and_does_not_change_the_measure() {
        // two channels at the station (the first closed, the second opened later) and a far one
        let mut o = word(0, 600.0, "SP9", 1.0, 0.1);
        let mut b = word(1, 601.0, "ABC", 20.0, 0.1);
        o.append(&mut b);
        o.extend(word(2, 900.0, "K", 5.0, 0.1));
        let spans = vec![CharSpan {
            token: cw_core::token::encode("S").unwrap()[0],
            t_start: 1.0,
            t_end: 1.2,
        }];
        let calls = vec!["SP9ABC".to_string()];
        let d = station_dump("cell", 7, "SP9ABC", &calls, 600.0, &spans, &o);
        assert_eq!(d["near_channels"], 2);
        assert_eq!(d["text_merged"], "SP9ABC");
        assert_eq!(d["text_per_channel"], "SP9 ABC");
        assert_eq!(d["channels"].as_array().map(Vec::len), Some(3));
        assert_eq!(d["channels"][2]["near"], false);
        // every character of every channel, with its time, confidence and channel
        let chars = d["chars"].as_array().unwrap();
        assert_eq!(chars.len(), o.len());
        assert!(chars.iter().all(|c| c["t"].is_f64()
            && c["conf"].is_f64()
            && c["channel"].is_u64()
            && c["text"].is_string()));
        assert_eq!(d["ref_chars"][0]["c"], "S");
        // one channel near the station: no reference characters
        let one = station_dump("cell", 7, "SP9", &calls, 600.0, &spans, &o[..3]);
        assert_eq!(one["near_channels"], 1);
        assert!(one.get("ref_chars").is_none());
        // dumping does not change the measure of a clip
        let cells = pileup_cells();
        let plain = run_clip(
            &cells[1],
            0,
            &DecoderKind::Classic,
            &TrackerConfig::default(),
            None,
            false,
        )
        .unwrap();
        let dumped = run_clip(
            &cells[1],
            0,
            &DecoderKind::Classic,
            &TrackerConfig::default(),
            None,
            true,
        )
        .unwrap();
        assert_eq!(plain.m, dumped.m);
        assert!(plain.dump.is_none());
        assert_eq!(
            dumped.dump.as_ref().map(|d| d["clip"].clone()),
            Some(0.into())
        );
    }

    #[test]
    fn decoding_is_deterministic_and_pairs_share_audio() {
        let cells = pileup_cells();
        let fixed = &cells[0];
        let multi = &cells[1];
        let (xa, la) = render(&pileup_scenario(fixed, 0));
        let (xb, _) = render(&pileup_scenario(multi, 0));
        assert!(xa.iter().zip(&xb).all(|(p, q)| p.to_bits() == q.to_bits()));
        let f = la.scenario.primary.tx.freq_hz;
        let (o1, _) = decode_observed(
            &xb,
            mode_of(PileupTune::Multi, f),
            &DecoderKind::Classic,
            None,
        )
        .unwrap();
        let (o2, _) = decode_observed(
            &xb,
            mode_of(PileupTune::Multi, f),
            &DecoderKind::Classic,
            None,
        )
        .unwrap();
        assert_eq!(o1, o2);
        // +10 dB, fixed: the callsign is decoded
        let r = run_clip(
            fixed,
            0,
            &DecoderKind::Classic,
            &TrackerConfig::default(),
            None,
            false,
        )
        .unwrap();
        assert_eq!((r.m.found, r.m.total), (1, 1));
        assert!(r.m.first_char_delay_s.unwrap().abs() < 0.5);
    }
}
