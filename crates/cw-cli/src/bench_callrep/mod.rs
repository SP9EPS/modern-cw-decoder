//! `cw-cli bench --suite callrep-v1` (T21.6): what are the repetitions of a callsign worth?
//!
//! Per clip, in `Fixed` mode on the station's tone with the neural decoder:
//!
//! * **raw**: the callsign is a whole word of the channel's text (any repetition), and how many
//!   of the repetitions are read right (`words_ok`, the single-reading accuracy);
//! * **tracker**: `CallTracker` (the settings of `--tracker-*`): the clip is *covered* when a
//!   candidate without `?` and heard at least twice is the callsign; wrong candidates counted;
//! * **context** (only with `--context --lm FILE`): the callsign is a whole word of the text with
//!   the revisions of the default context settings (`--scp` book, `--lm-weight`, `--call-bonus`)
//!   applied;
//! * **ceiling**: the callsign is a word of one of the N best hypotheses of the CTC prefix beam
//!   search (acoustic score only, `NullScorer`) of some finished transmission, for beam 16 and
//!   64 and N = 1, 3, 10, 50. The log-probability rows are produced by a replica of the
//!   run-time pipeline (`transmission_rows`: `ModelStream`, the 3 s state reset, the cut of
//!   transmissions of `ContextBuf`) from the features the engine captured; the replica's greedy
//!   tokens are compared with the engine's characters (`replica_mismatch`).
//!
//! * **posterior** (only with `--posterior`, T21.7): the `CallPosterior` of the readings of the
//!   same transmissions (`cw_lang::callposterior`), scored on the rows of the replica.
//!
//! The callsigns come from `--scp` (any callsign book); its SHA-256 is written into the result.
//! `--callrep-gate` and `--callrep-cells` only skip clips: the seed and the content of a clip
//! depend on (cell, clip index) alone.

use crate::bench_pileup::{
    measure_clip, station_dump, station_text, ClipMeasure, Observed, Truth, PRIMARY_TOL_HZ,
};
use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs, COVERAGES};
use crate::cmd_decode::{revised_text, RevOut};
use crate::corpus::parse_scp;
use crate::sha256::sha256_hex;
use anyhow::{anyhow, bail, Context, Result};
use cw_core::consts::VOCAB;
use cw_core::decoder::{DecodedChar, FeatFrame};
use cw_core::score::precision_at_coverage;
use cw_core::timing::out_time;
use cw_core::token::{decode, BLANK, SPACE};
use cw_decode::context::{END_BLANK_FRAMES, HARD_MAX_FRAMES, MAX_FRAMES};
use cw_decode::neural::SILENCE_RESET_FRAMES;
use cw_decode::{Model, ModelStream};
use cw_engine::{
    ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent, Mode,
};
use cw_lang::callposterior::{beam_variants, readings_of_rows, CandState, PriorHints};
use cw_lang::{beam_search, Calibration, CallBook, CallPosterior, NullScorer, PosteriorConfig};
use cw_sim::callrep::{
    callrep_cells, callrep_scenario, callrep_separate, CallGroup, CallrepBook, CallrepCell,
    CALLREP_CLIPS, CALLREP_SEED, CALLREP_SNRS_DB,
};
use cw_sim::render::render;
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;

mod replica;
mod report;
mod stats;

pub(crate) use replica::*;
use report::*;
pub(crate) use stats::*;

/// A selection of clips.
pub(super) type Pred<'a> = Box<dyn Fn(&ClipRes) -> bool + 'a>;
/// Beam widths of the ceiling.
pub(crate) const BEAMS: [usize; 2] = [16, 64];
/// Sizes N of the hypothesis list of the ceiling.
pub(crate) const NS: [usize; 4] = [1, 3, 10, 50];
/// Samples per `push_audio` call.
pub(super) const CHUNK: usize = 256;

/// Result of one clip.
#[derive(Clone, Debug, Default)]
pub(crate) struct ClipRes {
    pub(crate) cell: usize,
    pub(crate) clip: u32,
    pub(crate) group: usize,
    pub(crate) separate: bool,
    pub(crate) call: String,
    /// Raw text: the callsign is a whole word somewhere.
    pub(crate) raw_any: bool,
    /// Raw text: repetitions read right (whole words equal to the callsign, at most `repeats`).
    pub(crate) words_ok: u32,
    /// Raw text: some other whole word is an entry of the book one edit away from the callsign
    /// (a trap read as a book callsign, or a book callsign read as another one).
    pub(crate) raw_swap: bool,
    /// The same for the revised text (with `--context`).
    pub(crate) ctx_swap: bool,
    /// (confidence, correct) of the callsign-shaped words of the raw text.
    pub(crate) cands: Vec<(f32, bool)>,
    pub(crate) tr_covered: bool,
    pub(crate) tr_wrong: u64,
    pub(crate) tr_any_wrong: u64,
    /// With `--context`: the callsign is a whole word of the revised text.
    pub(crate) ctx_any: Option<bool>,
    /// Per beam of [`BEAMS`], per N of [`NS`]: the callsign is a word of one of the N best.
    pub(crate) ceil: [[bool; 4]; 2],
    /// The ceiling was measured for this clip (also when it found no transmission: then every
    /// hit is `false`).
    pub(crate) ceil_measured: bool,
    /// Transmissions the replica found.
    pub(crate) transmissions: usize,
    /// The replica's greedy tokens differ from the engine's characters.
    pub(crate) replica_mismatch: bool,
    /// With `--posterior`: what `CallPosterior` says.
    pub(crate) post: Option<PostClip>,
    pub(crate) audio_s: f64,
    pub(crate) decode_s: f64,
    /// `--dump-clips`: what the decoder wrote around the station (no number is derived from it).
    pub(crate) dump: Option<serde_json::Value>,
    /// With `--context --rolling` (general profile): `(late, settled)` of the context run, the
    /// revisions the engine dropped as late and the `Settled` events it sent (`None` otherwise).
    pub(crate) rolling: Option<(u64, u64)>,
}

/// What `CallPosterior` says about one clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PostClip {
    /// The best candidate of the best group, if the clip has one.
    pub(crate) top: Option<String>,
    /// Its `p` (after the calibration, if any) and the softmax before it.
    pub(crate) p: f32,
    pub(crate) p_raw: f32,
    pub(crate) state: Option<CandState>,
    pub(crate) in_book: bool,
    /// The best candidate is the callsign.
    pub(crate) correct: bool,
    /// Position (from 0) of the callsign among the listed candidates of the best group.
    pub(crate) rank: Option<usize>,
    /// Groups of readings, readings of the best group, listed candidates of the best group.
    pub(crate) groups: usize,
    pub(crate) readings: usize,
    pub(crate) listed: usize,
    /// The distinct readings of the best group.
    pub(crate) heard_as: Vec<String>,
}

/// Whole words of `text` equal to `call`: (any, count).
pub(crate) fn word_hits(call: &str, text: &str) -> (bool, u32) {
    let n = text.split(' ').filter(|w| *w == call).count() as u32;
    (n > 0, n)
}

/// `true` when a whole word of `text` other than `call` is an entry of `book` one edit away from
/// `call`.
pub(crate) fn book_swap(call: &str, text: &str, book: &CallrepBook) -> bool {
    text.split(' ').any(|w| {
        w != call
            && book.contains(w)
            && cw_core::score::edit_distance(w.as_bytes(), call.as_bytes()) == 1
    })
}

/// `[hit at N]` for N in [`NS`]: the callsign is a word of one of the first N hypotheses of some
/// transmission. `per_tx[t]` lists the hypotheses (best first) of transmission `t` as text.
pub(crate) fn ceiling_hits(call: &str, per_tx: &[Vec<String>]) -> [bool; 4] {
    let mut out = [false; 4];
    for hyps in per_tx {
        for (k, &n) in NS.iter().enumerate() {
            if hyps.iter().take(n).any(|h| word_hits(call, h).0) {
                out[k] = true;
            }
        }
    }
    out
}

/// What one engine run gives.
pub(super) struct Run {
    obs: Vec<Observed>,
    frames: Vec<FeatFrame>,
    revs: Vec<RevOut>,
    seconds: f64,
    /// With the rolling option of the context: `(Engine::rolling_late(), Settled events)`.
    rolling: Option<(u64, u64)>,
}

/// Decodes `audio` in `Fixed` mode; with `capture` the feature frames are kept, with `context` the
/// revisions are collected. With the rolling option of the context the searches are settled after
/// every block (the moment a revision comes out, and so whether it is late, does not depend on the
/// load of the machine) and the run counts the late revisions and the `Settled` events.
pub(super) fn run_engine(
    audio: &[f32],
    freq_hz: f64,
    decoder: &DecoderKind,
    capture: bool,
    context: Option<&ContextConfig>,
) -> Result<Run> {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz },
        decoder: decoder.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: capture,
        context: context.cloned(),
    })
    .map_err(|e| anyhow!("{e}"))?;
    let rolling = context.is_some_and(|c| c.rolling);
    let t0 = Instant::now();
    let mut ev = Vec::new();
    for b in audio.chunks(CHUNK) {
        e.push_audio(b, &mut ev);
        if rolling {
            e.settle_context(&mut ev);
        }
    }
    e.finish(&mut ev);
    let seconds = t0.elapsed().as_secs_f64();
    let rolling = rolling.then(|| {
        let settled = ev
            .iter()
            .filter(|x| matches!(x, EngineEvent::Settled { .. }))
            .count() as u64;
        (e.rolling_late(), settled)
    });
    let mut freqs: Vec<(u32, f64)> = Vec::new();
    let (mut obs, mut frames, mut revs) = (Vec::new(), Vec::new(), Vec::new());
    for x in ev {
        match x {
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => freqs.push((channel, freq_hz)),
            EngineEvent::Char { channel, ch } => {
                let f = freqs
                    .iter()
                    .find(|(c, _)| *c == channel)
                    .map_or(f64::NAN, |(_, f)| *f);
                obs.push(Observed {
                    channel,
                    freq_hz: f,
                    ch,
                    emit_s: 0.0,
                });
            }
            EngineEvent::Features { frames: fr, .. } => frames.extend(fr),
            EngineEvent::Revision {
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                ctx_tokens,
                ..
            } => revs.push(RevOut {
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                ctx_tokens,
            }),
            _ => {}
        }
    }
    Ok(Run {
        obs,
        frames,
        revs,
        seconds,
        rolling,
    })
}

/// Settings of a measurement.
pub(super) struct Setup<'a> {
    decoder: &'a DecoderKind,
    model: &'a Arc<Model>,
    tracker: cw_lang::TrackerConfig,
    context: Option<ContextConfig>,
    /// Clips with an index below this (counted from `clip_start`) also get the ceiling.
    ceiling_clips: u32,
    clip_start: u32,
    /// `--dump-clips` was given.
    dump: bool,
    /// With `--posterior`: the callsign book and the settings of `CallPosterior`.
    post: Option<(CallBook, PosteriorConfig)>,
}

/// The (cell, group) pairs the T21.7 gate needs (the final T21.7 gate, "T21.7: bramka ostateczna"):
/// book: (-9 dB, 2 repetitions), (-12, 4), (-6, 3-4), (-3, 1-4); random: every cell; trap: every
/// cell with SNR of at least -9 dB.
pub(crate) fn gate_needs(cell: &CallrepCell, group: usize) -> bool {
    let (snr, rep) = (cell.snr_db, cell.repeats);
    match group {
        0 => {
            (snr == -9.0 && rep == 2)
                || (snr == -12.0 && rep == 4)
                || (snr == -6.0 && rep >= 3)
                || snr == -3.0
        }
        1 => true,
        _ => snr >= -9.0,
    }
}

/// `CallPosterior` of one clip from the rows of its transmissions (with the output frame at
/// which each starts): the readings of every transmission, the variants of a beam of 16 (10
/// best hypotheses), no hints (the clip has one callsign and no exchange).
pub(super) fn posterior_clip(
    txs: &[(u64, Vec<f32>)],
    freq_hz: f64,
    call: &str,
    post: &CallPosterior,
) -> PostClip {
    let mut readings = Vec::new();
    let mut variants: Vec<String> = Vec::new();
    for (start, rows) in txs {
        readings.extend(readings_of_rows(
            rows,
            freq_hz,
            out_time(*start),
            post.config().margin_frames,
        ));
        for v in beam_variants(rows, 16, 10) {
            if !variants.contains(&v) {
                variants.push(v);
            }
        }
    }
    let groups = post.analyze(&readings, &variants, &PriorHints::default());
    let Some(best) = groups.first() else {
        return PostClip {
            groups: 0,
            ..PostClip::default()
        };
    };
    let top = best.candidates.first();
    PostClip {
        top: top.map(|c| c.text.clone()),
        p: top.map_or(0.0, |c| c.p),
        p_raw: top.map_or(0.0, |c| c.p_raw),
        state: top.map(|c| c.state),
        in_book: top.is_some_and(|c| c.in_book),
        correct: top.is_some_and(|c| c.text == call),
        rank: best.candidates.iter().position(|c| c.text == call),
        groups: groups.len(),
        readings: best.readings,
        listed: best.candidates.len(),
        heard_as: top.map(|c| c.heard_as.clone()).unwrap_or_default(),
    }
}

pub(super) fn run_clip(
    cell: (usize, &CallrepCell),
    clip: u32,
    book: &CallrepBook,
    s: &Setup,
) -> Result<ClipRes> {
    let sc = callrep_scenario(cell.1, clip, book).map_err(|e| anyhow!("{e}"))?;
    let (audio, labels) = render(&sc);
    let freq = sc.primary.tx.freq_hz;
    let call = sc.callsigns[0].clone();
    let want_ceiling = clip - s.clip_start < s.ceiling_clips;
    let a = run_engine(
        &audio,
        freq,
        s.decoder,
        want_ceiling || s.post.is_some(),
        None,
    )?;
    let t_first = labels.chars.first().map_or(sc.lead_in_s, |c| c.t_start);
    let m: ClipMeasure = measure_clip(
        &a.obs,
        &Truth {
            text: &sc.primary.text,
            callsigns: &sc.callsigns,
            freq_hz: freq,
            t_first,
        },
        &s.tracker,
    );
    let text = station_text(&a.obs, freq);
    let (_, ok) = word_hits(&call, &text);
    let mut decode_s = a.seconds;
    let mut res = ClipRes {
        cell: cell.0,
        clip,
        group: (clip % 3) as usize,
        separate: callrep_separate(clip, cell.1.repeats),
        call: call.clone(),
        raw_any: m.found > 0,
        raw_swap: book_swap(&call, &text, book),
        cands: m.candidates.clone(),
        words_ok: ok.min(cell.1.repeats),
        tr_covered: m.tr_covered > 0,
        tr_wrong: m.tr_eval_wrong,
        tr_any_wrong: m.tr_any_wrong,
        audio_s: labels.duration_s,
        dump: s.dump.then(|| {
            station_dump(
                &cell.1.name,
                clip,
                &sc.primary.text,
                &sc.callsigns,
                freq,
                &labels.chars,
                &a.obs,
            )
        }),
        ..ClipRes::default()
    };
    if let Some(cx) = &s.context {
        let b = run_engine(&audio, freq, s.decoder, false, Some(cx))?;
        decode_s += b.seconds;
        let mut all: Vec<DecodedChar> = b.obs.iter().map(|o| o.ch.clone()).collect();
        all.sort_by(|x, y| x.time_s.total_cmp(&y.time_s));
        let revised = if b.revs.is_empty() {
            cw_core::decoder::chars_to_string(&all)
        } else {
            let r: Vec<&RevOut> = b.revs.iter().collect();
            revised_text(&all, &r)
        };
        res.ctx_any = Some(word_hits(&call, &revised).0);
        res.ctx_swap = book_swap(&call, &revised, book);
        res.rolling = b.rolling;
    }
    if want_ceiling || s.post.is_some() {
        let t0 = Instant::now();
        let txs_at = transmission_rows_at(s.model, &a.frames)?;
        if want_ceiling {
            let txs: Vec<&Vec<f32>> = txs_at.iter().map(|(_, r)| r).collect();
            res.ceil_measured = true;
            res.transmissions = txs.len();
            let replica: Vec<u8> = txs
                .iter()
                .flat_map(|r| greedy_tokens(r))
                .filter(|&t| t != SPACE)
                .collect();
            let engine: Vec<u8> = a
                .obs
                .iter()
                .map(|o| o.ch.token)
                .filter(|&t| t != SPACE)
                .collect();
            res.replica_mismatch = replica != engine;
            for (bi, &beam) in BEAMS.iter().enumerate() {
                let per_tx: Vec<Vec<String>> = txs.iter().map(|r| hypotheses(r, beam)).collect();
                res.ceil[bi] = ceiling_hits(&call, &per_tx);
            }
        }
        if let Some((book_cw, cfg)) = &s.post {
            let post = CallPosterior::new(book_cw, cfg.clone());
            res.post = Some(posterior_clip(&txs_at, freq, &call, &post));
        }
        decode_s += t0.elapsed().as_secs_f64();
    }
    res.decode_s = decode_s;
    Ok(res)
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.tune || a.auto_tune || a.conds.is_some() {
        bail!("--tune, --auto-tune and --conds do not apply to callrep-v1");
    }
    let DecoderKind::Neural { model_dir } = kind else {
        bail!("callrep-v1 needs --decoder neural");
    };
    if a.context {
        cw_engine::check_search(a.length_bonus, a.beam, a.n_best).map_err(|e| anyhow!("{e}"))?;
    }
    let scp = a
        .scp
        .as_ref()
        .context("callrep-v1 needs --scp FILE (the callsign book the callsigns are drawn from)")?;
    let scp_bytes = std::fs::read(scp).with_context(|| format!("reading {}", scp.display()))?;
    let scp_sha = sha256_hex(&scp_bytes);
    let calls = parse_scp(&String::from_utf8_lossy(&scp_bytes));
    let book = CallrepBook::new(&calls);
    let model = Arc::new(
        Model::load(model_dir).map_err(|e| anyhow!("loading {}: {e}", model_dir.display()))?,
    );
    let context = if a.context {
        let lm_path = a.lm.clone().context("--context needs --lm FILE")?;
        let profile =
            ContextProfile::from_options(&a.profile, a.exchange.as_deref(), a.dx_call.as_deref())
                .map_err(|e| anyhow!("{e}"))?;
        // `--rolling` acts in the general profile only (a warning otherwise, the run as without)
        let rolling = a.rolling && crate::engine_args::rolling_applies(&profile);
        let mut c = ContextConfig {
            cty_path: None,
            lm_path,
            scp_path: Some(scp.clone()),
            lm_weight: a.lm_weight,
            call_bonus: a.call_bonus,
            profile,
            length_bonus: a.length_bonus,
            beam: a.beam,
            n_best: a.n_best,
            lm_mode: a.lm_mode,
            memory: a.memory,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
        };
        // the word scorer (T48.7) acts in the general profile only (a warning otherwise, the run
        // as without)
        a.words.apply(&mut c);
        c.validate().map_err(|e| anyhow!("{e}"))?;
        Some(c)
    } else {
        None
    };
    if clips < CALLREP_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {CALLREP_CLIPS} (use --clips {CALLREP_CLIPS})"
        );
    }
    let ceiling_clips = a.callrep.callrep_ceiling_clips.unwrap_or(clips).min(clips);
    let post = if a.callrep.posterior {
        let calibration = match &a.callrep.post_calibration {
            Some(f) => Some(
                serde_json::from_slice::<Calibration>(
                    &std::fs::read(f).with_context(|| format!("reading {}", f.display()))?,
                )
                .with_context(|| format!("parsing {}", f.display()))?,
            ),
            None => None,
        };
        let cfg = PosteriorConfig {
            beta: a.callrep.post_beta,
            gamma: a.callrep.post_gamma,
            delta: a.callrep.post_delta,
            margin_frames: a.callrep.post_margin,
            calibration,
            ..PosteriorConfig::default()
        };
        Some((CallBook::from_calls(calls.iter().cloned()), cfg))
    } else {
        None
    };
    let setup = Setup {
        decoder: kind,
        model: &model,
        tracker: a.tracker_config(),
        context,
        ceiling_clips,
        clip_start: a.clip_start,
        dump: a.dump_clips.is_some(),
        post,
    };
    let cells = callrep_cells();
    let wanted: Option<Vec<&str>> = a
        .callrep
        .callrep_cells
        .as_ref()
        .map(|s| s.split(',').collect());
    if let Some(w) = &wanted {
        for n in w {
            if !cells.iter().any(|c| c.name == *n) {
                bail!("--callrep-cells: no cell named '{n}'");
            }
        }
    }
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .filter(|&ci| {
            wanted
                .as_ref()
                .is_none_or(|w| w.contains(&cells[ci].name.as_str()))
        })
        .flat_map(|ci| (0..clips).map(move |k| (ci, a.clip_start + k)))
        .filter(|&(ci, clip)| {
            !a.callrep.callrep_gate || gate_needs(&cells[ci], (clip % 3) as usize)
        })
        .collect();
    let wall = Instant::now();
    let res = parallel(jobs.len(), threads, |i| {
        let (ci, clip) = jobs[i];
        run_clip((ci, &cells[ci]), clip, &book, &setup)
    })?;
    let wall_s = wall.elapsed().as_secs_f64();
    if let Some(p) = &a.dump_clips {
        let all: Vec<&serde_json::Value> = res
            .iter()
            .filter_map(|r| r.dump.as_ref())
            .filter(|d| {
                a.dump_cell
                    .as_deref()
                    .is_none_or(|n| d["cell"].as_str().is_some_and(|c| c.contains(n)))
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&all)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    report(
        a,
        setup.context.as_ref(),
        decoder_name,
        &cells,
        &res,
        &scp_sha,
        calls.len(),
        &book,
        ceiling_clips,
        wall_s,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::ChannelDecoder;
    use cw_core::rng::Rng;
    use cw_decode::NeuralDecoder;
    use std::path::PathBuf;

    #[test]
    fn word_hits_counts_whole_words_only() {
        assert_eq!(word_hits("SP9ABC", "CQ SP9ABC SP9ABC"), (true, 2));
        assert_eq!(word_hits("SP9ABC", "SP9ABCD XSP9ABC"), (false, 0));
        assert_eq!(word_hits("SP9ABC", ""), (false, 0));
    }

    #[test]
    fn the_ceiling_counts_the_first_n_hypotheses_of_any_transmission() {
        let tx1: Vec<String> = (0..60)
            .map(|i| {
                if i == 20 {
                    "OK1X".to_string()
                } else {
                    format!("W{i}A")
                }
            })
            .collect();
        let tx2 = vec!["AA1A".to_string(), "OK1X".to_string()];
        // the callsign is the 21st hypothesis of the first and the 2nd of the second transmission
        assert_eq!(
            ceiling_hits("OK1X", std::slice::from_ref(&tx1)),
            [false, false, false, true]
        );
        assert_eq!(ceiling_hits("OK1X", &[tx1, tx2]), [false, true, true, true]);
        assert_eq!(ceiling_hits("OK1X", &[]), [false; 4]);
    }

    #[test]
    fn a_swap_is_another_book_word_one_edit_away() {
        let book = CallrepBook::new(&["SP9ABC", "SP9ABD", "DL1XYZ"]);
        assert!(book_swap("SP9ABX", "CQ SP9ABC", &book));
        assert!(!book_swap("SP9ABC", "CQ SP9ABC", &book));
        assert!(!book_swap("SP9ABX", "CQ DL1XYZ", &book));
        assert!(!book_swap("SP9ABX", "CQ SP9ABQ", &book));
        assert!(book_swap("SP9ABC", "SP9ABD", &book));
    }

    #[test]
    fn wilson_interval_brackets_the_share() {
        let (lo, hi) = wilson(48, 100);
        assert!(lo < 0.48 && 0.48 < hi && lo > 0.38 && hi < 0.58);
        assert_eq!(wilson(0, 0), (0.0, 1.0));
        let (lo, hi) = wilson(100, 100);
        assert!(lo > 0.95 && (hi - 1.0).abs() < 1e-9);
    }

    /// Traps and random callsigns are not in the real book (`databases/MASTER.SCP`); the test is
    /// skipped when the file is not there (the freeze test never needs it).
    #[test]
    fn traps_and_random_callsigns_are_not_in_the_real_book() {
        let path = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../databases/MASTER.SCP"
        ));
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: {} is not there", path.display());
            return;
        };
        let calls = parse_scp(&text);
        let book = CallrepBook::new(&calls);
        assert!(book.eligible().len() > 10_000);
        let mut seen = [0u32; 3];
        for c in callrep_cells().iter().step_by(7) {
            for clip in 0..30 {
                let sc = callrep_scenario(c, clip, &book).unwrap();
                let call = &sc.callsigns[0];
                let g = (clip % 3) as usize;
                seen[g] += 1;
                if g == 0 {
                    assert!(book.contains(call) && calls.contains(call), "{call}");
                } else {
                    assert!(!book.contains(call) && !calls.contains(call), "{call}");
                }
                if g == 2 {
                    let near = book
                        .eligible()
                        .iter()
                        .any(|e| cw_core::score::edit_distance(e.as_bytes(), call.as_bytes()) == 1);
                    assert!(near, "{call}");
                }
            }
        }
        assert!(seen.iter().all(|&n| n > 0));
    }

    /// `--rolling` (T48.4): the context run of a clip counts the late revisions and the `Settled`
    /// events, and a clip shorter than a segment keeps its revisions; skipped without the real
    /// book, as above.
    #[test]
    fn the_rolling_option_counts_and_keeps_the_revisions_of_a_short_clip() {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let scp = root.join("databases/MASTER.SCP");
        let Ok(text) = std::fs::read_to_string(&scp) else {
            eprintln!("skipped: {} is not there", scp.display());
            return;
        };
        let book = CallrepBook::new(&parse_scp(&text));
        let sc = callrep_scenario(&callrep_cells()[0], 0, &book).unwrap();
        let (audio, labels) = render(&sc);
        // the keyed part is shorter than a segment of the rolling option
        let span = labels.chars.last().unwrap().t_end - labels.chars[0].t_start;
        assert!(span < 8.0, "{span}");
        let decoder = DecoderKind::Neural {
            model_dir: root.join("models/cw-v1-s-v6"),
        };
        let cfg = |rolling| ContextConfig {
            cty_path: None,
            lm_path: root.join("models/lm-v1.json"),
            scp_path: Some(scp.clone()),
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
        };
        let freq = sc.primary.tx.freq_hz;
        let plain = run_engine(&audio, freq, &decoder, false, Some(&cfg(false))).unwrap();
        let rolled = run_engine(&audio, freq, &decoder, false, Some(&cfg(true))).unwrap();
        assert!(plain.rolling.is_none());
        let (late, settled) = rolled.rolling.unwrap();
        assert_eq!(late, 0);
        assert!(settled >= 1, "the end of the transmission settles it");
        let texts = |r: &Run| -> Vec<(String, String)> {
            r.revs
                .iter()
                .map(|x| (x.raw.clone(), x.ctx.clone()))
                .collect()
        };
        assert!(!plain.revs.is_empty());
        assert_eq!(texts(&rolled), texts(&plain));
        let chars = |r: &Run| -> Vec<u8> { r.obs.iter().map(|o| o.ch.token).collect() };
        assert_eq!(chars(&rolled), chars(&plain));
        // the word scorer (T48.7) runs in this suite too (the damage check of T48.9 needs it); the
        // raw characters are those of the run without it
        let mut words = cfg(false);
        words.words_path = Some(root.join("databases/scowl-60.txt"));
        words.abbrev_path = Some(root.join("databases/cw-abbrev.txt"));
        words.word_bonus = 1.0;
        words.word_letter_bonus = 0.3;
        assert!(words.words_wanted());
        let worded = run_engine(&audio, freq, &decoder, false, Some(&words)).unwrap();
        assert_eq!(chars(&worded), chars(&plain));
        assert!(worded.rolling.is_none());
    }

    #[test]
    fn the_gate_needs_144_cell_groups_of_the_192() {
        let cells = callrep_cells();
        let per_group: Vec<usize> = (0..3)
            .map(|g| cells.iter().filter(|c| gate_needs(c, g)).count())
            .collect();
        assert_eq!(per_group, vec![32, 64, 48]);
        let find = |n: &str| cells.iter().find(|c| c.name == n).unwrap();
        assert!(gate_needs(find("r2-9-machine-none"), 0));
        assert!(!gate_needs(find("r1-9-machine-none"), 0));
        assert!(gate_needs(find("r4-12-paddle-rayleigh"), 0));
        assert!(!gate_needs(find("r4-12-paddle-rayleigh"), 2));
        assert!(gate_needs(find("r1-3-paddle-none"), 2));
    }

    #[test]
    fn ece_and_the_paired_difference_follow_their_definitions() {
        assert_eq!(ece(&[]), 0.0);
        // perfectly calibrated bin: p = 0.75, 3 of 4 right
        assert!(ece(&[(0.75, true), (0.75, true), (0.75, true), (0.75, false)]).abs() < 1e-9);
        // p = 0.95 always wrong: error 0.95
        assert!((ece(&[(0.95, false), (0.95, false)]) - 0.95).abs() < 1e-6);
        // p = 1.0 goes to the last bin
        assert!((ece(&[(1.0, true)])).abs() < 1e-9);
        let (d, se) = paired_diff(30, 10, 100);
        assert!((d - 0.2).abs() < 1e-12);
        assert!((se - ((40.0 - 400.0 / 100.0) / 10000.0f64).sqrt()).abs() < 1e-12);
        assert_eq!(paired_diff(0, 0, 0), (0.0, 0.0));
        assert_eq!(paired_diff(5, 5, 50).0, 0.0);
    }

    fn post_clip(group: usize, in_book: bool, correct: bool, state: CandState, p: f32) -> ClipRes {
        ClipRes {
            group,
            post: Some(PostClip {
                top: Some("X".into()),
                p,
                p_raw: p,
                state: Some(state),
                in_book,
                correct,
                ..PostClip::default()
            }),
            ..ClipRes::default()
        }
    }

    #[test]
    fn a_false_swap_is_a_trap_read_as_a_book_callsign_unless_it_is_a_low_p_suggestion() {
        use CandState::*;
        assert!(is_false_swap(&post_clip(2, true, false, Heard, 0.3)));
        assert!(is_false_swap(&post_clip(2, true, false, Supported, 0.3)));
        assert!(!is_false_swap(&post_clip(2, true, false, Suggested, 0.5)));
        assert!(is_false_swap(&post_clip(2, true, false, Suggested, 0.95)));
        assert!(!is_false_swap(&post_clip(2, false, false, Heard, 0.99)));
        assert!(!is_false_swap(&post_clip(2, true, true, Heard, 0.99)));
        assert!(!is_false_swap(&post_clip(0, true, false, Heard, 0.99)));
        assert!(!is_false_swap(&ClipRes {
            group: 2,
            ..ClipRes::default()
        }));
    }

    #[test]
    fn the_gate_report_counts_items_and_decides_the_paired_rule() {
        let cells = callrep_cells();
        let ci = |n: &str| cells.iter().position(|c| c.name == n).unwrap();
        let mut res = Vec::new();
        // book, -9 dB, 2 repetitions: posterior right in 80 of 100 clips, context in 50
        for k in 0..100 {
            let mut r = post_clip(0, true, k < 80, CandState::Supported, 0.8);
            r.cell = ci("r2-9-machine-none");
            r.ctx_any = Some(k < 50);
            res.push(r);
        }
        let (lines, json, passed) = gate_report(&res, &cells);
        let text = lines.join("\n");
        assert!(text.contains("posterior only 30, context only 0"), "{text}");
        assert!(text.contains("not refuted"), "{text}");
        assert_eq!(json["refuted"], false);
        assert!(passed <= 5);
        // the same clips with the context as good as the posterior: refuted
        for r in &mut res {
            r.ctx_any = Some(r.post.as_ref().unwrap().correct);
        }
        let (_, json, _) = gate_report(&res, &cells);
        assert_eq!(json["refuted"], true);
    }

    #[test]
    fn the_posterior_of_a_clip_reads_the_rows_of_its_transmissions() {
        use cw_core::token::encode;
        let tok = |c: char| encode(&c.to_string()).unwrap()[0];
        let mut rows: Vec<f32> = Vec::new();
        let blank = {
            let mut r = vec![-30.0f32; VOCAB];
            r[0] = -1e-6;
            r
        };
        for _ in 0..4 {
            rows.extend(&blank);
        }
        for c in "SP9ABC".chars() {
            let mut r = vec![-30.0f32; VOCAB];
            r[0] = (0.02f64).ln() as f32;
            r[usize::from(tok(c))] = (0.98f64).ln() as f32;
            rows.extend(&r);
            rows.extend(&r);
            rows.extend(&blank);
        }
        for _ in 0..4 {
            rows.extend(&blank);
        }
        let book = CallBook::from_calls(["SP9ABC".to_string(), "SP9ABD".to_string()]);
        let post = CallPosterior::new(&book, PosteriorConfig::default());
        let txs = vec![(100u64, rows)];
        let c = posterior_clip(&txs, 600.0, "SP9ABC", &post);
        assert!(c.correct && c.rank == Some(0) && c.in_book);
        assert_eq!((c.groups, c.readings), (1, 1));
        assert_eq!(c.state, Some(CandState::Supported));
        let w = posterior_clip(&txs, 600.0, "SP9ABX", &post);
        assert!(!w.correct && w.rank.is_none() && w.top.as_deref() == Some("SP9ABC"));
        let none = posterior_clip(&[], 600.0, "SP9ABC", &post);
        assert_eq!(none, PostClip::default());
    }

    #[test]
    fn the_replica_has_the_greedy_tokens_of_the_decoder() {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/model-tiny"
        ));
        let model = Arc::new(Model::load(&dir).unwrap());
        let mut rng = Rng::from_seed(11);
        let frames: Vec<FeatFrame> = (0..3000)
            .map(|_| {
                let mut f = [0.0f32; 23];
                for v in &mut f {
                    *v = rng.range(-0.75, 3.0) as f32;
                }
                f
            })
            .collect();
        let txs = transmission_rows(&model, &frames).unwrap();
        assert!(txs.iter().all(|r| !r.is_empty() && r.len() % VOCAB == 0));
        let mut d = NeuralDecoder::new(Arc::clone(&model));
        let mut out = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            d.push_frame(i as u64, f, &mut out);
        }
        d.flush(&mut out);
        let engine: Vec<u8> = out
            .iter()
            .map(|c| c.token)
            .filter(|&t| t != SPACE)
            .collect();
        let replica: Vec<u8> = txs
            .iter()
            .flat_map(|r| greedy_tokens(r))
            .filter(|&t| t != SPACE)
            .collect();
        assert_eq!(replica, engine);
    }
}
