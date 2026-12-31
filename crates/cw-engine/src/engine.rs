//! The engine (T3.3).

use crate::copy_guard::{CopyGuard, CopyGuardConfig, MutedChannel, Peer};
use crate::cut_start::{morse_dots, FirstWord, CUT_GAP_DOTS};
use crate::error::EngineError;
use crate::final_text::{FinalTexts, Revised};
use crate::foreign::learn_foreign;
use crate::hole::{self, ChannelHoles, Hole};
use crate::lookback::{Lookback, LOOKBACK_S};
use crate::qrn_guard::{QrnDecision, QrnGuard, QrnGuardConfig, QrnMuted, QrnTrack};
use crate::row_parts::RowParts;
use crate::rtty_context::RttyAfter;
use crate::run_filter::{filter_tokens, text_with, RunFilter, RunLog};
use cw_classic::decoder::ClassicDecoder;
use cw_core::decoder::{
    ChannelDecoder, ChannelMemory, DecodedChar, FeatFrame, JudgedTo, KeyRun, ProsignRule, Revision,
    Transmission, TransmissionRows,
};
use cw_core::token::{decode, SPACE};
use cw_decode::context::{DEFAULT_BEAM, DEFAULT_N_BEST};
use cw_decode::second::{CallTree, HeardCalls, SecondConfig, SecondReader, WordTree};
use cw_decode::{DecodeError, Model, NeuralDecoder};
use cw_dsp::channel::Channel;
use cw_dsp::detector::{Detector, DetectorConfig, Track};
use cw_dsp::resample::Resampler;
use cw_dsp::spectrum::SpectrumAnalyzer;
use cw_lang::cty::CtyTable;
use cw_lang::exchtracker::is_numeric_format;
use cw_lang::turns::{FastTurns, FAST_AFTER_S, FAST_BEFORE_S};
use cw_lang::wf_letters::Stamp;
use cw_lang::zonecheck::{ZoneChecker, ZoneWarning};
use cw_lang::{
    ActiveCalls, CallBook, CallCandidate, CallScorer, CallTracker, CharTable, CombinedScorer,
    ContextProfile, LengthScorer, NgramModel, NgramScorer, Scorer, TrackerConfig, WordList,
    WordScorer,
};

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const CHUNK: usize = 256;
const REOPEN_HZ: f64 = 15.0;
/// T37.4, SPEC §14: at the end of the stream every channel gets this much (seconds, *tuned*)
/// of Gaussian noise at the level of the recent background, so that the feature and model windows
/// (the model looks about 0.4 s ahead) also cover the last element; without it a file that ends
/// right after the last element loses its last character.
const END_PAD_S: f64 = 0.6;
/// The background level for that noise is taken from the look-back audio: per spectrum bin the
/// median power over the rows, then the median over the bins of this band (Hz), so that keying,
/// stations next to the channel, impulses and the receiver filter do not raise it.
const END_PAD_BAND_HZ: (f64, f64) = (300.0, 2700.0);
/// Only a channel whose last element ended less than `END_PAD_S` before the end of the stream gets
/// the noise (otherwise the model has already seen past it): an element is at least
/// `END_MARK_FRAMES` consecutive feature frames with the level `4 · feature 1` (SPEC §8.4) of at
/// least `END_MARK_LEVEL` (*tuned*; about 15 dB over the noise reference, which single noise
/// peaks of one 32 ms window do not hold for 3 frames).
const END_MARK_LEVEL: f32 = 3.5;
/// The step of the feature frames, seconds (`cw_core::timing::frame_time`).
const FRAME_S: f64 = 0.004;
/// See [`END_MARK_LEVEL`].
const END_MARK_FRAMES: u32 = 3;
/// An element after so long without one is told at once ([`EngineEvent::KeyDown`]), seconds: longer than the space between two letters at 15 WPM.
const KEY_REST_S: f64 = 0.3;
/// The speed for it while the decoder knows none, and the silence that ends a word of RTTY (two characters).
const CUT_WPM: f32 = 20.0;
const CUT_RTTY_S: f64 = 0.4;
/// How long a hole in the sound is remembered, seconds: a channel that is opened after it hears the sound of a moment ago, and the text of the letters
/// comes late.
const HOLES_KEPT_S: f64 = 30.0;
/// The neural decoder gives a letter only when it has heard what follows. A channel that closes sooner after its last element, seconds, without that
/// letter ends in the middle of a word too (a change of the mode puts no noise after the sound): `SP9AB` of a whole `SP9ABC`.
const CUT_UNREAD_S: f64 = 0.8;
/// A last letter stamped at most so many dots before the end of its last element is read; the letter before it ended at least three dots and an element ago.
const CUT_STAMP_DOTS: f64 = 2.0;
/// Seed of the end-of-stream noise (`cw_core::rng`, SPEC §4): the same every time.
const END_PAD_SEED: u64 = 0x454E_445F_5041_4421;

/// Median over the bins of `END_PAD_BAND_HZ` of the per-bin median power over the spectrum rows
/// of `audio` (8 kHz); `None` with fewer than 8 rows.
fn median_band_power(audio: &[f32]) -> Option<f64> {
    use cw_dsp::spectrum::SPEC_BIN_HZ;
    let lo = (END_PAD_BAND_HZ.0 / SPEC_BIN_HZ).ceil() as usize;
    let hi = (END_PAD_BAND_HZ.1 / SPEC_BIN_HZ).floor() as usize;
    let mut rows: Vec<Vec<f32>> = Vec::new();
    SpectrumAnalyzer::new().process(audio, &mut |_, p| {
        rows.push(p.get(lo..=hi).map_or_else(Vec::new, <[f32]>::to_vec));
    });
    if rows.len() < 8 || rows[0].is_empty() {
        return None;
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut per_bin: Vec<f64> = (0..rows[0].len())
        .map(|k| median(&mut rows.iter().map(|r| f64::from(r[k])).collect()))
        .collect();
    Some(median(&mut per_bin))
}

/// [`median_band_power`] of white noise of standard deviation 1 (computed once).
fn unit_noise_band_power() -> f64 {
    static P: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        let mut rng = cw_core::rng::Rng::from_seed(END_PAD_SEED ^ 1);
        let x: Vec<f32> = (0..8000 * 4).map(|_| rng.normal() as f32).collect();
        median_band_power(&x).unwrap_or(1.0)
    })
}
/// The standard deviation of white noise that has the band power of `audio` (8 kHz); `None` with too little sound or silence.
fn noise_sigma(audio: &[f32]) -> Option<f64> {
    let p = median_band_power(audio)?;
    let unit = unit_noise_band_power();
    (p.is_finite() && p > 0.0 && unit > 0.0).then(|| (p / unit).sqrt())
}

/// The least sound before a hole that gives the level of its noise, samples (T44.46).
const FILL_HEARD: usize = 4000;
/// A hole that begins at most so many samples after the last one ended is the same place.
const FILL_TOUCH: u64 = 80;
/// T37.6, SPEC §14: keying puts weak detector tracks at odd multiples of the dot rate
/// (`WPM / 2.4` Hz) from a fast station. `Single` does not move its channel to such a track of its
/// own station: from this speed of the channel (WPM; below it the side tracks were not seen) …
const SIDEBAND_MIN_WPM: f64 = 30.0;
/// … for the odd multiples 3, 5 and 7 …
const SIDEBAND_HARMONICS: [f64; 3] = [3.0, 5.0, 7.0];
/// … within this fraction of the dot rate (*tuned*; positions measured within ±0.1, the speed
/// estimate within about ±3 %) …
const SIDEBAND_TOL: f64 = 0.25;
/// … when the track is at least this many dB weaker than the station (*tuned*).
const SIDEBAND_MIN_DB: f32 = 6.0;
/// For this long after a `Single` channel opens on a track (stream seconds, *tuned*) its speed
/// estimate has not settled yet, so it does not move to any track `SIDEBAND_MIN_DB` weaker than
/// its own (T37.6).
const SIDEBAND_HOLD_S: f64 = 1.5;

/// Whether `cand` sits where keying of the station on track `own`, at `wpm`, puts a side track
/// (T37.6): `SIDEBAND_MIN_DB` weaker and within `SIDEBAND_TOL` dot rates of an odd multiple
/// `SIDEBAND_HARMONICS` of the dot rate. Never below `SIDEBAND_MIN_WPM`.
fn is_keying_sideband(cand: &Track, own: &Track, wpm: f64) -> bool {
    if wpm.is_nan() || wpm < SIDEBAND_MIN_WPM || own.snr_db - cand.snr_db < SIDEBAND_MIN_DB {
        return false;
    }
    let fd = wpm / 2.4;
    let off = (cand.freq_hz - own.freq_hz).abs();
    SIDEBAND_HARMONICS
        .iter()
        .any(|k| (off - k * fd).abs() <= SIDEBAND_TOL * fd)
}
const MAX_INPUT: f32 = 4.0;
/// Limit of confirmed detector tracks in `Multi` (T26.1, SPEC §14): twice `DetectorConfig`'s 16,
/// so that a busy band does not evict (and then immediately re-create) tracks of live stations.
/// Other modes keep the detector default.
const MULTI_MAX_TRACKS: usize = 32;
/// In `Multi` AFC may move a channel from its own track towards another confirmed track or live
/// channel by at most this fraction of their distance (T29.2, SPEC §14, "AFC: sąsiednie stacje"),
/// so a channel stays closer to its own signal than to the neighbour's.
const NEIGHBOUR_KEEP_FRACTION: f64 = 0.4;
/// In `Multi` a channel stays this near the tone of its own track (T67.66, SPEC §14, "AFC: kanał na tonie swojego toru w trybie `multi`"): the
/// detector knows that tone within half a hertz, and goes on knowing it while a neighbour is louder.
const TRACK_KEEP_HZ: f64 = 2.0;
/// A channel reads a detector track when the track is within this distance (Hz) of its frequency
/// (the copy guard's tie-break by track level, T26.3).
const GUARD_TRACK_TOL_HZ: f64 = 6.0;

/// The frequency interval AFC may use for a channel whose own track is at `own_hz`, given the
/// frequencies of the other tracks and channels (T29.2): towards each neighbour the channel may
/// move at most [`NEIGHBOUR_KEEP_FRACTION`] of the distance to it; away from all neighbours the
/// interval is open.
fn afc_bounds(own_hz: f64, others: impl Iterator<Item = f64>) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for n in others {
        let keep = NEIGHBOUR_KEEP_FRACTION * (n - own_hz).abs();
        if n >= own_hz {
            hi = hi.min(own_hz + keep);
        } else {
            lo = lo.max(own_hz - keep);
        }
    }
    (lo, hi)
}

/// Detector track limit for a mode (T26.1).
fn max_tracks_for(mode: &Mode) -> usize {
    match mode {
        Mode::Multi { .. } => MULTI_MAX_TRACKS,
        _ => DetectorConfig::default().max_tracks,
    }
}

/// How channels are chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// One channel at a fixed frequency; detector results are ignored.
    Fixed {
        /// Channel frequency.
        freq_hz: f64,
    },
    /// One channel following the best signal within target ± capture.
    Single {
        /// Preferred frequency.
        target_hz: f64,
        /// Capture range around the target.
        capture_hz: f64,
    },
    /// One channel per detected signal.
    Multi {
        /// Maximum number of simultaneously open channels.
        max_channels: usize,
    },
}

/// Turns the revisions a decoder has made into events (times become stream times).
fn push_revisions(
    decoder: &mut dyn ChannelDecoder,
    channel: u32,
    start_time_s: f64,
    runs: Option<&RunLog>,
    events: &mut Vec<EngineEvent>,
) {
    let mut revs: Vec<Revision> = Vec::new();
    decoder.take_revisions(&mut revs);
    for r in revs {
        events.extend(revision_event(r, channel, start_time_s, runs));
    }
}

/// The event of one revision (times become stream times). `None` when the filter of the characters leaves nothing of it (with a second opinion).
fn revision_event(
    r: Revision,
    channel: u32,
    start_time_s: f64,
    runs: Option<&RunLog>,
) -> Option<EngineEvent> {
    // the revision must not bring back a run of `T` the character filter dropped (T31.1); with a second opinion it counts on where that did (T67.33e)
    let new_text =
        |t: &[u8]| runs.map_or_else(|| filter_tokens(t), |log| log.text(r.t_start, t, r.second));
    let raw_tokens = match runs {
        Some(log) => log.raw(r.t_start, &r.raw_tokens),
        None => filter_tokens(&r.raw_tokens),
    };
    let ctx_tokens = new_text(&r.ctx_tokens);
    // what the revision changed was dropped: it would only take the marks of the letters away
    let is_nothing = raw_tokens.is_empty() || (!r.second && r.raw_tokens != r.ctx_tokens);
    if runs.is_some() && raw_tokens == ctx_tokens && is_nothing {
        return None;
    }
    let alternatives = r.alternatives.iter();
    let alternatives = alternatives.map(|a| text_with(a, new_text)).collect();
    let raw = if raw_tokens.len() == r.raw_tokens.len() {
        r.raw
    } else {
        decode(&raw_tokens)
    };
    let ctx = if ctx_tokens.len() == r.ctx_tokens.len() {
        r.ctx
    } else {
        decode(&ctx_tokens)
    };
    // the times of the tokens that are left (the filter only drops some)
    let mut timed = r.ctx_tokens.iter().zip(&r.ctx_times);
    let ctx_times = ctx_tokens
        .iter()
        .filter_map(|t| timed.find(|x| x.0 == t))
        .map(|x| start_time_s + x.1)
        .collect();
    Some(EngineEvent::Revision {
        channel,
        t_start: start_time_s + r.t_start,
        t_end: start_time_s + r.t_end,
        raw,
        ctx,
        alternatives,
        raw_tokens,
        ctx_tokens,
        ctx_times,
        second: r.second,
        apart: r.apart,
    })
}

pub use cw_decode::context::ROLLING_HORIZON_S;

/// The late-revision counts of a channel with [`ContextConfig::rolling`] on.
#[derive(Clone, Copy, Debug, Default)]
struct LateCount {
    /// Revisions dropped for being late since the channel opened.
    total: u64,
    /// Revisions dropped since the last `Settled` event of the channel.
    since_settled: u32,
}

/// Like [`push_revisions`] for a channel with the rolling option on (T48.3): a revision older than
/// [`ROLLING_HORIZON_S`] at `now_s` (stream time of the audio the channel has processed) is dropped
/// and counted in `late`; then the time up to which the decoder has settled the text, if it moved,
/// becomes an [`EngineEvent::Settled`] that carries the count since the previous one.
fn push_rolling(
    decoder: &mut dyn ChannelDecoder,
    channel: u32,
    start_time_s: f64,
    now_s: f64,
    late: &mut LateCount,
    runs: Option<&RunLog>,
    events: &mut Vec<EngineEvent>,
) {
    let mut revs: Vec<Revision> = Vec::new();
    decoder.take_revisions(&mut revs);
    for r in revs {
        if now_s - (start_time_s + r.t_start) > ROLLING_HORIZON_S {
            late.total += 1;
            late.since_settled = late.since_settled.saturating_add(1);
        } else {
            events.extend(revision_event(r, channel, start_time_s, runs));
        }
    }
    if let Some(t) = decoder.take_settled() {
        events.push(EngineEvent::Settled {
            channel,
            t: start_time_s + t,
            late: std::mem::take(&mut late.since_settled),
        });
    }
}

/// The revisions (and, with the rolling option, the settled time) of a channel as events; with a second opinion also how far its text is
/// judged, when that has moved.
fn push_channel_revisions(c: &mut Chan, events: &mut Vec<EngineEvent>) {
    if c.rolling {
        let now_s = c.start_time_s + cw_core::timing::frame_time(c.frame_index).max(0.0);
        push_rolling(
            c.decoder.as_mut(),
            c.id,
            c.start_time_s,
            now_s,
            &mut c.late,
            c.runs.as_ref(),
            events,
        );
    } else {
        let runs = c.runs.as_ref();
        push_revisions(c.decoder.as_mut(), c.id, c.start_time_s, runs, events);
    }
    if c.second {
        while let Some(to) = c.decoder.take_judged() {
            events.push(judged_event(c.id, c.start_time_s, to));
        }
    }
}

/// The text of `channel`, which began at the stream time `start_s`, is judged: [`Engine::track_calls`] puts the text and the callsigns in. Until then the
/// characters are only the ends of its words, a space at the time of each.
fn judged_event(channel: u32, start_s: f64, to: JudgedTo) -> EngineEvent {
    let end = |t: &f64| DecodedChar::new(SPACE, start_s + t, 1.0);
    EngineEvent::FinalText {
        channel,
        t: start_s + to.upto_s,
        chars: to.over_s.iter().map(end).collect(),
        calls: Vec::new(),
    }
}

/// Whether the profile asks for the zone check (contest with a CQ zone field).
fn zone_check_wanted(p: &ContextProfile) -> bool {
    matches!(p, ContextProfile::Contest { exchange } if exchange.has_cq_zone())
}

/// Checks the transmissions the decoder finished since the last call and reports the zones that
/// do not fit (T10.4).
fn push_zone_warnings(
    decoder: &mut dyn ChannelDecoder,
    zone: &mut Option<ZoneChecker>,
    channel: u32,
    start_time_s: f64,
    events: &mut Vec<EngineEvent>,
) {
    let Some(z) = zone else {
        return;
    };
    let mut txs: Vec<Transmission> = Vec::new();
    decoder.take_transmissions(&mut txs);
    for t in txs {
        let warnings = z.check(&t.text, start_time_s + t.t_start);
        if !warnings.is_empty() {
            events.push(EngineEvent::ZoneWarnings {
                channel,
                t_start: start_time_s + t.t_start,
                t_end: start_time_s + t.t_end,
                text: t.text,
                warnings,
            });
        }
    }
}

/// Loads what the context of `c` needs besides the neural model: the scorer (language model,
/// weights, profile and callsign book), the callsign book for the tracker's candidates, and the
/// country file when the profile asks for the zone check. `model` is left empty.
///
/// [`Engine::new`] uses it; a caller that builds many engines with one context (the wideband
/// tools) loads it once and gives the parts to [`Engine::with_parts`], which shares them.
pub fn load_context_parts(c: &ContextConfig) -> Result<EngineParts, EngineError> {
    let ctx = |what: &str, e: &dyn std::fmt::Display| EngineError::Context(format!("{what}: {e}"));
    let lm_file = effective_lm_path(c);
    let lm_what = if c.lm_mode {
        format!(
            "{} (mode model next to --lm {})",
            lm_file.display(),
            c.lm_path.display()
        )
    } else {
        lm_file.display().to_string()
    };
    let lm = NgramModel::load(&lm_file).map_err(|e| ctx(&lm_what, &e))?;
    let book = match &c.scp_path {
        Some(p) => Some(Arc::new(
            load_book(p, c.active_path.as_deref(), &c.profile)
                .map_err(|e| ctx(&p.display().to_string(), &e))?,
        )),
        None => None,
    };
    let words = if c.words_wanted() {
        let list =
            WordList::load(c.words_path.as_deref(), c.abbrev_path.as_deref()).map_err(|e| {
                let names: Vec<String> = c
                    .words_path
                    .iter()
                    .chain(&c.abbrev_path)
                    .map(|p| p.display().to_string())
                    .collect();
                ctx(&names.join(", "), &e)
            })?;
        Some(Arc::new(list))
    } else {
        None
    };
    let second = match &c.second {
        Some(s) => {
            let p = &s.lm_path;
            let own = NgramModel::load(p).map_err(|e| ctx(&p.display().to_string(), &e))?;
            let talk = Some((&lm, words.as_deref()));
            let reader = second_reader(&own, book.as_deref(), talk, s, &c.profile)?;
            // only one station has a language, and only in a conversation
            if let Some(p) = s.foreign.as_ref().filter(|_| s.talk && s.in_parts) {
                let lm = NgramModel::load(p).map_err(|e| ctx(&p.display().to_string(), &e))?;
                learn_foreign(&reader, &lm)?;
            }
            Some(Arc::new(reader))
        }
        None => None,
    };
    let scorer = scorer_from_parts_with_words(c, lm, book.as_deref(), words)?;
    let cty = match &c.cty_path {
        Some(p) if zone_check_wanted(&c.profile) => Some(Arc::new(
            CtyTable::load(p).map_err(|e| ctx(&p.display().to_string(), &e))?,
        )),
        _ => None,
    };
    Ok(EngineParts {
        model: None,
        scorer: Some(scorer),
        book,
        cty,
        memory: None,
        second,
        heard: None,
    })
}

/// Whether the callsigns of ordinary traffic ([`ContextConfig::active_path`]) are used with `profile`: in ordinary traffic only. In a contest
/// and with a DX station the book is `MASTER.SCP` alone.
pub fn active_calls_apply(profile: &ContextProfile) -> bool {
    matches!(profile, ContextProfile::General)
}

/// Whether the program and the page give that list to a decoder of many stations at the same time (the mode "All", the whole band, IQ
/// files). The one place that decides it, the line in the settings included: `true` since the whole band was measured with it (T67.71,
/// threshold S6); `false` would leave the list to the decoder of one station.
pub const ACTIVE_CALLS_FOR_MANY: bool = true;

/// Whether the program and the page give the list of ordinary traffic to a decoder of one station or, with `many`, of many of them.
pub fn active_calls_wanted(profile: &ContextProfile, many: bool) -> bool {
    active_calls_apply(profile) && (!many || ACTIVE_CALLS_FOR_MANY)
}

/// The callsign book of a context at `scp`, joined with the list at `active` where `profile` uses it. A list that cannot be read is left
/// out: the book works without it.
pub fn load_book(
    scp: &Path,
    active: Option<&Path>,
    profile: &ContextProfile,
) -> Result<CallBook, cw_lang::LangError> {
    let book = CallBook::load(scp)?;
    let list = active.filter(|_| active_calls_apply(profile));
    Ok(match list.map(ActiveCalls::load) {
        Some(Ok(list)) => book.joined(&list),
        _ => book,
    })
}

/// Builds the shared scorer from an n-gram model and an optional callsign book that are already
/// in memory (the web build, T13.5); `c` supplies the weights and the profile (its paths are not
/// used). [`Engine::new`] uses it too, so both give the same scorer.
pub fn scorer_from_parts(
    c: &ContextConfig,
    lm: NgramModel,
    book: Option<&CallBook>,
) -> Result<Arc<dyn Scorer>, EngineError> {
    scorer_from_parts_with_words(c, lm, book, None)
}

/// The same as [`scorer_from_parts`], with the word list of the word scorer (T48.7) already in
/// memory. The word scorer is added only when `words` is given and [`ContextConfig::words_wanted`]
/// says the context asks for it (general profile, a bonus that is not zero); otherwise the scorer
/// is exactly the one of before.
pub fn scorer_from_parts_with_words(
    c: &ContextConfig,
    lm: NgramModel,
    book: Option<&CallBook>,
    words: Option<Arc<WordList>>,
) -> Result<Arc<dyn Scorer>, EngineError> {
    c.validate()?;
    let mut parts: Vec<Box<dyn Scorer>> = vec![Box::new(NgramScorer {
        lm,
        weight: c.lm_weight,
    })];
    // the callsigns that are not expected are unknown to the scorers ([`CallBook::expected`])
    let book = book.map(CallBook::expected);
    let book = book.as_deref();
    if let Some(book) = book {
        let mut book = book.clone();
        // the expedition's callsign is rewarded by the DX profile alone: both bonuses together
        // could outweigh the acoustic evidence the guard allows to override
        if let ContextProfile::Dx { dx_call: Some(c) } = &c.profile {
            book = book.without(c);
        }
        parts.push(Box::new(CallScorer {
            book,
            bonus: c.call_bonus,
        }));
    }
    c.profile
        .validate()
        .map_err(|e| EngineError::Context(format!("context profile: {e}")))?;
    parts.extend(c.profile.extra_scorers());
    // after the profile's scorers; the general profile only, and only with a bonus that is not zero
    if let Some(list) = words.filter(|_| c.words_wanted()) {
        parts.push(Box::new(WordScorer::new(
            list,
            book.map(|b| Arc::new(b.clone())),
            c.word_bonus,
            c.word_letter_bonus,
        )));
    }
    // last, after the profile's scorers; added only when asked for, so at 0 the combined scorer
    // is the one of before
    if c.length_bonus != 0.0 {
        parts.push(Box::new(LengthScorer {
            per_token: c.length_bonus,
        }));
    }
    Ok(Arc::new(CombinedScorer(parts)))
}

/// The loaded data an engine needs besides its configuration, for [`Engine::with_parts`].
#[derive(Clone, Default)]
pub struct EngineParts {
    /// The neural model; required with [`DecoderKind::Neural`], ignored with the classic decoder.
    pub model: Option<Arc<Model>>,
    /// The scorer for revisions ([`scorer_from_parts`]); used only with a model or the RTTY receiver (T69.2).
    pub scorer: Option<Arc<dyn Scorer>>,
    /// The callsign book, for the status of the callsign candidates; used only with a scorer or the RTTY receiver (T52.4).
    pub book: Option<Arc<CallBook>>,
    /// The country file for the zone check; used only with a scorer and a profile that asks for it.
    pub cty: Option<Arc<CtyTable>>,
    /// The memory the first channel of the engine starts with (T38.4, stage 4), with end times in
    /// the engine's stream time (see [`Engine::take_context_memory`]); used only with the memory
    /// of the context on. `None` (the default) starts with an empty memory.
    pub memory: Option<ChannelMemory>,
    /// The reader of the second opinion ([`second_reader`]); used only with a scorer and [`ContextConfig::second`]. Without it nothing is
    /// read again, whatever the configuration says.
    pub second: Option<Arc<SecondReader>>,
    /// For the second opinion: the callsigns that the channels of several engines hear, for all of them. The one who gives it calls
    /// [`HeardCalls::share`] while none of these engines is at work. `None` (the default): the channels of this engine among
    /// themselves.
    pub heard: Option<HeardCalls>,
}

/// The reader of the second opinion (SPEC §35) from its character model and an optional callsign book, with the limits of `opinion`
/// (its path is not used). `talk` = the language model of conversations and the ordinary words, those of the context: used only for a
/// conversation ([`SecondOpinion::talk`]). The other settings are those of [`SecondConfig::default`] or, for a conversation, of
/// [`SecondConfig::talk`]. With a `profile` of a contest whose exchange is a number no callsign is looked for right after a report
/// ([`SecondConfig::number_after_report`]).
pub fn second_reader(
    lm: &NgramModel,
    book: Option<&CallBook>,
    talk: Option<(&NgramModel, Option<&WordList>)>,
    opinion: &SecondOpinion,
    profile: &ContextProfile,
) -> Result<SecondReader, EngineError> {
    let wrong = |e| EngineError::Context(format!("the second opinion: {e}"));
    let talk = talk.filter(|_| opinion.talk);
    let mut cfg = match talk {
        Some(_) => SecondConfig::talk(),
        None => SecondConfig::default(),
    };
    cfg.number_after_report = has_number(profile);
    cfg.later_sound = cfg.by_hand && opinion.in_parts && opinion.later_sound;
    let power = cfg.word_power;
    let table = CharTable::witten_bell(lm, SECOND_MIX).map_err(wrong)?;
    // as for the scorers: the tree has no callsign that is not expected
    let book = book.map(CallBook::expected);
    let calls = book.map_or_else(CallTree::default, |b| match b.weights() {
        Some(w) => CallTree::with_weights(b.iter().zip(w.iter().copied())).with_active(b.active()),
        None => CallTree::new(b.iter()),
    });
    let mut reader =
        SecondReader::new(cfg, Arc::new(table), Arc::new(calls)).map_err(EngineError::Model)?;
    if let Some((lm, words)) = talk {
        let table = CharTable::new(lm, SECOND_TALK_MIX).map_err(wrong)?;
        let words = words.map_or_else(WordTree::default, |w| {
            WordTree::new(w.iter(), &table, power)
        });
        reader = reader.with_talk(Arc::new(table), Arc::new(words));
    }
    if opinion.at_once > 0 {
        reader = reader.in_turns(opinion.at_once, Duration::from_secs_f64(SECOND_WAIT_S));
    }
    Ok(reader)
}

/// Whether what follows a report is a number in the traffic of `profile`.
fn has_number(profile: &ContextProfile) -> bool {
    matches!(profile, ContextProfile::Contest { exchange } if is_numeric_format(exchange))
}

/// Share of "every letter is possible" in the character model of the second opinion.
const SECOND_MIX: f64 = 0.2;
/// The same in the character model of conversations.
pub(crate) const SECOND_TALK_MIX: f64 = 0.05;

/// Which decoder runs on each channel.
#[derive(Clone, Debug, PartialEq)]
pub enum DecoderKind {
    /// Classic threshold decoder.
    Classic,
    /// Neural model (loaded once by `Engine::new`); the speed that the rules of decoding use comes from a classic decoder, the one the screens show from the model (SPEC §3.1a).
    Neural {
        /// Directory with `model.onnx` and `model.json`.
        model_dir: PathBuf,
    },
}

/// Neural decoder plus a classic decoder used only to estimate speed.
struct NeuralWithSpeed {
    neural: NeuralDecoder,
    classic: ClassicDecoder,
    discard: Vec<DecodedChar>,
    /// The context cuts transmissions into segments (T48.3) or parts (T67.29): it is told the speed of the channel.
    rolling: bool,
}

impl ChannelDecoder for NeuralWithSpeed {
    fn push_frame(&mut self, index: u64, frame: &FeatFrame, out: &mut Vec<DecodedChar>) {
        self.discard.clear();
        self.classic.push_frame(index, frame, &mut self.discard);
        if self.rolling {
            self.neural.set_speed_wpm(self.classic.wpm().map(f64::from));
        }
        self.neural.push_frame(index, frame, out);
    }

    fn flush(&mut self, out: &mut Vec<DecodedChar>) {
        self.neural.flush(out);
    }

    fn wpm(&self) -> Option<f32> {
        self.classic.wpm()
    }

    fn shown_wpm(&self) -> Option<f32> {
        self.neural.shown_wpm()
    }

    fn key_silence_s(&self) -> Option<f64> {
        self.neural.key_silence_s()
    }

    fn take_revisions(&mut self, out: &mut Vec<Revision>) {
        self.neural.take_revisions(out);
    }

    fn hurry(&mut self) {
        self.neural.hurry();
    }

    fn settle_context(&mut self) {
        self.neural.settle_context();
    }

    fn take_settled(&mut self) -> Option<f64> {
        self.neural.take_settled()
    }

    fn take_judged(&mut self) -> Option<JudgedTo> {
        self.neural.take_judged()
    }

    fn set_prosign_rule(&mut self, rule: Option<ProsignRule>) {
        self.neural.set_prosign_rule(rule);
    }

    fn take_transmissions(&mut self, out: &mut Vec<Transmission>) {
        self.neural.take_transmissions(out);
    }

    fn debug_buffer_bytes(&self) -> usize {
        self.neural.debug_buffer_bytes()
    }

    fn take_memory(&mut self) -> Option<ChannelMemory> {
        self.neural.take_memory()
    }

    fn set_memory(&mut self, memory: ChannelMemory) {
        self.neural.set_memory(memory);
    }

    fn set_key_runs(&mut self, on: bool) {
        self.neural.set_key_runs(on);
    }

    fn take_key_runs(&mut self, out: &mut Vec<KeyRun>) {
        self.neural.take_key_runs(out);
    }

    fn search_here(&mut self) {
        self.neural.search_here();
    }

    fn set_keep_rows(&mut self, keep: bool) {
        self.neural.set_keep_rows(keep);
    }

    fn take_rows(&mut self, out: &mut Vec<TransmissionRows>) {
        self.neural.take_rows(out);
    }

    fn push_sound(&mut self, audio: &[f32], tone_hz: f64) {
        self.neural.push_sound(audio, tone_hz);
    }

    fn sound_cut(&mut self) {
        self.neural.sound_cut();
    }

    fn foreign_readings(&self) -> u64 {
        self.neural.foreign_readings()
    }

    fn take_error(&mut self) -> Option<String> {
        self.neural.take_error()
    }
}

/// The expedition call of a DX profile in upper case: the memory never takes it (T38.4, stage 4), so
/// that its bonus does not add to the callsign scorer's (which leaves it out too); `None` otherwise.
pub fn dx_expedition_call(profile: &ContextProfile) -> Option<String> {
    match profile {
        ContextProfile::Dx {
            dx_call: Some(call),
        } => Some(call.trim().to_ascii_uppercase()),
        _ => None,
    }
}

/// Decoding with context (T8.5): finished transmissions are revised with a language model and a
/// callsign book. The raw text is always reported as well.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextConfig {
    /// n-gram model (the data command `lm-train`).
    pub lm_path: PathBuf,
    /// Callsign book (`MASTER.SCP`), optional.
    pub scp_path: Option<PathBuf>,
    /// The callsigns of ordinary traffic with their weights (`active-calls.txt`, T67.68; SPEC §35), optional. Used only with `scp_path`
    /// and [`ContextProfile::General`] ([`active_calls_apply`]); a file that is no such list is left out. RTTY does not use it.
    pub active_path: Option<PathBuf>,
    /// Weight of the n-gram score.
    pub lm_weight: f32,
    /// Bonus for a word that is a known callsign.
    pub call_bonus: f32,
    /// How the operator wants the decoder to read: general, contest or DX (M10).
    pub profile: ContextProfile,
    /// Country file (`cty.dat`) for the zone check of the contest profile with a CQ zone
    /// (T10.4); `None` = no check.
    pub cty_path: Option<PathBuf>,
    /// Log-score per token added to the revision search (T38.4); `0.0` (the default) adds no
    /// length scorer at all. Range 0 to 3.
    pub length_bonus: f32,
    /// Beam width of the revision search: prefixes kept per frame. Range 1 to 256; default 16.
    pub beam: usize,
    /// Hypotheses kept by the revision search. Range 1 to `beam`; default 3.
    pub n_best: usize,
    /// Use the language model of the profile's traffic (T38.4, stage 3): the file next to
    /// `lm_path` named by [`LmMode::file_name`] instead of `lm_path` itself. `false` (the default)
    /// reads `lm_path` as before.
    pub lm_mode: bool,
    /// Memory of the channel (T38.4, stage 4): the callsign-shaped words of the finished
    /// transmissions of a channel give a bonus to the later revisions on that channel (see
    /// `cw_decode::context::MEMORY_BONUS`). `false` (the default) adds nothing and keeps no memory.
    pub memory: bool,
    /// Revise while the transmission goes on (T48.3, M48): the decoder cuts a long transmission
    /// into segments of about 8 s that are searched one by one, so the revisions come at most about
    /// 12 s behind the stream, and the engine reports [`EngineEvent::Settled`]. Only with
    /// [`ContextProfile::General`]; with another profile it is ignored and the engine works exactly
    /// as with `false` (the default).
    pub rolling: bool,
    /// Word list of English (`databases/scowl-60.txt`) for the word scorer (T48.7, M48), optional.
    /// The scorer is built only with the general profile, a list (this or `abbrev_path`) and a
    /// bonus that is not zero (see [`ContextConfig::words_wanted`]); `None` (the default) adds
    /// nothing.
    pub words_path: Option<PathBuf>,
    /// List of CW abbreviations (`databases/cw-abbrev.txt`) for the word scorer, optional; the
    /// one-letter words (`A`, `I`, `U`) come only from this list.
    pub abbrev_path: Option<PathBuf>,
    /// Fixed reward for a finished word of the lists. Range 0 to 10; `0.0` (the default) with
    /// `word_letter_bonus` 0 adds no word scorer at all.
    pub word_bonus: f32,
    /// Reward per character of a finished word of the lists. Range 0 to 3; default `0.0`.
    pub word_letter_bonus: f32,
    /// The second opinion (T67.7, SPEC §35): another decoder reads every transmission of which the network is not sure once more
    /// from its sound, with the callsigns of `scp_path`, and its text is the one of the revision; in a conversation
    /// ([`SecondOpinion::talk`]) also what a hand keyed and the network is sure of. `None` (the default) = none.
    pub second: Option<SecondOpinion>,
}

/// The second opinion of a context (see [`ContextConfig::second`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SecondOpinion {
    /// Its character model, [`SECOND_LM_FILE`] whatever the language model of the context is.
    pub lm_path: PathBuf,
    /// For sound that is decoded as it comes: at most this many readings run at the same time, and a transmission whose turn has
    /// not come within [`SECOND_WAIT_S`] is not read again. 0 = no limit, every transmission is read (files, measurements, and
    /// the band mode, whose readings run in place on the threads of its pool: those are the limit, T44.36).
    pub at_once: usize,
    /// The reader knows conversations as well: the language model and the word lists of the context, with the settings for them. It also reads
    /// what was keyed by hand and the network is sure of. [`rolling_context`] turns it on.
    pub talk: bool,
    /// Read a transmission in parts of 2 to 5 s while it goes on, so that the corrections come soon (T67.29; SPEC §35, "Części"), of one station and of
    /// each channel of [`Mode::Multi`] (T67.32). `false` reads whole transmissions, or the segments of [`ContextConfig::rolling`]
    /// (the tracks of a band and of an IQ file).
    pub in_parts: bool,
    /// With [`SecondOpinion::talk`] and [`SecondOpinion::in_parts`]: a segment of a conversation is read together with two seconds of the sound after it
    /// (T74.1b; SPEC §35, "Dźwięk za granicą"). `false` reads it as soon as it is over.
    pub later_sound: bool,
    /// Another station that sends at the same time close to ours is taken out of the sound before the second reading (T67.56), and where that cannot be
    /// done the text of the network stays (T67.40; SPEC §35, "Obca stacja obok" and "Odjęcie obcej stacji"). For an engine that listens to one station: with [`Mode::Multi`] it is ignored. `false` for the tracks of a band and of an IQ file.
    pub one_station: bool,
    /// The language model of the conversations that are not in English ([`crate::FOREIGN_LM_FILE`]; SPEC §35, "Język rozmowy"): used with `talk` and
    /// `in_parts` once the words of a station have told that it speaks another language. `None` = every conversation is read as an English one.
    pub foreign: Option<PathBuf>,
}

/// File name of the character model of the second opinion (`models/`).
pub const SECOND_LM_FILE: &str = "lm-v1.json";
/// How long a second reading waits for its turn, seconds (see [`SecondOpinion::at_once`]); with [`Mode::Multi`] it is
/// [`MANY_WAIT`](cw_decode::second::MANY_WAIT).
pub const SECOND_WAIT_S: f64 = 0.5;

/// Language model of a context profile when [`ContextConfig::lm_mode`] is on (T38.4, stage 3):
/// the model of contest traffic, of DX traffic, or of plain conversation (the general profile).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LmMode {
    /// Contest traffic (`contest-zone-v1` text).
    Contest,
    /// Plain conversation (`ragchew-v1` text); the general profile uses it.
    Ragchew,
    /// Expedition traffic (`dx-v1` text).
    Dx,
}

impl LmMode {
    /// The mode model of `profile`: contest for the contest profile, DX for the DX profile,
    /// conversation for the general one.
    pub fn of_profile(profile: &ContextProfile) -> Self {
        match profile {
            ContextProfile::Contest { .. } => LmMode::Contest,
            ContextProfile::Dx { .. } => LmMode::Dx,
            ContextProfile::General => LmMode::Ragchew,
        }
    }

    /// File name of the model, next to the `--lm` file (`models/lm-contest-v1.json` and so on).
    pub fn file_name(self) -> &'static str {
        match self {
            LmMode::Contest => "lm-contest-v1.json",
            LmMode::Ragchew => "lm-ragchew-v1.json",
            LmMode::Dx => "lm-dx-v1.json",
        }
    }
}

/// The language model file a context reads: `c.lm_path`, or with `c.lm_mode` the mode model of
/// the profile in the same directory as `c.lm_path`.
pub fn effective_lm_path(c: &ContextConfig) -> PathBuf {
    if c.lm_mode {
        c.lm_path
            .with_file_name(LmMode::of_profile(&c.profile).file_name())
    } else {
        c.lm_path.clone()
    }
}

/// Largest value of [`ContextConfig::length_bonus`].
pub const MAX_LENGTH_BONUS: f32 = 3.0;
/// Largest value of [`ContextConfig::beam`].
pub const MAX_BEAM: usize = 256;

/// Largest value of [`ContextConfig::word_bonus`].
pub const MAX_WORD_BONUS: f32 = 10.0;
/// Largest value of [`ContextConfig::word_letter_bonus`].
pub const MAX_WORD_LETTER_BONUS: f32 = 3.0;

impl ContextConfig {
    /// Checks the ranges of the search settings (see [`check_search`]) and of the word bonuses
    /// (see [`check_words`]).
    pub fn validate(&self) -> Result<(), EngineError> {
        check_search(self.length_bonus, self.beam, self.n_best)?;
        check_words(
            self.word_bonus,
            self.word_letter_bonus,
            self.words_path.is_some() || self.abbrev_path.is_some(),
        )
    }

    /// Whether the context builds a word scorer: the general profile (never contest or DX), a list
    /// and a word bonus or a letter bonus that is not zero.
    pub fn words_wanted(&self) -> bool {
        matches!(self.profile, ContextProfile::General)
            && (self.words_path.is_some() || self.abbrev_path.is_some())
            && (self.word_bonus != 0.0 || self.word_letter_bonus != 0.0)
    }
}

/// File name of the language model of the "revise as it goes" configuration (T48.13; `models/`). The page, the packages and the
/// model zip name the same file.
pub const ROLLING_LM_FILE: &str = "lm-ragchew-open-v2.json";
/// File name of the English word list of that configuration (`databases/` in the repository, `data/` in the package).
pub const ROLLING_WORDS_FILE: &str = "scowl-60.txt";
/// File name of the list of CW abbreviations of that configuration (same places).
pub const ROLLING_ABBREV_FILE: &str = "cw-abbrev.txt";
/// Weight of the n-gram score in that configuration (T48.11, chosen for this model; the tooltip of the weight names it).
pub const ROLLING_LM_WEIGHT: f32 = 0.2;
/// Reward for a finished word of the lists in that configuration (T48.11).
pub const ROLLING_WORD_BONUS: f32 = 0.25;
/// Reward per character of a finished word in that configuration (T48.8): none.
pub const ROLLING_WORD_LETTER_BONUS: f32 = 0.0;
/// Log-score per token in that configuration (T48.11): evens out that every token costs something in this model.
pub const ROLLING_LENGTH_BONUS: f32 = 0.3;
/// Beam width of the revision search in that configuration (T48.8).
pub const ROLLING_BEAM: usize = 32;
/// Hypotheses kept by the revision search in that configuration (T48.8).
pub const ROLLING_N_BEST: usize = 3;
/// Bonus for a known callsign in that configuration (T48.8).
pub const ROLLING_CALL_BONUS: f32 = 4.0;

/// The "revise as it goes" configuration (on by default since T48.10; the language model and its weights are those of T48.11 since
/// T48.13), made from `base` (its profile, callsign book, country file and memory stay): segments (`rolling`), the language model at
/// `lm_path`, the weights of [`ROLLING_LM_WEIGHT`] and the other `ROLLING_*` constants, and the word lists. The word bonus needs the
/// word list, so with `words` `None` the lists and the bonus are left out whole (the abbreviations alone were not tuned). The general
/// profile only is meant to use it; this function does not check the profile. The mode models (`lm_mode`) are not used.
pub fn rolling_context(
    base: ContextConfig,
    lm_path: PathBuf,
    words: Option<PathBuf>,
    abbrev: Option<PathBuf>,
) -> ContextConfig {
    let with_words = words.is_some();
    ContextConfig {
        lm_path,
        lm_weight: ROLLING_LM_WEIGHT,
        call_bonus: ROLLING_CALL_BONUS,
        length_bonus: ROLLING_LENGTH_BONUS,
        beam: ROLLING_BEAM,
        n_best: ROLLING_N_BEST,
        lm_mode: false,
        rolling: true,
        words_path: words,
        abbrev_path: if with_words { abbrev } else { None },
        word_bonus: if with_words { ROLLING_WORD_BONUS } else { 0.0 },
        word_letter_bonus: ROLLING_WORD_LETTER_BONUS,
        second: base.second.map(|s| SecondOpinion { talk: true, ..s }),
        ..base
    }
}

/// Checks the word bonuses: `word_bonus` 0 to 10 and `word_letter_bonus` 0 to 3 (NaN is an error),
/// and a bonus that is not zero needs a list (`has_list`). Every caller (engine, CLI) uses this
/// one check.
pub fn check_words(
    word_bonus: f32,
    word_letter_bonus: f32,
    has_list: bool,
) -> Result<(), EngineError> {
    if !(0.0..=MAX_WORD_BONUS).contains(&word_bonus) {
        return Err(EngineError::Context(format!(
            "word bonus {word_bonus} is outside 0 to {MAX_WORD_BONUS}"
        )));
    }
    if !(0.0..=MAX_WORD_LETTER_BONUS).contains(&word_letter_bonus) {
        return Err(EngineError::Context(format!(
            "word letter bonus {word_letter_bonus} is outside 0 to {MAX_WORD_LETTER_BONUS}"
        )));
    }
    if (word_bonus != 0.0 || word_letter_bonus != 0.0) && !has_list {
        return Err(EngineError::Context(
            "a word bonus needs a word list".to_string(),
        ));
    }
    Ok(())
}

/// Checks the search settings of the revision (`length_bonus` 0 to 3, `beam` 1 to 256, `n_best`
/// 1 to `beam`): every caller (engine, CLI, web) uses this one check. A value outside the ranges,
/// NaN included, is an error, never a panic.
pub fn check_search(length_bonus: f32, beam: usize, n_best: usize) -> Result<(), EngineError> {
    if !(0.0..=MAX_LENGTH_BONUS).contains(&length_bonus) {
        return Err(EngineError::Context(format!(
            "length bonus {length_bonus} is outside 0 to {MAX_LENGTH_BONUS}"
        )));
    }
    if !(1..=MAX_BEAM).contains(&beam) {
        return Err(EngineError::Context(format!(
            "beam {beam} is outside 1 to {MAX_BEAM}"
        )));
    }
    if !(1..=beam).contains(&n_best) {
        return Err(EngineError::Context(format!(
            "n-best {n_best} is outside 1 to the beam ({beam})"
        )));
    }
    Ok(())
}

/// Engine configuration.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Input sample rate (one of SPEC §6).
    pub sample_rate: u32,
    /// Channel selection mode.
    pub mode: Mode,
    /// Decoder type.
    pub decoder: DecoderKind,
    /// Enable automatic frequency control on channels.
    pub afc: bool,
    /// Emit `Spectrum` events.
    pub emit_spectrum: bool,
    /// Debug: emit `Features` events with the feature frames of every channel.
    pub capture_features: bool,
    /// Revise finished transmissions with context (neural decoder only); `None` = no revisions.
    ///
    /// With `rtty` set it is the context of the RTTY receiver ([`crate::rtty_context`], T69.2): the callsign book of the marks of
    /// the callsign candidates (T52.4), and revisions when `lm_path` is not empty.
    pub context: Option<ContextConfig>,
    /// Fixed-frequency RTTY receiver in place of the CW channels (M36, D5); `None` = CW.
    /// With `Some`, the engine runs one RTTY channel at `center_hz` (the mode is forced to
    /// `Fixed { freq_hz: center_hz }`, later mode changes are ignored) and loads no model or country table. Of `context`
    /// it reads the callsign book at `scp_path`, which gives the callsign candidates their marks (T52.4), and, when `lm_path` is
    /// not empty, the scorer of the revisions (T69.2).
    pub rtty: Option<cw_rtty::RttyConfig>,
}

/// The level of a peak amplitude (1.0 = full scale) in dBFS, at least [`SILENCE_DBFS`].
pub fn peak_dbfs(peak: f32) -> f32 {
    if peak.is_finite() && peak > 0.0 {
        (20.0 * peak.log10()).max(SILENCE_DBFS)
    } else {
        SILENCE_DBFS
    }
}

/// The level reported for silence, dBFS.
pub const SILENCE_DBFS: f32 = -120.0;

/// Events produced by the engine.
#[derive(Clone, Debug)]
pub enum EngineEvent {
    /// One spectrum row (513 bins), only if `emit_spectrum`.
    Spectrum {
        /// Row centre time.
        time_s: f64,
        /// Linear power per bin.
        power: Vec<f32>,
        /// The sound (8 kHz) that came since the previous row: 1024 samples with the first row of an engine, 256 with every later one. The zoomed
        /// waterfall makes its finer picture from it (FUNC8, SPEC §36).
        sound: Vec<f32>,
    },
    /// A channel was opened.
    ChannelOpened {
        /// Channel id.
        channel: u32,
        /// Tuning frequency.
        freq_hz: f64,
        /// Stream time of opening.
        time_s: f64,
    },
    /// A channel was closed.
    ChannelClosed {
        /// Channel id.
        channel: u32,
        /// Stream time of closing.
        time_s: f64,
    },
    /// The feature frames a channel produced from one input chunk (only with
    /// `capture_features`; used to compare training and run-time features). There is no
    /// time field: a frame's time is the channel's `ChannelOpened.time_s` plus its index
    /// (counted over all `Features` events of the channel) mapped by `cw_core::timing::frame_time`
    /// (4 ms frame step, SPEC §9).
    Features {
        /// Channel id.
        channel: u32,
        /// The frames, in order.
        frames: Vec<FeatFrame>,
    },
    /// Periodic status, sent by the worker thread every 0.5 s of stream time.
    Status {
        /// Stream time of the snapshot.
        stream_time_s: f64,
        /// Open channels.
        channels: Vec<ChannelInfo>,
        /// Seconds recorded so far, while a recording runs.
        recording_s: Option<f64>,
        /// Peak of the absolute value of the input samples (after resampling to 8 kHz, before
        /// the channels) since the previous `Status`, in dBFS; -120 for silence (T15.11).
        input_peak_dbfs: f32,
    },
    /// A recording started; `stream_time_s` is the stream time of its first sample.
    RecordingStarted {
        /// Stream time of the recording start.
        stream_time_s: f64,
    },
    /// The recording ended (stopped, failed, or the source ended) and the file is complete.
    RecordingStopped,
    /// A non-fatal problem reported by the worker thread (e.g. a model that cannot be loaded).
    Error(String),
    /// A decoder stopped because its model failed on a frame (the text says why): the channel writes nothing from then on. Once for
    /// an engine, as every channel has the same model (FUNC7.8). Its own variant and not an `Error`: the window says that no more
    /// text will come and what to do about it, for as long as the session lasts.
    DecoderStopped(String),
    /// A transmission revised with context (only when `EngineConfig.context` is set, and only when
    /// the revision differs from the raw text), or read again by the second opinion
    /// ([`ContextConfig::second`]; then also when the texts agree). `t_start` and `t_end` are stream times.
    Revision {
        /// Channel id.
        channel: u32,
        /// Stream time of the first frame of the transmission.
        t_start: f64,
        /// Stream time of its last frame.
        t_end: f64,
        /// The greedy text.
        raw: String,
        /// The best hypothesis with context.
        ctx: String,
        /// The other hypotheses.
        alternatives: Vec<String>,
        /// Tokens of `raw`.
        raw_tokens: Vec<u8>,
        /// Tokens of `ctx`.
        ctx_tokens: Vec<u8>,
        /// Stream time of each of `ctx_tokens`, like the one of a [`EngineEvent::Char`]; known only for the second opinion, empty
        /// otherwise.
        ctx_times: Vec<f64>,
        /// Whether `ctx` is the text of the second opinion (T67.7). It may then be empty (nobody sent what the network wrote)
        /// and the same as `raw` (both decoders read the same); its characters are certain, the others of a revision are not.
        second: bool,
        /// Whether `ctx` begins with a space only because of a long silence before the transmission (SPEC §35, T67.23). What reads callsigns
        /// from the final text does without it.
        apart: bool,
    },
    /// The text of a channel before `t` has been searched by the context and its revisions, if any,
    /// have been reported (T48.3; only with [`ContextConfig::rolling`] and the general profile,
    /// never otherwise). Sent after the revisions it covers, in the same call. The time never goes
    /// back. A revision whose first frame is older than [`ROLLING_HORIZON_S`] when it is ready is
    /// not reported; `late` counts such revisions of this channel since its previous `Settled`
    /// (the text of their segment stays as the decoder wrote it).
    Settled {
        /// Channel id.
        channel: u32,
        /// Stream time: the end of the last segment searched, all segments before it included.
        t: f64,
        /// Revisions of this channel dropped as late since the previous `Settled`.
        late: u32,
    },
    /// The final text of a channel up to `t`: its raw characters with the revisions put in, as far as the context and the second opinion have judged them
    /// (T67.16, SPEC §35 "Reszta programu"; only with [`ContextConfig::second`], never otherwise). For everything that waits for the second opinion
    /// instead of taking [`EngineEvent::Char`]: the list of callsigns, the notes, the spots, the cards. The first one of a channel comes right after its
    /// [`EngineEvent::ChannelOpened`], empty: it says that the channel has a second opinion. The others come when `t` has moved, after the
    /// revisions they hold and in the same call, also with no characters (nobody was sending); the last one right before
    /// [`EngineEvent::ChannelClosed`]. The time never goes back.
    FinalText {
        /// Channel id.
        channel: u32,
        /// Stream time: every transmission before it is judged.
        t: f64,
        /// The text since the last one. A character of a revision has the time of the raw character in whose place it stands; those of the second opinion
        /// and those a revision changed are certain. A transmission that is over ends with a space.
        chars: Vec<DecodedChar>,
        /// Candidates of the callsigns in the final text, like [`EngineEvent::CallCandidate`], with numbers of their own.
        calls: Vec<CallCandidate>,
    },
    /// The program itself ended the reading of a channel in the middle of a word: another mode or tone, other settings, Stop, the end of an IQ file or of
    /// its selection ([`Engine::end_here`]). It comes after the last characters and before the last [`EngineEvent::FinalText`] and
    /// [`EngineEvent::ChannelClosed`] of the channel. The text keeps the letters; the word is no callsign, no report and no name for
    /// whoever collects words ([`DecodedChar::word_cut`]). Without it `DL1ABC` that was cut stood on the list of callsigns as `DL1A`.
    WordCut {
        /// Channel id.
        channel: u32,
        /// Stream time of the last character.
        time_s: f64,
        /// The **beginning** of the word is missing (T67.69): the first word of a channel that was opened while its station was sending (another mode,
        /// Start, other settings, a jump in a file), of `HL1ABC` only `L1ABC`. It comes before the first letter of that word and after each of them, as the
        /// end of a word may be known from the silence of the key before its space comes.
        start: bool,
    },
    /// Zones of a finished transmission that do not fit the sender's country (T10.4; only in the
    /// contest profile with a CQ zone and a country file). The text is not changed.
    ZoneWarnings {
        /// Channel id.
        channel: u32,
        /// Stream time of the first frame of the transmission.
        t_start: f64,
        /// Stream time of its last frame.
        t_end: f64,
        /// The transmission's final text (`warnings[i].word` indexes its words).
        text: String,
        /// The warnings.
        warnings: Vec<ZoneWarning>,
    },
    /// A callsign candidate after the end of a word that has the shape of a callsign (T14.11):
    /// the repeats of one callsign are combined by voting (`cw_lang::CallTracker`), so a later
    /// event with the same `id` replaces the earlier one. Times are stream times. Sent for every
    /// such word, also when heard once (`seen == 1`). Does not change the other events.
    CallCandidate(CallCandidate),
    /// The key of a channel went down after a rest of at least 0.3 s (T67.46d; only after [`Engine::set_key_runs`], like [`EngineEvent::KeyRun`]). It is read
    /// from the level on the tone, not from the model, which looks 0.2 s ahead: the DX card has to say at once that the station sends again, and the run of
    /// that key-down comes 0.3 s after its end. Now and then it is a click of the noise: then no run follows.
    KeyDown {
        /// Channel number.
        channel: u32,
        /// When it went down, stream time.
        t: f64,
    },
    /// One stretch of key-down of a channel's key mask (T49.6; only after [`Engine::set_key_runs`], never otherwise, and only
    /// from a decoder with a key mask: the neural one). Times are stream times. It is sent when the key mask goes up again,
    /// a few milliseconds after the end of the element and before the character it belongs to. It only reads the key mask: the
    /// text, the revisions and the other events are the same with and without it. For the dots-and-dashes bar of the learning view.
    KeyRun {
        /// Channel id.
        channel: u32,
        /// Stream time of the start of the key-down.
        t_start: f64,
        /// Stream time of its end.
        t_end: f64,
    },
    /// A callsign read among the callers of the DX station (FUNC3.3; only after `Command::SetPileup`, never otherwise). It comes from
    /// a second engine ([`crate::pileup::PileupReader`]) and changes none of the other events.
    PileupWord(crate::pileup::PileupWord),
    /// The offsets of the callsigns read before this event no longer hold: the mode or the tone changed, or the source jumped to another
    /// place (FUNC3.3; only with `Command::SetPileup`).
    PileupReset,
    /// The dial of the radio was turned by hand ([`Engine::turn_dial`], T39.36; never otherwise): the tones of the band moved. What this closes and
    /// opens comes after it, so that a screen knows the tone each channel had when it closed.
    DialTurned {
        /// How far the tones moved, Hz.
        delta_hz: f64,
        /// The one tone that is listened to, which stayed where it was; `None` with many signals.
        tone_hz: Option<f64>,
        /// The stream time of the reading that told of it: what was heard around a fast turn names nobody (`cw_lang::turns`).
        time_s: f64,
    },
    /// A decoded character; `ch.time_s` is stream time.
    Char {
        /// Channel id.
        channel: u32,
        /// The character.
        ch: DecodedChar,
    },
}

/// Snapshot of an open channel.
#[derive(Clone, Debug)]
pub struct ChannelInfo {
    /// Channel id.
    pub channel: u32,
    /// Current tuning frequency (follows AFC).
    pub freq_hz: f64,
    /// Speed estimate, if the decoder has one.
    pub wpm: Option<f32>,
    /// Seconds since the last key-down of the decoder's key mask (T38.6, [`ChannelDecoder::key_silence_s`]):
    /// the silence between two characters of a word is about 3 units, so the word feed waits for this
    /// silence rather than for the stamps of the decoder. `None` without a key mask.
    pub key_silence_s: Option<f64>,
    /// Peak-to-floor ratio of the detector track this channel follows, dB, at the track's last
    /// detection (T41.2c, spots for a logger). `None` for a channel without a track (fixed mode, RTTY);
    /// the single mode follows a track, so it has a value (T49.8, `docs/results/t498-progi-sygnalizatora.md`).
    pub snr_db: Option<f32>,
}

struct Chan {
    id: u32,
    channel: Channel,
    decoder: Box<dyn ChannelDecoder>,
    start_time_s: f64,
    track_id: Option<u32>,
    frame_index: u64,
    /// Zone check of this channel's transmissions (T10.4), when enabled.
    zone: Option<ZoneChecker>,
    /// Drops runs of `T` from the decoder's characters (T31.1).
    run_filter: RunFilter,
    /// The runs that it saw, for the revisions (T67.33e); only with a second opinion.
    runs: Option<RunLog>,
    /// Scratch space of the run filter.
    kept: Vec<DecodedChar>,
    /// What the interference guard collects until it decides on this channel (T31.2); `None`
    /// without the guard, outside `Multi` and for channels that existed before it was turned on.
    qrn: Option<QrnTrack>,
    /// End of the last non-space character reported (T37.1); `-inf` before the first.
    last_char_s: f64,
    /// No word is open: the last character was a space, or there was none.
    word_over: bool,
    /// Letters and digits reported so far (not spaces): the speed estimate counts as a measurement from [`WPM_MIN_CHARS`] of them.
    chars_out: u32,
    /// Whether the decoder stamps a character with its start (classic) rather than just after
    /// its end (neural); then the end is taken as the moment the character is reported.
    stamps_start: bool,
    /// Stream time at which the channel was opened (not the start of its replayed audio).
    opened_at_s: f64,
    /// Stream time of the last feature frame inside an element (T37.4); `-inf` before the first.
    last_mark_s: f64,
    /// Consecutive feature frames at or above `END_MARK_LEVEL` so far.
    mark_run: u32,
    /// The key-downs after a rest are told (`KeyDown`).
    tell_key_down: bool,
    /// Rows of the finished transmissions not yet handed out (P2; empty unless
    /// [`Engine::set_keep_rows`] is on).
    rows: Vec<TransmissionRows>,
    /// Whether the decoder of this channel revises while the transmission goes on (T48.3).
    rolling: bool,
    /// Whether it reads its transmissions a second time, so that the channel has a final text (T67.16).
    second: bool,
    /// Revisions of this channel dropped as late (only with `rolling`).
    late: LateCount,
    /// The tone the channel would be at if it only went with the dial of the radio, and when that was last turned, s ([`Chan::turn`]).
    dialled: Option<(f64, f64)>,
    /// Where the channel was in the last seconds, `(s, Hz)`, oldest first: the AFC follows a fast turn of the dial a part of the way before its first
    /// reading tells of it ([`Chan::turn_fast`]).
    was: VecDeque<(f64, f64)>,
    /// Whether its first word is whole (T67.69), or the first one after a hole in the sound.
    first: FirstWord,
    /// The holes in its sound (T44.43).
    holes: ChannelHoles,
}

/// The places of a channel kept in `Chan::was`, and how far apart they are, s.
const WAS_KEPT: usize = 8;
const WAS_EVERY_S: f64 = 0.25;

impl Chan {
    /// The key-downs of the mask are needed: somebody has asked for them, or a word has to be judged by them.
    fn wants_key_runs(&self) -> bool {
        self.tell_key_down || !self.first.is_over() || self.holes.waits()
    }

    /// Notes where the channel is at `now_s`.
    fn note_place(&mut self, now_s: f64) {
        if self.was.back().is_none_or(|w| now_s - w.0 >= WAS_EVERY_S) {
            if self.was.len() == WAS_KEPT {
                self.was.pop_front();
            }
            self.was.push_back((now_s, self.channel.freq_hz()));
        }
    }

    /// The same as [`Chan::turn`] when the dial is turned faster than the AFC follows: the channel goes to where its station will be when the dial
    /// rests, from where it was before the sound of the turn, and the AFC waits for that ([`Engine::afc_waits_s`]).
    fn turn_fast(&mut self, delta_hz: f64, now_s: f64) {
        let hz = self.channel.freq_hz();
        let on_the_way = self.dialled.filter(|(_, at)| now_s - at <= DIAL_REST_S);
        let before = self.was.iter().rev();
        let mut before = before.skip_while(|w| w.0 > now_s - FAST_BEFORE_S);
        let from = match (on_the_way, before.next().or(self.was.front())) {
            (Some((dialled_hz, _)), _) => dialled_hz,
            (None, Some(w)) => w.1,
            (None, None) => hz,
        };
        self.channel.set_afc(false);
        self.channel.shift_freq(from + delta_hz - hz);
        self.dialled = Some((from + delta_hz, now_s));
        // the next turn begins here, however soon it comes: the places from before, and those the AFC has run to since, are of no use to it
        self.was.clear();
        self.was.push_back((now_s - FAST_BEFORE_S, from + delta_hz));
    }

    /// The tones moved, and the channel with them: where it was is there as well.
    fn move_places(&mut self, delta_hz: f64) {
        self.was.iter_mut().for_each(|w| w.1 += delta_hz);
    }

    /// The channel goes with its station, which the dial of the radio moved by `delta_hz`. The readings of the radio are late, and the AFC may have
    /// followed a part of the way by itself: that part is not gone twice.
    fn turn(&mut self, delta_hz: f64, now_s: f64) {
        let hz = self.channel.freq_hz();
        let ahead = self
            .dialled
            .filter(|(_, at_s)| now_s - at_s <= DIAL_REST_S)
            .map_or(0.0, |(dialled_hz, _)| hz - dialled_hz);
        // what the AFC did against the turn is a correction of its own
        let ahead = if ahead * delta_hz > 0.0 { ahead } else { 0.0 };
        let gone = ahead.abs().min(delta_hz.abs()).copysign(delta_hz);
        self.channel.shift_freq(delta_hz - gone);
        self.dialled = Some((hz - ahead + delta_hz, now_s));
        self.move_places(delta_hz);
    }
}

/// How long the dial of the radio has to rest before the tone it left empty is listened to, s: two readings of the radio.
const DIAL_REST_S: f64 = 0.5;

/// The time between two readings of the radio, s.
const DIAL_READ_S: f64 = 0.25;

/// The spectrum rows after a reading of a fast turn of the dial that can hold the sound of the turn ([`FAST_AFTER_S`]).
pub(crate) fn blind_rows() -> u64 {
    (FAST_AFTER_S * 8000.0 / cw_dsp::spectrum::SPEC_HOP as f64).ceil() as u64
}

/// How many letters and digits a channel has reported before its speed estimate is shown as a measurement (PL-2): the estimate of the
/// classic decoder starts at 20 WPM and a channel with a signal outside its window never leaves that value.
pub const WPM_MIN_CHARS: u32 = 3;

/// Reports the characters a decoder produced as events, after the run filter (T31.1).
fn emit_chars(c: &mut Chan, chars: &mut Vec<DecodedChar>, events: &mut Vec<EngineEvent>) {
    c.kept.clear();
    for ch in chars.drain(..) {
        let time_s = ch.time_s;
        c.run_filter.push(ch, &mut c.kept);
        if let Some(log) = &mut c.runs {
            log.note(time_s, &c.run_filter);
        }
    }
    // T37.1: the end of a character. The neural decoder stamps it just after its end; the
    // classic one with its start, so there the end is the moment it is reported (the channel's
    // next feature frame)
    let reported_s = c.start_time_s + cw_core::timing::frame_time(c.frame_index).max(0.0);
    let dot_s = 1.2 / f64::from(c.decoder.wpm().unwrap_or(CUT_WPM).max(5.0));
    let mut kept = std::mem::take(&mut c.kept);
    for ch in kept.drain(..) {
        let time_s = c.start_time_s + ch.time_s;
        if let Some(first) = c.holes.passed(time_s) {
            c.first = first;
        }
        c.word_over = ch.token == SPACE;
        let first = c.first.is_fresh();
        let cut = if c.word_over {
            c.first.space();
            if !c.wants_key_runs() {
                c.decoder.set_key_runs(false);
            }
            None
        } else {
            let pattern = cw_core::morse::pattern(ch.token).unwrap_or("");
            let long_s = morse_dots(pattern) * dot_s;
            let (from_s, to_s) = match c.stamps_start {
                true => (time_s, time_s + long_s),
                false => (time_s - long_s, time_s),
            };
            let cut = c.first.letter(pattern, from_s, to_s, dot_s);
            cut.then_some(EngineEvent::WordCut {
                channel: c.id,
                time_s,
                start: true,
            })
        };
        let mut end = None;
        if !c.word_over {
            let end_s = if c.stamps_start { reported_s } else { time_s };
            c.last_char_s = c.last_char_s.max(end_s);
            c.chars_out = c.chars_out.saturating_add(1);
            let cut = c.holes.cuts(end_s, dot_s);
            end = cut.then_some(EngineEvent::WordCut {
                channel: c.id,
                time_s,
                start: false,
            });
        }
        events.extend(cut.clone().filter(|_| first));
        events.push(EngineEvent::Char {
            channel: c.id,
            ch: DecodedChar { time_s, ..ch },
        });
        events.extend(cut);
        events.extend(end);
    }
    c.kept = kept;
}

/// The sound of `c` comes to a hole (T44.43): an [`EngineEvent::WordCut`] when a word is open there. Its last letters come later, each with one of its own.
fn come_to_hole(c: &mut Chan, events: &mut Vec<EngineEvent>) {
    // (the first word after the hole is judged by them)
    c.decoder.set_key_runs(true);
    let dot_s = 1.2 / f64::from(c.decoder.wpm().unwrap_or(CUT_WPM).max(5.0));
    if !c.word_over && c.holes.cuts(c.last_char_s, dot_s) {
        events.push(EngineEvent::WordCut {
            channel: c.id,
            time_s: c.last_char_s,
            start: false,
        });
    }
}

/// The program ends the reading of `c` at `now_s`, after its last characters: an [`EngineEvent::WordCut`] when a word is open, its key down less than
/// a word gap ago. It stands before a space that the decoder read only from what follows that key (the noise at the end of the stream, T37.4), so that
/// this space ends no word. The events before `from` were handed out already.
fn cut_word(c: &Chan, now_s: f64, from: usize, events: &mut Vec<EngineEvent>) {
    let dot_s = 1.2 / f64::from(c.decoder.wpm().unwrap_or(CUT_WPM).max(5.0));
    let silent_s = now_s - c.last_mark_s;
    let unread = c.last_char_s < c.last_mark_s - CUT_STAMP_DOTS * dot_s && silent_s < CUT_UNREAD_S;
    if silent_s >= CUT_GAP_DOTS * dot_s && !unread {
        return;
    }
    let mut at = events.len();
    if c.word_over {
        for (i, e) in events.iter().enumerate().skip(from).rev() {
            match e {
                EngineEvent::Char { channel, ch } if *channel == c.id => {
                    if ch.token != SPACE {
                        break;
                    }
                    if ch.time_s <= c.last_mark_s {
                        return; // the word was over before that key
                    }
                    at = i;
                }
                _ => {}
            }
        }
        if at == events.len() {
            return;
        }
    }
    let cut = EngineEvent::WordCut {
        channel: c.id,
        time_s: c.last_char_s,
        start: false,
    };
    events.insert(at, cut);
}

/// Reports the key-down stretches a decoder collected as events (T49.6; none unless [`Engine::set_key_runs`] is on). The first word of the channel is judged
/// by them too.
fn emit_key_runs(c: &mut Chan, events: &mut Vec<EngineEvent>) {
    let mut runs: Vec<KeyRun> = Vec::new();
    c.decoder.take_key_runs(&mut runs);
    for r in runs {
        let (t_start, t_end) = (c.start_time_s + r.t_start, c.start_time_s + r.t_end);
        c.first.key(t_start, t_end);
        c.holes.key(t_start, t_end);
        if c.tell_key_down {
            events.push(EngineEvent::KeyRun {
                channel: c.id,
                t_start,
                t_end,
            });
        }
    }
}

/// Runs 8 kHz audio through one channel and its decoder, turning the results into events.
fn feed_channel(
    c: &mut Chan,
    audio: &[f32],
    capture_features: bool,
    qrn: Option<QrnGuardConfig>,
    frames: &mut Vec<FeatFrame>,
    chars: &mut Vec<DecodedChar>,
    events: &mut Vec<EngineEvent>,
) {
    frames.clear();
    c.channel.process(audio, frames);
    c.decoder.push_sound(audio, c.channel.freq_hz());
    if let (Some(cfg), Some(t)) = (qrn, c.qrn.as_mut()) {
        t.push_frames(frames, &cfg);
    }
    if capture_features && !frames.is_empty() {
        events.push(EngineEvent::Features {
            channel: c.id,
            frames: frames.clone(),
        });
    }
    for f in frames.iter() {
        let t = c.start_time_s + cw_core::timing::frame_time(c.frame_index);
        if c.holes.reached(t) {
            come_to_hole(c, events);
        }
        // T37.4: the end of the last element, for the noise tail at the end of the stream
        if 4.0 * f[1] >= END_MARK_LEVEL {
            c.mark_run += 1;
            if c.mark_run >= END_MARK_FRAMES {
                // (the first one may be the swing of the filter as the channel opens)
                let rested = c.last_mark_s.is_finite() && t - c.last_mark_s >= KEY_REST_S;
                if c.tell_key_down && rested {
                    events.push(EngineEvent::KeyDown { channel: c.id, t });
                }
                let run_s = f64::from(c.mark_run - 1) * FRAME_S;
                c.first.level(t - run_s, t);
                c.holes.level(t - run_s, t);
                c.last_mark_s = t;
            }
        } else {
            c.mark_run = 0;
        }
        chars.clear();
        c.decoder.push_frame(c.frame_index, f, chars);
        c.frame_index += 1;
        emit_key_runs(c, events);
        emit_chars(c, chars, events);
        push_channel_revisions(c, events);
        push_zone_warnings(
            c.decoder.as_mut(),
            &mut c.zone,
            c.id,
            c.start_time_s,
            events,
        );
        c.decoder.take_rows(&mut c.rows);
    }
    if c.qrn.is_some() {
        let wpm = c.decoder.wpm();
        if let Some(t) = c.qrn.as_mut() {
            t.sample_wpm(wpm);
        }
    }
}

/// Fixed-frequency radioteletype receiver and its stream-time origin.
struct RttyChannel {
    decoder: cw_rtty::RttyDecoder,
    chars: Vec<cw_rtty::RttyChar>,
    /// The context after the end of a transmission; `None` = no revisions.
    after: Option<RttyAfter>,
    id: u32,
    start_s: f64,
    /// The time of the last character that is no space.
    last_s: f64,
    /// A word is open: the last character was no space.
    in_word: bool,
    /// The word that is open is the first one, or the first one after a hole in the sound, and its beginning is missing.
    first_cut: bool,
    /// Where the sound begins, or where it goes on after the last hole; `None` when a letter has come since.
    begins_s: Option<f64>,
    /// The hole that the sound has reached or comes to (T44.43).
    hole: Option<Hole>,
    /// Whether the word that was open there was told as cut.
    hole_told: bool,
}

impl RttyChannel {
    /// The channel closes at `now_s`: after its last characters, in the middle of a word when the program closes it (`ends_here`).
    fn closed(&self, now_s: f64, ends_here: bool, events: &mut Vec<EngineEvent>) {
        let (channel, time_s) = (self.id, now_s);
        if ends_here && self.in_word && now_s - self.last_s < CUT_RTTY_S {
            events.push(EngineEvent::WordCut {
                channel,
                time_s: self.last_s,
                start: false,
            });
        }
        events.push(EngineEvent::ChannelClosed { channel, time_s });
    }

    /// The word of the newest letter is open where the sound ends: the end of it is missing.
    fn cut_by_hole(&self) -> Option<EngineEvent> {
        let hole = self.hole?;
        let open = self.in_word && hole.from_s - self.last_s < CUT_RTTY_S;
        open.then_some(EngineEvent::WordCut {
            channel: self.id,
            time_s: self.last_s,
            start: false,
        })
    }

    /// Reports the characters the decoder has given, then the revisions that are ready.
    fn emit(&mut self, now_s: Option<f64>, events: &mut Vec<EngineEvent>) {
        if let Some(after) = &mut self.after {
            after.push(&self.chars);
            match now_s {
                Some(t) => after.advance(t - self.start_s),
                None => after.finish(),
            }
        }
        if !std::mem::replace(&mut self.hole_told, true) {
            events.extend(self.cut_by_hole());
        }
        for mut ch in std::mem::take(&mut self.chars)
            .into_iter()
            .filter_map(|c| c.decoded())
        {
            ch.time_s += self.start_s;
            if let Some(hole) = self.hole.take_if(|h| ch.time_s > h.border_s()) {
                self.begins_s = Some(hole.to_s);
            }
            self.in_word = ch.token != SPACE;
            if self.in_word {
                self.last_s = ch.time_s;
            }
            // the first word that began before the sound did
            let begins_s = self.begins_s.take_if(|_| self.in_word);
            let first = begins_s.is_some();
            self.first_cut = self.in_word
                && (self.first_cut || begins_s.is_some_and(|s| ch.time_s - s < CUT_RTTY_S));
            let end = self.cut_by_hole();
            let cut = self.first_cut.then_some(EngineEvent::WordCut {
                channel: self.id,
                time_s: ch.time_s,
                start: true,
            });
            events.extend(cut.clone().filter(|_| first));
            events.push(EngineEvent::Char {
                channel: self.id,
                ch,
            });
            events.extend(cut);
            events.extend(end);
        }
        for r in self.after.iter_mut().flat_map(RttyAfter::take) {
            // the characters of RTTY go out as they are, so the texts of a revision do too (no `run_filter`)
            events.push(EngineEvent::Revision {
                channel: self.id,
                t_start: r.t_start + self.start_s,
                t_end: r.t_end + self.start_s,
                raw: r.raw,
                ctx: r.ctx,
                alternatives: r.alternatives,
                raw_tokens: r.raw_tokens,
                ctx_tokens: r.ctx_tokens,
                ctx_times: Vec::new(),
                second: false,
                apart: false,
            });
        }
    }
}

/// The log-probability rows of one finished transmission of a channel (P2, [`Engine::take_rows`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelRows {
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first row (`timing::out_time` of its output frame plus the channel's start).
    pub t_start: f64,
    /// Stream time of the last row.
    pub t_end: f64,
    /// `T x VOCAB` log-softmax rows.
    pub rows: Vec<f32>,
}

/// The rows of a channel with the times moved to stream time (the times of revisions are made the same way).
fn channel_rows(
    channel: u32,
    start_time_s: f64,
    rows: impl Iterator<Item = TransmissionRows>,
) -> Vec<ChannelRows> {
    rows.map(|r| ChannelRows {
        channel,
        t_start: start_time_s + cw_core::timing::out_time(r.start),
        t_end: start_time_s + cw_core::timing::out_time(r.last),
        rows: r.rows,
    })
    .collect()
}

/// Streaming decoder and channel manager.
pub struct Engine {
    rtty: Option<RttyChannel>,
    /// The tone rule of the RTTY decoder.
    rtty_decision: cw_rtty::Decision,
    cfg: EngineConfig,
    model: Option<Arc<Model>>,
    scorer: Option<Arc<dyn Scorer>>,
    /// Country file for the zone check, when the profile asks for it.
    cty: Option<Arc<CtyTable>>,
    /// The reader of the second opinion, when the context asks for it (T67.7).
    second: Option<Arc<SecondReader>>,
    /// The callsigns that its channels hear, and whether this engine shares them among them.
    heard: HeardCalls,
    own_heard: bool,
    /// What is closed now is closed by the program, not by the silence of the station ([`Engine::end_here`]).
    ends_here: bool,
    /// Where the events of the call that closes the channels begin.
    closing_from: usize,
    resampler: Resampler,
    pending: Vec<f32>,
    spectrum: SpectrumAnalyzer,
    /// The sound since the last row of the spectrum, for `Spectrum::sound`.
    row_sound: Vec<f32>,
    detector: Detector,
    channels: Vec<Chan>,
    next_id: u32,
    /// AFC capture mode override; `None` = by mode (on for `Single`, off for `Multi` and `Fixed`).
    afc_capture: Option<bool>,
    /// See [`Engine::set_afc_range`].
    afc_range: Option<f64>,
    /// See [`Engine::search_here`].
    search_here: bool,
    /// Rule against invented prosigns and `<ERR>` for the neural decoder of every channel
    /// (T21.22); `None` = off (the default).
    prosign_rule: Option<ProsignRule>,
    /// Callsign book the channel memory counts against (T38.4, stage 4), as the callsign scorer
    /// of the context reads it; `None` without a book or without the memory.
    memory_book: Option<Arc<CallBook>>,
    /// The memory the first channel opened starts with (`EngineParts::memory`), taken when it
    /// opens; `None` after that.
    memory_in: Option<ChannelMemory>,
    /// The memory the last closed channel left, in stream time (see [`Engine::take_context_memory`]).
    memory_out: Option<ChannelMemory>,
    /// Whether the channels keep the rows of their transmissions (P2, [`Engine::set_keep_rows`]).
    keep_rows: bool,
    /// Whether the channels report their key-down stretches (T49.6, [`Engine::set_key_runs`]).
    key_runs: bool,
    /// Rows of the channels closed since the last [`Engine::take_rows`], in stream time.
    rows_closed: Vec<ChannelRows>,
    /// Copy guard of `Multi` mode (T26.3); `None` = off (the default).
    copy_guard: Option<CopyGuard>,
    /// Interference guard of `Multi` mode (T31.2); `None` = off (the default).
    qrn_guard: Option<QrnGuard>,
    /// 8 kHz samples handed to channels so far.
    consumed: u64,
    scratch8k: Vec<f32>,
    /// Largest absolute 8 kHz input sample since the last [`Engine::take_input_peak_dbfs`].
    input_peak: f32,
    frames: Vec<FeatFrame>,
    chars: Vec<DecodedChar>,
    clean: Vec<f32>,
    bad_samples: u64,
    /// A decoder stopped with an error and the person was told (once for the engine: every channel has the same model).
    decoder_error_told: bool,
    /// Events produced before the first call that can deliver them (initial channel).
    queued: Vec<EngineEvent>,
    /// The last `LOOKBACK_S` of 8 kHz audio, fed to channels opened in `Multi` (T14.2) and to
    /// channels reopened on another track in `Single` (T37.1).
    lookback: Lookback,
    /// The noise of the holes that the sound has not passed yet (T44.46).
    fills: VecDeque<hole::Fill>,
    /// Scratch copy of a chunk with that noise (capacity kept).
    filled: Vec<f32>,
    /// Scratch copy of `lookback` when a channel opens (capacity kept).
    history: Vec<f32>,
    /// Scratch for [`Engine::update_afc_bounds`] (capacity kept).
    bounds: Vec<Option<(f64, f64)>>,
    /// Combines the repeats of callsigns into `EngineEvent::CallCandidate` (T14.11).
    tracker: CallTracker,
    /// The final text of the channels and its callsigns ([`EngineEvent::FinalText`]); `None` without a second opinion.
    finals: Option<FinalTexts>,
    /// The characters by which a revision over the beginning of a row is told in parts ([`RowParts`]); only with `finals`.
    row_parts: Option<RowParts>,
    /// The holes in the sound of the last [`HOLES_KEPT_S`] and those that the channels have not reached yet, the oldest first (T44.43).
    holes: VecDeque<Hole>,
    /// Every hole that was told of, also those that are left out as dense ones (T44.43c).
    told_holes: hole::Told,
    /// The channels whose last word was cut because the program closed them, until their final texts are made.
    closing_cuts: Vec<u32>,
    /// Last known tuning frequency of each channel, for the tracker.
    call_freqs: Vec<(u32, f64)>,
    /// The detector skips the spectrum rows before this index: they still hold audio from before a shift of the spectrum
    /// ([`Engine::shift_tracks`]), which would leave a ghost at the old frequencies.
    blind_until_row: u64,
    /// The dial is turned fast: the AFC of the channels is off until this stream time ([`Chan::turn_fast`]).
    afc_waits_s: Option<f64>,
    /// When the dial of the radio took the station of the one signal away, the tone has no channel until this stream time
    /// ([`Engine::turn_dial`]).
    tone_rests_s: f64,
    /// `false` after [`Engine::stop_track_detection`]: the detector gets no rows, and the spectrum is computed only for the
    /// `Spectrum` events.
    detect: bool,
    /// Late revisions of the channels that are closed (see [`Engine::rolling_late`]).
    rolling_late_closed: u64,
    /// The same for [`Engine::foreign_readings`].
    foreign_closed: u64,
}

impl Engine {
    /// Create an engine and perform the start action of the configured mode.
    /// The initial `ChannelOpened` event is delivered by the next call that takes `events`.
    pub fn new(cfg: EngineConfig) -> Result<Self, EngineError> {
        let resampler = Resampler::new(cfg.sample_rate)?;
        if cfg.rtty.is_some() {
            // the RTTY receiver needs none of the CW data but the callsign book for the marks of the
            // callsign candidates (T52.4), the book at `context.scp_path`, and the language model of its
            // revisions (T69.2) when one is named; a book that cannot be read leaves the candidates without
            // marks, not the receiver without start
            let book = cfg
                .context
                .as_ref()
                .and_then(|c| c.scp_path.as_ref())
                .and_then(|p| CallBook::load(p).ok())
                .map(Arc::new);
            let scorer = match &cfg.context {
                Some(c) if !c.lm_path.as_os_str().is_empty() => {
                    let lm = NgramModel::load(&c.lm_path).map_err(|e| {
                        EngineError::Context(format!("{}: {e}", c.lm_path.display()))
                    })?;
                    Some(scorer_from_parts(c, lm, book.as_deref())?)
                }
                _ => None,
            };
            let parts = EngineParts {
                model: None,
                scorer,
                book,
                cty: None,
                memory: None,
                second: None,
                heard: None,
            };
            return Self::assemble(cfg, resampler, parts);
        }
        let model = match &cfg.decoder {
            DecoderKind::Classic => None,
            DecoderKind::Neural { model_dir } => Some(Arc::new(Model::load(model_dir)?)),
        };
        // the classic decoder has no frame probabilities to revise, so no context parts
        let parts = match (&cfg.context, &model) {
            (Some(c), Some(_)) => load_context_parts(c)?,
            _ => EngineParts::default(),
        };
        Self::assemble(cfg, resampler, EngineParts { model, ..parts })
    }

    /// Creates an engine from data that is already loaded (no file is read; web build, T13.5).
    /// `parts` must fit `cfg`: a neural decoder needs `parts.model`; a scorer, a book and a
    /// country file are used only when the layer below them is present, as in [`Engine::new`]
    /// (which builds the same parts from the paths in `cfg` and calls the same code).
    pub fn with_parts(cfg: EngineConfig, parts: EngineParts) -> Result<Self, EngineError> {
        let resampler = Resampler::new(cfg.sample_rate)?;
        if cfg.rtty.is_none()
            && matches!(cfg.decoder, DecoderKind::Neural { .. })
            && parts.model.is_none()
        {
            return Err(EngineError::Model(DecodeError::Backend(
                "the neural decoder needs a model".into(),
            )));
        }
        Self::assemble(cfg, resampler, parts)
    }

    fn assemble(
        cfg: EngineConfig,
        resampler: Resampler,
        parts: EngineParts,
    ) -> Result<Self, EngineError> {
        let model = match (&cfg.rtty, &cfg.decoder) {
            (Some(_), _) | (None, DecoderKind::Classic) => None,
            (None, DecoderKind::Neural { .. }) => parts.model,
        };
        let rtty = cfg.rtty.is_some();
        let scorer = match (&cfg.context, &model) {
            (Some(_), Some(_)) => parts.scorer,
            (Some(_), None) if rtty => parts.scorer,
            _ => None,
        };
        let cty = match (&cfg.context, &scorer) {
            (Some(c), Some(_)) if !rtty && zone_check_wanted(&c.profile) => parts.cty,
            _ => None,
        };
        let second = match (&cfg.context, &scorer) {
            (Some(c), Some(_)) if !rtty && c.second.is_some() => parts.second,
            _ => None,
        };
        // the RTTY receiver has its book with or without a scorer: the tracker reads it for the marks (T52.4)
        let book = match (&cfg.rtty, &cfg.context, &scorer) {
            (Some(_), _, _) | (None, Some(_), Some(_)) => parts.book,
            _ => None,
        };
        // the memory counts against the book the callsign scorer reads: the DX profile leaves the
        // expedition's call out of it (as in `scorer_from_parts`)
        let memory_book = match (&cfg.context, &scorer, &book) {
            (Some(c), Some(_), Some(b)) if c.memory && !rtty => Some(match &c.profile {
                ContextProfile::Dx {
                    dx_call: Some(call),
                } => Arc::new(b.without(call)),
                _ => match b.expected() {
                    Cow::Borrowed(_) => Arc::clone(b),
                    Cow::Owned(expected) => Arc::new(expected),
                },
            }),
            _ => None,
        };
        let finals = second.is_some().then(|| FinalTexts::new(book.clone()));
        let tracker = CallTracker::new(TrackerConfig::default(), book);
        let row_parts = finals.is_some().then(|| {
            RowParts::new(match cfg.decoder {
                DecoderKind::Classic => Stamp::Start,
                DecoderKind::Neural { .. } => Stamp::AfterEnd,
            })
        });
        let max_tracks = max_tracks_for(&cfg.mode);
        let memory_in = parts.memory;
        let own_heard = parts.heard.is_none();
        let mut e = Engine {
            rtty: None,
            cfg,
            model,
            scorer,
            cty,
            second,
            heard: parts.heard.unwrap_or_default(),
            own_heard,
            ends_here: false,
            closing_from: 0,
            resampler,
            pending: Vec::new(),
            spectrum: SpectrumAnalyzer::new(),
            row_sound: Vec::new(),
            detector: Detector::new(DetectorConfig {
                max_tracks,
                ..DetectorConfig::default()
            }),
            channels: Vec::new(),
            next_id: 0,
            afc_capture: None,
            afc_range: None,
            search_here: false,
            prosign_rule: None,
            memory_book,
            memory_in,
            memory_out: None,
            keep_rows: false,
            key_runs: false,
            rows_closed: Vec::new(),
            copy_guard: None,
            qrn_guard: None,
            consumed: 0,
            scratch8k: Vec::new(),
            input_peak: 0.0,
            frames: Vec::new(),
            chars: Vec::new(),
            clean: Vec::new(),
            bad_samples: 0,
            decoder_error_told: false,
            queued: Vec::new(),
            lookback: Lookback::new(LOOKBACK_S, 8000),
            fills: VecDeque::new(),
            filled: Vec::new(),
            history: Vec::new(),
            bounds: Vec::new(),
            tracker,
            finals,
            row_parts,
            holes: VecDeque::new(),
            told_holes: hole::Told::default(),
            closing_cuts: Vec::new(),
            call_freqs: Vec::new(),
            blind_until_row: 0,
            afc_waits_s: None,
            tone_rests_s: 0.0,
            detect: true,
            rolling_late_closed: 0,
            foreign_closed: 0,
            rtty_decision: cw_rtty::Decision::default(),
        };
        let mut ev = Vec::new();
        if let Some(config) = e.cfg.rtty.clone() {
            let decoder = cw_rtty::RttyDecoder::new(&config, e.rtty_decision)?;
            e.open_rtty(config, decoder, &mut ev);
        } else {
            e.start_action(&mut ev);
        }
        e.queued = ev;
        Ok(e)
    }

    /// How many revisions the engine has dropped for being older than [`ROLLING_HORIZON_S`] when
    /// they were ready (T48.3), over all channels, closed ones included. Always 0 without
    /// [`ContextConfig::rolling`].
    pub fn rolling_late(&self) -> u64 {
        self.rolling_late_closed + self.channels.iter().map(|c| c.late.total).sum::<u64>()
    }

    /// How many second readings were made with the knowledge of conversations that are not in English ([`SecondOpinion::foreign`]), over all channels,
    /// closed ones included.
    pub fn foreign_readings(&self) -> u64 {
        let open = self.channels.iter().map(|c| c.decoder.foreign_readings());
        self.foreign_closed + open.sum::<u64>()
    }

    /// Audio at cfg.sample_rate, mono, any block size.
    pub fn push_audio(&mut self, audio: &[f32], events: &mut Vec<EngineEvent>) {
        let from = events.len();
        self.push_audio_inner(audio, events);
        self.track_calls(events, from);
    }

    /// Waits for the context searches that are running on every channel and hands their revisions
    /// (and zone warnings) out now, by the path of [`Engine::push_audio`] (T48.1). The searches
    /// run on their own threads, so the point of the audio at which a revision comes out of
    /// `push_audio` depends on the load of the machine; a measurement of the delay of the
    /// revisions in the stream's own time calls this after every block of audio and gets the same
    /// answer every time. Nothing calls it on its own: without it the engine behaves as before,
    /// and with it the characters, the revisions (text, times, tokens) and their order are the
    /// same, only the call at which a revision is handed out is earlier. A channel without a
    /// context has nothing to wait for.
    pub fn settle_context(&mut self, events: &mut Vec<EngineEvent>) {
        let from = events.len();
        for c in &mut self.channels {
            c.decoder.settle_context();
            push_channel_revisions(c, events);
            push_zone_warnings(
                c.decoder.as_mut(),
                &mut c.zone,
                c.id,
                c.start_time_s,
                events,
            );
        }
        self.apply_copy_guard(from, events);
        self.apply_qrn_guard(from, events);
        self.track_calls(events, from);
    }

    fn push_audio_inner(&mut self, audio: &[f32], events: &mut Vec<EngineEvent>) {
        events.append(&mut self.queued);
        // input sanitising (SPEC §14): non-finite -> 0.0, the rest clamped to [-4, 4]
        self.clean.clear();
        for &x in audio {
            let y = if x.is_finite() {
                x.clamp(-MAX_INPUT, MAX_INPUT)
            } else {
                0.0
            };
            if y.to_bits() != x.to_bits() {
                self.bad_samples += 1;
            }
            self.clean.push(y);
        }
        self.scratch8k.clear();
        self.resampler.process(&self.clean, &mut self.scratch8k);
        self.input_peak = self
            .scratch8k
            .iter()
            .fold(self.input_peak, |m, x| m.max(x.abs()));
        self.pending.extend_from_slice(&self.scratch8k);
        let buf = std::mem::take(&mut self.pending);
        let mut pos = 0;
        while buf.len() - pos >= CHUNK {
            self.process_chunk(&buf[pos..pos + CHUNK], events);
            pos += CHUNK;
        }
        self.pending = buf;
        self.pending.drain(..pos);
    }

    /// End of stream: flush decoders, close channels.
    pub fn finish(&mut self, events: &mut Vec<EngineEvent>) {
        let from = events.len();
        self.closing_from = from;
        self.finish_inner(events);
        self.track_calls(events, from);
        // words still open at the end of the stream
        let open = self.tracker.finish();
        events.extend(open.into_iter().map(EngineEvent::CallCandidate));
    }

    fn finish_inner(&mut self, events: &mut Vec<EngineEvent>) {
        events.append(&mut self.queued);
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            self.process_chunk(&rest, events);
        }
        let from = events.len();
        self.pad_channels_at_end(events);
        self.close_all(events);
        self.apply_copy_guard(from, events);
        self.apply_qrn_guard(from, events);
    }

    /// Sets the tone rule of the RTTY receiver and starts its decoder anew, so it is for an engine that has read no audio yet: a
    /// measurement compares the rules with it (T69.4). The programs leave the default. Without RTTY it is an error.
    pub fn set_rtty_decision(&mut self, decision: cw_rtty::Decision) -> Result<(), EngineError> {
        let (Some(config), Some(channel)) = (&self.cfg.rtty, &mut self.rtty) else {
            return Err(EngineError::Context(
                "the engine has no RTTY receiver".into(),
            ));
        };
        channel.decoder = cw_rtty::RttyDecoder::new(config, decision)?;
        self.rtty_decision = decision;
        Ok(())
    }

    /// Retunes the RTTY receiver of an engine built with `cfg.rtty = Some(..)`: the old channel
    /// is flushed and closed, a new one opens at `config.center_hz` on the same timeline (ids
    /// and stream time continue). An invalid `config` leaves the engine as it was; on an engine
    /// without RTTY it is an error (switching RTTY on or off needs a new engine).
    pub fn tune_rtty(
        &mut self,
        config: cw_rtty::RttyConfig,
        events: &mut Vec<EngineEvent>,
    ) -> Result<(), EngineError> {
        let ends_here = std::mem::take(&mut self.ends_here);
        if self.rtty.is_none() {
            return Err(EngineError::Context(
                "the engine has no RTTY receiver".into(),
            ));
        }
        let decoder = cw_rtty::RttyDecoder::new(&config, self.rtty_decision)?;
        let from = events.len();
        self.ends_here = ends_here;
        self.closing_from = from;
        self.finish_inner(events);
        self.ends_here = false;
        self.track_calls(events, from);
        self.cfg.rtty = Some(config.clone());
        self.open_rtty(config, decoder, events);
        Ok(())
    }

    /// Opens the fixed RTTY channel at `config.center_hz` and forces the mode to `Fixed` there.
    fn open_rtty(
        &mut self,
        config: cw_rtty::RttyConfig,
        decoder: cw_rtty::RttyDecoder,
        events: &mut Vec<EngineEvent>,
    ) {
        let start_s = self.stream_time_s();
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        events.push(EngineEvent::ChannelOpened {
            channel: id,
            freq_hz: config.center_hz,
            time_s: start_s,
        });
        self.set_call_freq(id, config.center_hz);
        self.cfg.mode = Mode::Fixed {
            freq_hz: config.center_hz,
        };
        let after = match (&self.cfg.context, &self.scorer) {
            (Some(c), Some(s)) => Some(RttyAfter::new(&config, c, Arc::clone(s))),
            _ => None,
        };
        self.rtty = Some(RttyChannel {
            decoder,
            after,
            chars: Vec::new(),
            id,
            start_s,
            last_s: f64::NEG_INFINITY,
            in_word: false,
            first_cut: false,
            begins_s: Some(start_s),
            hole: None,
            hole_told: true,
        });
    }

    /// Close all channels, switch mode and run its start action. Ignored by an engine with the RTTY receiver, and, for a mode
    /// other than `Fixed`, by an engine whose track detection was stopped ([`Engine::stop_track_detection`]).
    pub fn set_mode(&mut self, mode: Mode, events: &mut Vec<EngineEvent>) {
        let ends_here = std::mem::take(&mut self.ends_here);
        if self.rtty.is_some() {
            // the RTTY channel is fixed; retune with `tune_rtty` or `Command::SetRtty`
            return;
        }
        if !self.detect && !matches!(mode, Mode::Fixed { .. }) {
            // `Single` and `Multi` choose their channels from the tracks, and this engine has none
            return;
        }
        let from = events.len();
        events.append(&mut self.queued);
        let guard_from = events.len();
        self.ends_here = ends_here;
        self.closing_from = from;
        self.close_all(events);
        self.ends_here = false;
        self.apply_copy_guard(guard_from, events);
        self.apply_qrn_guard(guard_from, events);
        if let Some(g) = self.copy_guard.as_mut() {
            g.reset();
        }
        if let Some(g) = self.qrn_guard.as_mut() {
            g.reset();
        }
        self.cfg.mode = mode;
        self.detector.set_max_tracks(max_tracks_for(&self.cfg.mode));
        self.start_action(events);
        self.track_calls(events, from);
    }

    /// The configuration, with the mode of now ([`Engine::set_mode`]).
    pub fn config(&self) -> &EngineConfig {
        &self.cfg
    }

    /// The neural model it decodes with, to share it with another engine; `None` with the classic decoder and in RTTY.
    pub fn model(&self) -> Option<Arc<Model>> {
        self.model.clone()
    }

    /// Feeds the callsign tracker with the events from `from` on and appends the candidates that
    /// changed (`EngineEvent::CallCandidate`) after them. With a second opinion it also puts the final text into its events.
    fn track_calls(&mut self, events: &mut Vec<EngineEvent>, from: usize) {
        self.fill_final_texts(events, from);
        // only what both editions are told: the final text has the whole revisions
        if let Some(rows) = &mut self.row_parts {
            rows.divide(events, from);
        }
        let mut updates = Vec::new();
        for e in events.iter().skip(from) {
            match e {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => self.set_call_freq(*channel, *freq_hz),
                EngineEvent::Char { channel, ch } => {
                    let f = self
                        .call_freqs
                        .iter()
                        .find(|x| x.0 == *channel)
                        .map_or(0.0, |x| x.1);
                    updates.extend(self.tracker.push(*channel, f, ch));
                }
                EngineEvent::WordCut {
                    channel, time_s, ..
                } => {
                    let _ = self
                        .tracker
                        .push(*channel, 0.0, &DecodedChar::word_cut(*time_s));
                }
                EngineEvent::ChannelClosed { channel, .. } => {
                    updates.extend(self.tracker.end_channel(*channel));
                    self.call_freqs.retain(|x| x.0 != *channel);
                }
                _ => {}
            }
        }
        // AFC moves the channels: the next call's characters get the frequency of now
        let open: Vec<(u32, f64)> = self
            .channels
            .iter()
            .map(|c| (c.id, c.channel.freq_hz()))
            .collect();
        for (id, f) in open {
            self.set_call_freq(id, f);
        }
        events.extend(updates.into_iter().map(EngineEvent::CallCandidate));
    }

    /// Puts the characters and the callsigns into the [`EngineEvent::FinalText`] events from `from` on.
    fn fill_final_texts(&mut self, events: &mut [EngineEvent], from: usize) {
        let Some(finals) = &mut self.finals else {
            return;
        };
        // the text of a channel that closes comes in parts: each of them has to know that the last word is cut
        for channel in &self.closing_cuts {
            finals.cut(*channel);
        }
        // the tones of the channels that are opened here
        let mut opened: Vec<(u32, f64)> = Vec::new();
        for i in from..events.len() {
            let next = events.get(i + 1);
            let closing = match next {
                Some(EngineEvent::ChannelClosed { channel, .. }) => Some(*channel),
                _ => None,
            };
            match &mut events[i] {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => opened.push((*channel, *freq_hz)),
                EngineEvent::Char { channel, ch } => finals.raw(*channel, ch),
                EngineEvent::WordCut {
                    channel,
                    time_s,
                    start,
                } => {
                    let by_hole = self.holes.iter().any(|h| *time_s > h.from_s);
                    match (*start, by_hole) {
                        (true, false) => finals.cut_start(*channel, *time_s),
                        (false, _) if self.closing_cuts.contains(channel) => {}
                        _ => finals.cut_here(*channel, *time_s, *start),
                    }
                }
                EngineEvent::Revision {
                    channel,
                    t_start,
                    t_end,
                    raw_tokens,
                    ctx_tokens,
                    second,
                    apart,
                    ..
                } => finals.revision(
                    *channel,
                    Revised {
                        t_start: *t_start,
                        t_end: *t_end,
                        raw_tokens,
                        ctx_tokens,
                        second: *second,
                        apart: *apart,
                    },
                ),
                EngineEvent::FinalText {
                    channel,
                    t,
                    chars,
                    calls,
                } => {
                    let mut tones = self.call_freqs.iter().chain(&opened);
                    let hz = tones.find(|x| x.0 == *channel).map_or(0.0, |x| x.1);
                    let closes = closing == Some(*channel);
                    let ends: Vec<f64> = chars.iter().map(|c| c.time_s).collect();
                    (*t, *chars, *calls) = finals.judged(*channel, hz, (*t, &ends), closes);
                }
                EngineEvent::ChannelClosed { channel, .. } => finals.closed(*channel),
                _ => {}
            }
        }
        self.closing_cuts.clear();
    }

    fn set_call_freq(&mut self, channel: u32, freq_hz: f64) {
        match self.call_freqs.iter_mut().find(|x| x.0 == channel) {
            Some(x) => x.1 = freq_hz,
            None => self.call_freqs.push((channel, freq_hz)),
        }
    }

    /// Open channels with their current frequency and speed estimate: the decoder's own value, whatever was decoded (annotation,
    /// the wide-band tools and the bench features read it; the screens use [`Engine::channels_shown`]).
    pub fn channels(&self) -> Vec<ChannelInfo> {
        self.channel_infos(0, |d| d.wpm())
    }

    /// The open channels as the screens show them (PL-2, R5c RC5-4): the speed is left out until [`WPM_MIN_CHARS`] letters and digits
    /// of the channel were reported, since the estimate of a decoder that decoded nothing is its starting value (20 WPM), not a
    /// measurement, and it is the one of [`ChannelDecoder::shown_wpm`] (T67.33f). Everything else is [`Engine::channels`].
    pub fn channels_shown(&self) -> Vec<ChannelInfo> {
        self.channel_infos(WPM_MIN_CHARS, |d| d.shown_wpm())
    }

    fn channel_infos(
        &self,
        min_chars: u32,
        wpm: fn(&dyn ChannelDecoder) -> Option<f32>,
    ) -> Vec<ChannelInfo> {
        if let (Some(r), Some(cfg)) = (&self.rtty, &self.cfg.rtty) {
            return vec![ChannelInfo {
                channel: r.id,
                freq_hz: cfg.center_hz,
                wpm: None,
                key_silence_s: None,
                snr_db: None,
            }];
        }
        let tracks = self.detector.tracks();
        self.channels
            .iter()
            .map(|c| ChannelInfo {
                channel: c.id,
                freq_hz: c.channel.freq_hz(),
                wpm: wpm(c.decoder.as_ref()).filter(|_| c.chars_out >= min_chars),
                key_silence_s: c.decoder.key_silence_s(),
                snr_db: c
                    .track_id
                    .and_then(|id| tracks.iter().find(|t| t.id == id))
                    .map(|t| t.snr_db),
            })
            .collect()
    }

    /// The detector's confirmed tracks, sorted by frequency (read-only; T29.1). `last_seen_s` is
    /// stream time of the last detection, so `stream_time_s() - last_seen_s` is the silence of a
    /// track. Does not change decoding and sends no event. Always empty after
    /// [`Engine::stop_track_detection`].
    pub fn tracks(&self) -> &[Track] {
        self.detector.tracks()
    }

    /// Stops the engine's own spectrum and track detector for the rest of its life (T44.25), for an engine that only ever
    /// decodes one fixed frequency (a decoder of one signal of a wide band, where the detection is done on the wide spectrum).
    /// In `Fixed` mode, and with the RTTY receiver, nothing the engine decodes or reports depends on them: the characters, the
    /// revisions and every other event stay bit for bit the same (tests `mode_switch_golden`), and the spectrum and the detector
    /// are about an eighth of the cost of such an engine.
    ///
    /// Accepted (returns `true`) only while the mode is `Fixed` (or the RTTY receiver runs) and before the first audio was
    /// processed; otherwise nothing changes and the result is `false`. Afterwards:
    /// - [`Engine::tracks`] stays empty;
    /// - the spectrum is still computed when `EngineConfig::emit_spectrum` asks for the `Spectrum` events (the same rows);
    /// - [`Engine::set_mode`] to another `Fixed` frequency works as always, and to `Single` or `Multi` is ignored, because the
    ///   detector those modes need has not heard the audio so far; an engine that may leave `Fixed` must not call this.
    ///
    /// An engine on which this was never called behaves exactly as before the method existed, also when its mode changes.
    pub fn stop_track_detection(&mut self) -> bool {
        if !self.detect {
            return true;
        }
        if !matches!(self.cfg.mode, Mode::Fixed { .. }) || self.spectrum.total_samples() != 0 {
            return false;
        }
        self.detect = false;
        true
    }

    /// Whether the engine runs its own track detector: `true` unless [`Engine::stop_track_detection`] was accepted.
    pub fn track_detection(&self) -> bool {
        self.detect
    }

    /// Number of input samples replaced or clamped by the input sanitiser.
    pub fn bad_samples(&self) -> u64 {
        self.bad_samples
    }

    /// Sum of the capacities (bytes) of the engine's growable internal buffers;
    /// used by the soak test to check that memory stays bounded.
    pub fn debug_buffer_bytes(&self) -> usize {
        use std::mem::size_of;
        self.pending.capacity() * size_of::<f32>()
            + self.scratch8k.capacity() * size_of::<f32>()
            + self.clean.capacity() * size_of::<f32>()
            + self.frames.capacity() * size_of::<FeatFrame>()
            + self.chars.capacity() * size_of::<DecodedChar>()
            + self.queued.capacity() * size_of::<EngineEvent>()
            + self.channels.capacity() * size_of::<Chan>()
            + self.lookback.debug_buffer_bytes()
            + self.history.capacity() * size_of::<f32>()
            + self.filled.capacity() * size_of::<f32>()
            + self.bounds.capacity() * size_of::<Option<(f64, f64)>>()
            + self.finals.as_ref().map_or(0, FinalTexts::buffer_bytes)
            + self.row_parts.as_ref().map_or(0, RowParts::buffer_bytes)
            + self
                .channels
                .iter()
                .map(|c| {
                    let runs = c.runs.as_ref().map_or(0, RunLog::debug_buffer_bytes);
                    c.channel.debug_buffer_bytes() + c.decoder.debug_buffer_bytes() + runs
                })
                .sum::<usize>()
    }

    /// Forgets the CQ station of every channel's zone check (Clear, `Command::ForgetZoneStations`): the text is not
    /// changed, and the open channels keep running.
    pub fn forget_zone_stations(&mut self) {
        for c in &mut self.channels {
            if let Some(z) = c.zone.as_mut() {
                z.forget_station();
            }
        }
    }

    /// The whole spectrum was shifted by `delta_hz` (the radio was retuned, T40.6): every open channel, every track of the detector
    /// and the frequency the mode asks for move by the same amount, so nothing is closed or opened and the text goes on in the same
    /// channels. The look-back audio (taken before the shift) is dropped, so a channel opened right after does not replay it at the
    /// wrong frequency, and a transmission that is going on is not read by the second opinion ([`Engine::cut_sound`]). A call with 0
    /// (or a value that is not finite) changes nothing. The RTTY receiver is not moved (its tuning is its own).
    pub fn shift_tracks(&mut self, delta_hz: f64) {
        if !delta_hz.is_finite() || delta_hz == 0.0 {
            return;
        }
        self.detector.shift(delta_hz);
        for c in &mut self.channels {
            c.channel.shift_freq(delta_hz);
            c.move_places(delta_hz);
            if let Some((hz, _)) = c.dialled.as_mut() {
                *hz += delta_hz;
            }
        }
        for f in &mut self.call_freqs {
            f.1 += delta_hz;
        }
        self.leave_sound();
        self.cut_sound();
        match &mut self.cfg.mode {
            Mode::Fixed { freq_hz } => *freq_hz += delta_hz,
            Mode::Single { target_hz, .. } => *target_hz += delta_hz,
            Mode::Multi { .. } => {}
        }
    }

    /// The audio until now was heard at other tones: no channel that is opened later replays it, and the rows that still contain it do not reach the
    /// detector.
    fn leave_sound(&mut self) {
        self.lookback.clear();
        self.be_blind(0);
    }

    /// The rows until now and `rows` more do not reach the detector. The slow end of a fast turn does not open its eyes sooner.
    fn be_blind(&mut self, rows: u64) {
        let samples = self.spectrum.total_samples();
        let now = samples.div_ceil(cw_dsp::spectrum::SPEC_HOP as u64);
        self.blind_until_row = self.blind_until_row.max(now + rows);
    }

    /// The program ends the reading here, whatever the stations are sending: the last word of a channel that the next call closes ([`Engine::finish`],
    /// [`Engine::set_mode`], [`Engine::leave_band`] or [`Engine::tune_rtty`]) is cut in the middle when its key was down a moment ago
    /// ([`EngineEvent::WordCut`]). The end of a sound file is no such place. The text is the same with this call and without it, and without it nothing is
    /// different at all.
    pub fn end_here(&mut self) {
        self.ends_here = true;
    }

    /// The sound of every channel is cut here (the dial was turned, samples are missing, the channel is taken away from a station that
    /// goes on): a transmission that is going on is not read by the second opinion ([`ContextConfig::second`]), its sound does not
    /// belong together. The text of the network goes on as it is. Without a second opinion it does nothing.
    pub fn cut_sound(&mut self) {
        for c in &mut self.channels {
            c.decoder.sound_cut();
        }
    }

    /// The sound that was given so far ends in a hole (T44.43): samples are missing here, or it is not known how many. The next `filled_s` seconds of the
    /// sound are the silence that was put in their place; 0 when nothing was put there. A second call without sound in between makes the hole longer. The
    /// word that is open at the hole is cut at its end, and the first word after it is judged like the first word of a channel
    /// ([`EngineEvent::WordCut`]); the letters stay as they are. A silence of up to [`hole::SHORT_HOLE_S`] is no hole. Without this call nothing is
    /// different. Short holes that come very often are left out in the same way (T44.43c): one that is at most [`hole::DENSE_HOLE_S`] long, as are the three
    /// before it, and all four within [`hole::DENSE_WITHIN_S`]. Returns whether the hole is one that cuts.
    pub fn sound_hole(&mut self, filled_s: f64) -> bool {
        if filled_s > 0.0 && filled_s <= hole::SHORT_HOLE_S {
            return false;
        }
        // (also a hole that cuts nothing, being one of a dense row: the level of the noise goes on through it)
        if filled_s > 0.0 {
            self.fill_hole(filled_s);
        }
        let from_s = (self.consumed + self.pending.len() as u64) as f64 / 8000.0;
        if self.told_holes.dense(from_s, filled_s.max(0.0)) {
            return false;
        }
        let hole = Hole {
            from_s,
            to_s: from_s + filled_s.max(0.0),
        };
        self.holes.retain(|h| from_s - h.to_s < HOLES_KEPT_S);
        hole::note(&mut self.holes, hole);
        for c in &mut self.channels {
            c.holes.add(hole);
        }
        if let Some(r) = &mut self.rtty {
            r.hole = self.holes.back().copied();
            r.hole_told = false;
        }
        true
    }

    /// Notes the noise for the `filled_s` seconds of silence that come next (T44.46, [`hole::Fill`]): as loud as the sound of the last moments.
    /// Silence that follows other such silence goes on with its noise. With less than half a second of sound, or with silence, before it, nothing.
    fn fill_hole(&mut self, filled_s: f64) {
        let from = self.consumed + self.pending.len() as u64;
        let to = from.saturating_add((filled_s * 8000.0).round() as u64);
        if let Some(last) = self.fills.back_mut() {
            if from.abs_diff(last.to) <= FILL_TOUCH {
                last.to = to;
                return;
            }
        }
        self.lookback.copy_to(&mut self.history);
        self.history.extend_from_slice(&self.pending);
        if self.history.len() < FILL_HEARD {
            return;
        }
        if let Some(sigma) = noise_sigma(&self.history) {
            self.fills.push_back(hole::Fill::new(from, to, sigma));
        }
    }

    /// The dial of the radio was turned by hand (T39.36): the band moved by `delta_hz` under the tone that is listened to. The events begin with
    /// [`EngineEvent::DialTurned`]; a call with 0 (or a value that is not finite) and one to the RTTY receiver change nothing.
    ///
    /// With many signals every channel goes with its station. With one the tone of the mode stays, and the channel goes with its station while that is
    /// within the capture of the tone: the operator brings a station to the tone, or passes one by, and its text is not interrupted. Beyond the
    /// capture the channel is closed, once, and the result is `true`. The next one is opened on the first signal that comes within the capture, or at
    /// the tone when the dial has rested for [`DIAL_REST_S`]. A channel that has heard nobody is at the tone, not at a station, and stays there; the
    /// channel of the fixed mode always does. A station that comes nearer to the tone than the own one is taken later, as ever.
    pub fn turn_dial(&mut self, delta_hz: f64, events: &mut Vec<EngineEvent>) -> bool {
        if !delta_hz.is_finite() || delta_hz == 0.0 || self.rtty.is_some() {
            return false;
        }
        let from = events.len();
        events.append(&mut self.queued);
        let (mode, now_s) = (self.cfg.mode.clone(), self.stream_time_s());
        let tone_hz = match mode {
            Mode::Fixed { freq_hz } => Some(freq_hz),
            Mode::Single { target_hz, .. } => Some(target_hz),
            Mode::Multi { .. } => None,
        };
        events.push(EngineEvent::DialTurned {
            delta_hz,
            tone_hz,
            time_s: now_s,
        });
        self.tracker.note_turn(delta_hz, now_s);
        if let Some(f) = &mut self.finals {
            f.note_turn(delta_hz, now_s);
        }
        self.detector.shift(delta_hz);
        self.leave_sound();
        self.cut_sound();
        if FastTurns::is_fast(delta_hz) {
            // the signals pass the tones faster than a track follows: none is looked for until the dial rests
            self.detector.restart(now_s - FAST_BEFORE_S);
            self.be_blind(blind_rows());
        }
        let mut left = false;
        match mode {
            Mode::Fixed { .. } => {}
            Mode::Multi { .. } => {
                let fast = FastTurns::is_fast(delta_hz);
                if fast {
                    self.afc_waits_s = Some(now_s + FAST_AFTER_S);
                }
                for c in &mut self.channels {
                    // the slow end of a fast turn as well
                    if fast || self.afc_waits_s.is_some() {
                        c.turn_fast(delta_hz, now_s);
                    } else {
                        c.turn(delta_hz, now_s);
                    }
                }
                self.close_trackless(events);
            }
            Mode::Single {
                target_hz,
                capture_hz,
            } => {
                let tracks = self.detector.tracks();
                if let Some(c) = self.channels.first_mut() {
                    let own = tracks.iter().find(|t| c.track_id == Some(t.id));
                    if own.is_some() || c.chars_out > 0 {
                        c.turn(delta_hz, now_s);
                        let hz = own.map_or(c.channel.freq_hz(), |t| t.freq_hz);
                        left = (hz - target_hz).abs() > capture_hz;
                    }
                }
                if left {
                    let _ = self.close_index(0, events);
                }
                self.tone_rests_s = now_s + DIAL_REST_S;
            }
        }
        self.track_calls(events, from);
        left
    }

    /// The radio is somewhere else, or hears the band the other way round (T39.36): nothing that was heard is there. Every channel is closed, the
    /// signals are forgotten with the audio, and `mode` starts as with [`Engine::set_mode`]. Ignored by an engine with the RTTY receiver.
    pub fn leave_band(&mut self, mode: Mode, events: &mut Vec<EngineEvent>) {
        if self.rtty.is_some() {
            self.ends_here = false;
            return;
        }
        self.detector.forget();
        self.leave_sound();
        self.set_mode(mode, events);
    }

    /// Switches AFC on or off for the open channels and those opened later (it can be changed
    /// while the engine runs, 2026-11-30). Switching off leaves each channel at the frequency it
    /// reached; switching on starts the AFC of each channel afresh. Without a call the setting of
    /// `EngineConfig::afc` stays, and the decoding is the same as before this method existed. The
    /// RTTY receiver has no AFC and ignores it.
    pub fn set_afc(&mut self, on: bool) {
        self.cfg.afc = on;
        let capture = self.afc_capture();
        for c in &mut self.channels {
            if c.channel.afc_on() != on {
                c.channel.set_afc(on);
                c.channel.set_afc_capture(capture);
            }
        }
    }

    /// True when AFC is on for the channels (`EngineConfig::afc` or the last [`Engine::set_afc`]).
    pub fn afc(&self) -> bool {
        self.cfg.afc
    }

    /// Overrides AFC capture mode (the first correction of a channel takes the whole measured
    /// error). Default without a call: on in `Single`, off in `Fixed` and in
    /// `Multi`, whose channels open at the tone of their track (T67.66). Applies to open and future channels.
    pub fn set_afc_capture(&mut self, on: bool) {
        self.afc_capture = Some(on);
        for c in &mut self.channels {
            c.channel.set_afc_capture(on);
        }
    }

    /// Runs the searches of finished transmissions on the calling thread, in the channels that are open and in those opened later
    /// (T44.36). Their revisions are then in the same place of the events on every machine; by default each search has a thread of
    /// its own and its revision comes when it is done.
    pub fn search_here(&mut self) {
        self.search_here = true;
        for c in &mut self.channels {
            c.decoder.search_here();
        }
    }

    /// Keeps the AFC of a `Fixed` engine within `range_hz` of the frequency the channel is opened at (T70.6), so that a
    /// stronger neighbour cannot pull the channel onto itself; `None` (the default) = no such limit, the same bits as before
    /// this method existed. Applies to the open channel (around its present frequency) and to those opened later. `Single`
    /// and `Multi` ignore it: the first follows one station, the second has the bounds of T29.2.
    pub fn set_afc_range(&mut self, range_hz: Option<f64>) {
        self.afc_range = range_hz;
        if matches!(self.cfg.mode, Mode::Fixed { .. }) {
            for c in &mut self.channels {
                let f = c.channel.freq_hz();
                c.channel.set_afc_bounds(range_hz.map(|r| (f - r, f + r)));
            }
        }
    }

    /// Moves the middle of the range of [`Engine::set_afc_range`] to `centre_hz` (T70.6): the station went there. The open channel comes
    /// along to the edge of the range when it is outside. Nothing happens without a range or in another mode.
    pub fn move_afc_range(&mut self, centre_hz: f64) {
        let (Mode::Fixed { .. }, Some(r)) = (&self.cfg.mode, self.afc_range) else {
            return;
        };
        for c in &mut self.channels {
            let f = c.channel.freq_hz();
            c.channel
                .shift_freq(f.clamp(centre_hz - r, centre_hz + r) - f);
            c.channel
                .set_afc_bounds(Some((centre_hz - r, centre_hz + r)));
        }
    }

    /// Turns the prosign rule (T21.22) on or off for every open channel and for those opened
    /// later: with `Some`, the neural decoder emits a prosign or `<ERR>` only if its confidence
    /// reaches `min_conf` ([`ProsignRule`]). Default off; the classic decoder has no such tokens.
    pub fn set_prosign_rule(&mut self, rule: Option<ProsignRule>) {
        self.prosign_rule = rule;
        for c in &mut self.channels {
            c.decoder.set_prosign_rule(rule);
        }
    }

    /// Makes the neural decoder of every open channel and of those opened later report the key-down stretches of its key mask as
    /// [`EngineEvent::KeyRun`] (T49.6), for the learning view. Off by default; it reads the key mask only and changes no other
    /// event. The classic decoder has no key mask and reports none.
    pub fn set_key_runs(&mut self, on: bool) {
        self.key_runs = on;
        for c in &mut self.channels {
            c.tell_key_down = on && !c.stamps_start;
            c.decoder.set_key_runs(on || c.wants_key_runs());
        }
    }

    /// True while the channels report their key-down stretches ([`Engine::set_key_runs`]).
    pub fn key_runs(&self) -> bool {
        self.key_runs
    }

    /// Keeps (`true`) or stops keeping the log-probability rows of every finished transmission of
    /// the neural decoder, on every open channel and those opened later, for [`Engine::take_rows`]
    /// (P2: the acoustic n-best list of `iq decode --nbest-out`). Only channels with a context have
    /// such rows (the revision search reads them). Off by default; it changes no event.
    pub fn set_keep_rows(&mut self, keep: bool) {
        self.keep_rows = keep;
        for c in &mut self.channels {
            c.decoder.set_keep_rows(keep);
        }
    }

    /// Hands out the rows of the transmissions finished since the last call, with the times in
    /// stream time: those of the channels closed since then first, then those of each open
    /// channel, each oldest first. Empty unless [`Engine::set_keep_rows`] is on.
    pub fn take_rows(&mut self) -> Vec<ChannelRows> {
        let mut out = std::mem::take(&mut self.rows_closed);
        for c in &mut self.channels {
            out.extend(channel_rows(c.id, c.start_time_s, c.rows.drain(..)));
        }
        out
    }

    /// Turns the copy guard (T26.3, [`crate::copy_guard`]) on with `cfg` (forced into range by
    /// [`CopyGuardConfig::sanitised`]) or off with `None`; the state starts afresh. It acts in
    /// `Multi` only and is off by default: without it no event is touched.
    pub fn set_copy_guard(&mut self, cfg: Option<CopyGuardConfig>) {
        self.copy_guard = cfg.map(CopyGuard::new);
    }

    /// The copy guard's parameters (`None` = off).
    pub fn copy_guard(&self) -> Option<CopyGuardConfig> {
        self.copy_guard.as_ref().map(CopyGuard::config)
    }

    /// The channels the copy guard silenced, oldest first (empty without the guard): the mark of
    /// a silenced channel. Sends no event.
    pub fn copy_guard_muted(&self) -> &[MutedChannel] {
        self.copy_guard.as_ref().map_or(&[], CopyGuard::muted)
    }

    /// Turns the interference guard (T31.2, [`crate::qrn_guard`]) on with `cfg` (the horizon
    /// forced into range by [`QrnGuardConfig::sanitised`]) or off with `None`; the state starts
    /// afresh. It acts in `Multi` only, on channels opened after this call, and is off by
    /// default: without it no event is touched.
    pub fn set_qrn_guard(&mut self, cfg: Option<QrnGuardConfig>) {
        self.qrn_guard = cfg.map(QrnGuard::new);
    }

    /// The interference guard's parameters (`None` = off).
    pub fn qrn_guard(&self) -> Option<QrnGuardConfig> {
        self.qrn_guard.as_ref().map(QrnGuard::config)
    }

    /// The channels the interference guard silenced, oldest first (empty without the guard): the
    /// mark of a silenced channel. Sends no event.
    pub fn qrn_guard_muted(&self) -> &[QrnMuted] {
        self.qrn_guard.as_ref().map_or(&[], QrnGuard::muted)
    }

    /// Every decision of the interference guard, fired or not, oldest first (empty without the
    /// guard): the features of each decided channel, for choosing a rule offline. Sends no event.
    pub fn qrn_guard_decisions(&self) -> &[QrnDecision] {
        self.qrn_guard.as_ref().map_or(&[], QrnGuard::decisions)
    }

    /// The prosign rule now in force (`None` = off).
    pub fn prosign_rule(&self) -> Option<ProsignRule> {
        self.prosign_rule
    }

    /// Whether channels use AFC capture mode (the override or the mode's default).
    pub fn afc_capture(&self) -> bool {
        self.afc_capture
            .unwrap_or(matches!(self.cfg.mode, Mode::Single { .. }))
    }

    /// The peak of the input since the last call, in dBFS ([`peak_dbfs`]), and resets it.
    pub fn take_input_peak_dbfs(&mut self) -> f32 {
        let p = std::mem::take(&mut self.input_peak);
        peak_dbfs(p)
    }

    /// 8 kHz samples consumed / 8000.
    pub fn stream_time_s(&self) -> f64 {
        self.consumed as f64 / 8000.0
    }

    /// The memory the last closed channel left (T38.4, stage 4), with its end times in the
    /// engine's stream time, handed out once; `None` when no channel closed with the memory on.
    /// Call it after [`Engine::finish`], which closes every channel. Together with
    /// [`EngineParts::memory`] it moves a memory from one engine to the next.
    pub fn take_context_memory(&mut self) -> Option<ChannelMemory> {
        self.memory_out.take()
    }

    fn start_action(&mut self, events: &mut Vec<EngineEvent>) {
        match self.cfg.mode.clone() {
            Mode::Fixed { freq_hz } => self.open(freq_hz, None, None, events),
            Mode::Single { target_hz, .. } => self.open(target_hz, None, None, events),
            Mode::Multi { .. } => {}
        }
    }

    /// Opens a channel. In `Multi` it starts with the look-back audio; in `Single`, when
    /// `history_after_s` is given (a channel reopened on another track, T37.1), with the part of
    /// the look-back audio after that stream time, so the characters the closed channel already
    /// reported are not decoded again.
    fn open(
        &mut self,
        freq_hz: f64,
        track_id: Option<u32>,
        history_after_s: Option<f64>,
        events: &mut Vec<EngineEvent>,
    ) {
        // ids saturate instead of wrapping: no more channels once the counter is exhausted
        let id = self.next_id;
        let Some(next) = self.next_id.checked_add(1) else {
            return;
        };
        self.next_id = next;
        // in `Multi` the channel starts with the look-back audio, i.e. that much earlier (T14.2);
        // in `Single` a reopened channel too, but not before the closed channel's last character
        // (T37.1)
        let now = self.stream_time_s();
        let held = self.lookback.len();
        let skip = match (&self.cfg.mode, history_after_s) {
            (Mode::Multi { .. }, _) => 0,
            (Mode::Single { .. }, Some(after)) => {
                let from = now - held as f64 / 8000.0;
                (((after - from) * 8000.0).ceil().max(0.0) as usize).min(held)
            }
            _ => held,
        };
        let with_history = skip < held;
        let start = now - (held - skip) as f64 / 8000.0;
        // the option works with the general profile only (T48.3); with another it is ignored
        let rolling = self.model.is_some()
            && self.scorer.is_some()
            && self
                .cfg
                .context
                .as_ref()
                .is_some_and(|c| c.rolling && matches!(c.profile, ContextProfile::General));
        let in_parts = self.scorer.is_some()
            && (self.cfg.context.as_ref())
                .and_then(|c| c.second.as_ref())
                .is_some_and(|s| s.in_parts);
        let one_station = !matches!(self.cfg.mode, Mode::Multi { .. })
            && (self.cfg.context.as_ref())
                .and_then(|c| c.second.as_ref())
                .is_some_and(|s| s.one_station);
        let mut decoder: Box<dyn ChannelDecoder> = match &self.model {
            Some(m) => Box::new(NeuralWithSpeed {
                neural: match &self.scorer {
                    Some(sc) => {
                        let (beam, n_best) = self
                            .cfg
                            .context
                            .as_ref()
                            .map_or((DEFAULT_BEAM, DEFAULT_N_BEST), |c| (c.beam, c.n_best));
                        let decoder = NeuralDecoder::new(Arc::clone(m)).with_context_search(
                            Arc::clone(sc),
                            beam,
                            n_best,
                        );
                        let decoder = decoder.with_rolling(rolling);
                        let decoder = match &self.second {
                            Some(r) => decoder
                                .with_second(Arc::clone(r), self.heard.channel())
                                .with_parts(in_parts)
                                .with_one_station(one_station)
                                .one_of_many(matches!(self.cfg.mode, Mode::Multi { .. })),
                            None => decoder,
                        };
                        match &self.cfg.context {
                            Some(c) if c.memory => decoder
                                .with_memory(self.memory_book.clone(), c.call_bonus)
                                .with_memory_skip(dx_expedition_call(&c.profile)),
                            _ => decoder,
                        }
                    }
                    None => NeuralDecoder::new(Arc::clone(m)),
                },
                classic: ClassicDecoder::new(),
                discard: Vec::new(),
                rolling: rolling || in_parts,
            }),
            None => Box::new(ClassicDecoder::new()),
        };
        if self.prosign_rule.is_some() {
            decoder.set_prosign_rule(self.prosign_rule);
        }
        if self.keep_rows {
            decoder.set_keep_rows(true);
        }
        if self.search_here {
            decoder.search_here();
        }
        // (without [`Engine::set_key_runs`] until its first word is over, T67.69)
        decoder.set_key_runs(true);
        // the memory of the engine's stream time goes to this channel's own time base
        if let Some(m) = self.memory_in.take() {
            decoder.set_memory(m.shifted(-start));
        }
        let mut channel = Channel::new(freq_hz, self.cfg.afc);
        channel.set_afc_capture(self.afc_capture());
        // the look-back audio fed below already lets AFC capture: the limit applies from the start
        if matches!(self.cfg.mode, Mode::Multi { .. }) {
            channel.set_afc_bounds(self.bounds_for(track_id, None));
        } else if let (Mode::Fixed { .. }, Some(r)) = (&self.cfg.mode, self.afc_range) {
            channel.set_afc_bounds(Some((freq_hz - r, freq_hz + r)));
        }
        self.channels.push(Chan {
            id,
            channel,
            decoder,
            start_time_s: start,
            track_id,
            frame_index: 0,
            zone: self.cty.as_ref().map(|t| ZoneChecker::new(Arc::clone(t))),
            run_filter: match self.second {
                Some(_) => RunFilter::spaces_at_once(),
                None => RunFilter::new(),
            },
            runs: self.second.is_some().then(RunLog::default),
            kept: Vec::new(),
            qrn: (self.qrn_guard.is_some() && matches!(self.cfg.mode, Mode::Multi { .. }))
                .then(QrnTrack::new),
            last_char_s: f64::NEG_INFINITY,
            word_over: true,
            chars_out: 0,
            stamps_start: self.model.is_none(),
            opened_at_s: now,
            last_mark_s: f64::NEG_INFINITY,
            mark_run: 0,
            tell_key_down: self.key_runs && self.model.is_some(),
            rows: Vec::new(),
            rolling,
            second: self.second.is_some(),
            late: LateCount::default(),
            dialled: None,
            was: VecDeque::new(),
            // (what `skip` leaves out was heard)
            first: match skip {
                1.. if with_history => FirstWord::heard_before(start),
                _ => FirstWord::new(start),
            },
            holes: ChannelHoles::after(start, &self.holes),
        });
        events.push(EngineEvent::ChannelOpened {
            channel: id,
            freq_hz,
            time_s: start,
        });
        if self.second.is_some() {
            // it says that this channel has a final text
            events.push(judged_event(id, start, JudgedTo::default()));
        }
        if with_history {
            self.lookback.copy_to(&mut self.history);
            if let Some(c) = self.channels.last_mut() {
                feed_channel(
                    c,
                    &self.history[skip..],
                    self.cfg.capture_features,
                    self.qrn_guard.as_ref().map(QrnGuard::config),
                    &mut self.frames,
                    &mut self.chars,
                    events,
                );
            }
        }
    }

    /// Closes the channel at `idx`; returns the stream time of the last non-space character it
    /// reported before closing (`-inf` when none). What the final flush reports does not count:
    /// an element sequence still open at the close is usually the start of the station the
    /// channel is leaving for (T37.1).
    fn close_index(&mut self, idx: usize, events: &mut Vec<EngineEvent>) -> f64 {
        let mut c = self.channels.remove(idx);
        let last_char_s = c.last_char_s;
        self.chars.clear();
        c.decoder.flush(&mut self.chars);
        emit_key_runs(&mut c, events);
        emit_chars(&mut c, &mut self.chars, events);
        c.run_filter.flush();
        push_channel_revisions(&mut c, events);
        push_zone_warnings(
            c.decoder.as_mut(),
            &mut c.zone,
            c.id,
            c.start_time_s,
            events,
        );
        self.rolling_late_closed += c.late.total;
        self.foreign_closed += c.decoder.foreign_readings();
        if let Some(m) = c.decoder.take_memory() {
            self.memory_out = Some(m.shifted(c.start_time_s));
        }
        c.decoder.take_rows(&mut c.rows);
        let rows = channel_rows(c.id, c.start_time_s, c.rows.drain(..));
        self.rows_closed.extend(rows);
        if self.ends_here {
            let before = events.len();
            cut_word(&c, self.stream_time_s(), self.closing_from, events);
            if events.len() > before {
                self.closing_cuts.push(c.id);
            }
        }
        if c.second {
            // nothing comes any more: the rest of the text
            events.push(judged_event(
                c.id,
                self.stream_time_s(),
                JudgedTo::default(),
            ));
        }
        events.push(EngineEvent::ChannelClosed {
            channel: c.id,
            time_s: self.stream_time_s(),
        });
        last_char_s
    }

    /// Feeds every open channel of the neural decoder whose last element ended less than
    /// `END_PAD_S` before the end `END_PAD_S` of noise at the background level of the look-back
    /// audio before the final flush (T37.4). Only the channels hear it: the detector, the
    /// look-back buffer and the stream time stay at the real end. Nothing happens without
    /// look-back audio or when it is digital silence.
    fn pad_channels_at_end(&mut self, events: &mut Vec<EngineEvent>) {
        let end = self.stream_time_s();
        let wants = |c: &Chan| !c.stamps_start && end - c.last_mark_s < END_PAD_S;
        if !self.channels.iter().any(wants) {
            return;
        }
        self.lookback.copy_to(&mut self.history);
        let Some(sigma) = noise_sigma(&self.history) else {
            return;
        };
        let mut rng = cw_core::rng::Rng::from_seed(END_PAD_SEED);
        let n = (END_PAD_S * 8000.0).round() as usize;
        let pad: Vec<f32> = (0..n).map(|_| (sigma * rng.normal()) as f32).collect();
        let qrn_cfg = self.qrn_guard.as_ref().map(QrnGuard::config);
        // only the neural decoder looks ahead; the classic one reports its last character at the
        // flush and would turn the noise into extra characters (classic gate, T37.4)
        for c in self.channels.iter_mut().filter(|c| wants(c)) {
            let last_mark_s = c.last_mark_s; // of the station, not of the noise
            for block in pad.chunks(CHUNK) {
                feed_channel(
                    c,
                    block,
                    self.cfg.capture_features,
                    qrn_cfg,
                    &mut self.frames,
                    &mut self.chars,
                    events,
                );
            }
            c.last_mark_s = last_mark_s;
        }
    }

    fn close_all(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(mut r) = self.rtty.take() {
            r.decoder.flush(&mut r.chars);
            r.emit(None, events);
            r.closed(self.stream_time_s(), self.ends_here, events);
        }
        while !self.channels.is_empty() {
            let _ = self.close_index(0, events);
        }
    }

    fn process_chunk(&mut self, chunk: &[f32], events: &mut Vec<EngineEvent>) {
        let from = events.len();
        self.process_chunk_inner(chunk, events);
        if self.second.is_some() && self.own_heard {
            self.heard.share();
        }
        self.apply_copy_guard(from, events);
        self.apply_qrn_guard(from, events);
    }

    /// The interference guard (T31.2) on the events from `from` on: characters, revisions and
    /// zone warnings of a silenced channel are removed, the characters of the others are counted
    /// for the rule, and channels that have reached the horizon are decided on (the decision
    /// falls after the characters of this call, which stay). Does nothing without the guard or
    /// outside `Multi`, so the default path is untouched.
    fn apply_qrn_guard(&mut self, from: usize, events: &mut Vec<EngineEvent>) {
        if !matches!(self.cfg.mode, Mode::Multi { .. }) {
            return;
        }
        let Some(mut guard) = self.qrn_guard.take() else {
            return;
        };
        if events.len() > from {
            let tail: Vec<EngineEvent> = events.drain(from..).collect();
            for ev in tail {
                let keep = match &ev {
                    EngineEvent::Char { channel, ch } => {
                        let muted = guard.is_muted(*channel);
                        if !muted {
                            if let Some(t) = self
                                .channels
                                .iter_mut()
                                .find(|c| c.id == *channel)
                                .and_then(|c| c.qrn.as_mut())
                            {
                                t.count_char(ch);
                            }
                        }
                        !muted
                    }
                    EngineEvent::Revision { channel, .. }
                    | EngineEvent::Settled { channel, .. }
                    | EngineEvent::FinalText { channel, .. }
                    | EngineEvent::ZoneWarnings { channel, .. } => !guard.is_muted(*channel),
                    _ => true,
                };
                if keep {
                    events.push(ev);
                }
            }
        }
        let now = self.stream_time_s();
        let cfg = guard.config();
        for c in &mut self.channels {
            let id = c.id;
            if let Some(d) = c.qrn.as_mut().and_then(|t| t.decide(&cfg)) {
                guard.record(QrnDecision {
                    channel: id,
                    time_s: now,
                    ..d
                });
            }
        }
        self.qrn_guard = Some(guard);
    }

    /// The copy guard (T26.3) on the events from `from` on: characters, revisions and zone
    /// warnings of a silenced channel are removed. Does nothing without the guard or outside
    /// `Multi`, so the default path is untouched.
    fn apply_copy_guard(&mut self, from: usize, events: &mut Vec<EngineEvent>) {
        if !matches!(self.cfg.mode, Mode::Multi { .. }) || events.len() <= from {
            return;
        }
        let Some(mut guard) = self.copy_guard.take() else {
            return;
        };
        let tail: Vec<EngineEvent> = events.drain(from..).collect();
        {
            let channels = &self.channels;
            let tracks = self.detector.tracks();
            let peers = |id: u32| -> Option<Peer> {
                let c = channels.iter().find(|c| c.id == id)?;
                let f = c.channel.freq_hz();
                let level_db = tracks
                    .iter()
                    .filter(|t| (t.freq_hz - f).abs() <= GUARD_TRACK_TOL_HZ)
                    .min_by(|a, b| (a.freq_hz - f).abs().total_cmp(&(b.freq_hz - f).abs()))
                    .map(|t| t.snr_db);
                Some(Peer {
                    freq_hz: f,
                    level_db,
                })
            };
            for ev in tail {
                let keep = match &ev {
                    EngineEvent::Char { channel, ch } => guard.push_char(*channel, ch, &peers),
                    EngineEvent::Revision { channel, .. }
                    | EngineEvent::Settled { channel, .. }
                    | EngineEvent::FinalText { channel, .. }
                    | EngineEvent::ZoneWarnings { channel, .. } => !guard.is_muted(*channel),
                    EngineEvent::ChannelClosed { channel, .. } => {
                        guard.close(*channel);
                        true
                    }
                    _ => true,
                };
                if keep {
                    events.push(ev);
                }
            }
        }
        self.copy_guard = Some(guard);
    }

    fn process_chunk_inner(&mut self, chunk: &[f32], events: &mut Vec<EngineEvent>) {
        let mut updated = false;
        let emit = self.cfg.emit_spectrum;
        let detect = self.detect;
        // without the detector and without `Spectrum` events nobody reads the rows (T44.25)
        if detect || emit {
            let detector = &mut self.detector;
            let blind_until = self.blind_until_row;
            let before = self.spectrum.total_samples();
            let row_sound = &mut self.row_sound;
            let mut taken = 0;
            self.spectrum.process(chunk, &mut |idx, power| {
                if detect && self.rtty.is_none() && idx >= blind_until {
                    updated |= detector.push_row(idx, power);
                }
                if emit {
                    // the row is ready with its last sample
                    let end = (256 * idx + 1024).saturating_sub(before) as usize;
                    row_sound.extend_from_slice(&chunk[taken..end]);
                    taken = end;
                    events.push(EngineEvent::Spectrum {
                        time_s: (256 * idx + 512) as f64 / 8000.0,
                        power: power.to_vec(),
                        sound: std::mem::take(row_sound),
                    });
                }
            });
            if emit {
                self.row_sound.extend_from_slice(&chunk[taken..]);
            }
        }
        if let Some(r) = &mut self.rtty {
            r.decoder.process(chunk, &mut r.chars);
            self.consumed += chunk.len() as u64;
            r.emit(Some(self.consumed as f64 / 8000.0), events);
            return;
        }
        // the one signal: a station known before that a fast turn has brought to the tone is taken as soon as no reading tells of more way
        let brought = matches!(self.cfg.mode, Mode::Single { .. })
            && self.channels.is_empty()
            && self.stream_time_s() < self.tone_rests_s
            && self.stream_time_s() - (self.tone_rests_s - DIAL_REST_S) > DIAL_READ_S;
        if updated || brought {
            self.manage_channels(events);
        }
        if let (Mode::Single { target_hz, .. }, true) = (&self.cfg.mode, self.channels.is_empty()) {
            if self.stream_time_s() >= self.tone_rests_s {
                self.open(*target_hz, None, None, events);
            }
        }
        self.update_afc_bounds();
        let now_s = self.stream_time_s();
        if self.afc_waits_s.is_some_and(|t| now_s >= t) {
            self.afc_waits_s = None;
            self.set_afc(self.cfg.afc);
        }
        if self.afc_waits_s.is_none() && matches!(self.cfg.mode, Mode::Multi { .. }) {
            self.channels.iter_mut().for_each(|c| c.note_place(now_s));
        }
        // in a hole the channels and the look-back hear noise in the place of the zeros (T44.46); the detector and the spectrum got the zeros
        while (self.fills.front()).is_some_and(|f| f.to.saturating_add(FILL_TOUCH) < self.consumed)
        {
            self.fills.pop_front();
        }
        let (at, end) = (self.consumed, self.consumed + chunk.len() as u64);
        let mut filled = std::mem::take(&mut self.filled);
        filled.clear();
        let heard = if self.fills.iter().any(|f| f.from < end && f.to > at) {
            filled.extend_from_slice(chunk);
            self.fills.iter_mut().for_each(|f| f.add(at, &mut filled));
            &filled[..]
        } else {
            chunk
        };
        let qrn_cfg = self.qrn_guard.as_ref().map(QrnGuard::config);
        for c in &mut self.channels {
            feed_channel(
                c,
                heard,
                self.cfg.capture_features,
                qrn_cfg,
                &mut self.frames,
                &mut self.chars,
                events,
            );
        }
        if !self.decoder_error_told {
            if let Some(e) = self
                .channels
                .iter_mut()
                .find_map(|c| c.decoder.take_error())
            {
                self.decoder_error_told = true;
                events.push(EngineEvent::DecoderStopped(e));
            }
        }
        self.lookback.push(heard);
        self.consumed += chunk.len() as u64;
        self.filled = filled;
    }

    /// The AFC interval of a channel on track `track_id`: see [`afc_bounds`] (T29.2), and at most [`TRACK_KEEP_HZ`] from the track (T67.66). The
    /// neighbours are the other confirmed tracks and the open channels except the one at index
    /// `skip`. `None` when the track is not known.
    fn bounds_for(&self, track_id: Option<u32>, skip: Option<usize>) -> Option<(f64, f64)> {
        let tracks = self.detector.tracks();
        let own = tracks.iter().find(|t| Some(t.id) == track_id)?;
        let from_tracks = tracks.iter().filter(|x| x.id != own.id).map(|x| x.freq_hz);
        let from_channels = self
            .channels
            .iter()
            .enumerate()
            .filter(|(j, _)| Some(*j) != skip)
            .map(|(_, o)| o.channel.freq_hz());
        let (lo, hi) = afc_bounds(own.freq_hz, from_tracks.chain(from_channels));
        // both intervals have the tone of the track in them
        let near = (own.freq_hz - TRACK_KEEP_HZ, own.freq_hz + TRACK_KEEP_HZ);
        Some((lo.max(near.0), hi.min(near.1)))
    }

    /// In `Multi`: keeps each channel at the tone of its track (T67.66) and off the others (T29.2), see [`Engine::bounds_for`]. A channel that the track
    /// left behind comes after it at once, but not with the AFC off, nor while the dial is turned fast. Other modes never set bounds.
    fn update_afc_bounds(&mut self) {
        if !matches!(self.cfg.mode, Mode::Multi { .. }) {
            return;
        }
        self.bounds.clear();
        for i in 0..self.channels.len() {
            let b = self.bounds_for(self.channels[i].track_id, Some(i));
            self.bounds.push(b);
        }
        for (c, b) in self.channels.iter_mut().zip(&self.bounds) {
            if let (Some((lo, hi)), true) = (*b, c.channel.afc_on()) {
                let hz = c.channel.freq_hz();
                c.channel.shift_freq(hz.clamp(lo, hi) - hz);
            }
            c.channel.set_afc_bounds(*b);
        }
    }

    /// In `Multi`: closes the channels whose track is gone.
    fn close_trackless(&mut self, events: &mut Vec<EngineEvent>) {
        let mut i = 0;
        while i < self.channels.len() {
            let own = self.channels[i].track_id;
            let live = own.is_some_and(|id| self.detector.tracks().iter().any(|t| t.id == id));
            if live {
                i += 1;
            } else {
                // the others go on
                self.channels[i].decoder.hurry();
                let _ = self.close_index(i, events);
            }
        }
    }

    fn manage_channels(&mut self, events: &mut Vec<EngineEvent>) {
        let tracks: Vec<Track> = self.detector.tracks().to_vec();
        match self.cfg.mode.clone() {
            Mode::Fixed { .. } => {}
            Mode::Single {
                target_hz,
                capture_hz,
            } => {
                // the station nearest the target wins, not the strongest (T11.5); ties: stronger.
                // Keying side tracks of the channel's own station do not count (T37.6)
                let dist = |t: &Track| (t.freq_hz - target_hz).abs();
                let nearer = |a: &&Track, b: &&Track| {
                    dist(a)
                        .total_cmp(&dist(b))
                        .then(b.snr_db.total_cmp(&a.snr_db))
                };
                let Some(cur) = self.channels.first() else {
                    // the dial of the radio took the last station away: the first one that comes is the next, with the audio since that turn
                    let next = tracks.iter().filter(|t| dist(t) <= capture_hz);
                    if let Some(t) = next.min_by(nearer) {
                        self.open(t.freq_hz, Some(t.id), Some(f64::NEG_INFINITY), events);
                    }
                    return;
                };
                let own_track = cur
                    .track_id
                    .and_then(|tid| tracks.iter().find(|t| t.id == tid));
                let wpm = cur.decoder.wpm().map_or(0.0, f64::from);
                let fresh = self.stream_time_s() - cur.opened_at_s < SIDEBAND_HOLD_S;
                let side = |t: &Track| {
                    own_track.is_some_and(|o| {
                        is_keying_sideband(t, o, wpm)
                            || (fresh && o.snr_db - t.snr_db >= SIDEBAND_MIN_DB)
                    })
                };
                let best = tracks
                    .iter()
                    .filter(|t| dist(t) <= capture_hz && !side(t))
                    .min_by(nearer);
                if let Some(tid) = cur.track_id {
                    if let Some(own) = tracks.iter().find(|t| t.id == tid && dist(t) <= capture_hz)
                    {
                        // keep the current station unless another is clearly nearer the target
                        let nearer =
                            best.is_some_and(|b| b.id != tid && dist(b) + REOPEN_HZ < dist(own));
                        if !nearer {
                            return;
                        }
                    }
                }
                if let Some(t) = best {
                    // compared with the channel's current (AFC-corrected) frequency
                    if (t.freq_hz - cur.channel.freq_hz()).abs() > REOPEN_HZ {
                        let last = self.close_index(0, events);
                        self.open(t.freq_hz, Some(t.id), Some(last), events);
                    } else {
                        self.channels[0].track_id = Some(t.id);
                    }
                }
            }
            Mode::Multi { max_channels } => {
                self.close_trackless(events);
                let mut order: Vec<&Track> = tracks.iter().collect();
                order.sort_by(|a, b| b.snr_db.total_cmp(&a.snr_db));
                for t in order {
                    if self.channels.len() >= max_channels {
                        break;
                    }
                    if !self.channels.iter().any(|c| c.track_id == Some(t.id)) {
                        self.open(t.freq_hz, Some(t.id), None, events);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_with(mode: Mode) -> Engine {
        Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode,
            decoder: DecoderKind::Classic,
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap()
    }

    /// T67.46a: only a contest with a number after the report keeps callsigns away from there.
    #[test]
    fn a_contest_with_numbers_has_a_number_after_the_report() {
        use cw_lang::ExchangeFormat::{RstAny, RstList, RstPower, RstSerial, RstZone};
        for (exchange, want) in [
            (RstSerial, true),
            (RstPower, true),
            (RstZone, true),
            (RstAny, false),
            (RstList(vec!["MA".into()]), false),
        ] {
            assert_eq!(has_number(&ContextProfile::Contest { exchange }), want);
        }
        assert!(!has_number(&ContextProfile::General));
        assert!(!has_number(&ContextProfile::Dx { dx_call: None }));
    }

    #[test]
    fn afc_bounds_limit_the_move_towards_each_neighbour() {
        // neighbours 30 Hz above and 40 Hz below: at most 12 Hz up and 16 Hz down
        let (lo, hi) = afc_bounds(1000.0, [1030.0, 960.0, 1100.0].into_iter());
        assert!(
            (hi - 1012.0).abs() < 1e-9 && (lo - 984.0).abs() < 1e-9,
            "{lo} {hi}"
        );
        // a neighbour on the same frequency freezes the channel in its direction
        let (lo, hi) = afc_bounds(1000.0, [1000.0].into_iter());
        assert!((hi - 1000.0).abs() < 1e-9 && lo == f64::NEG_INFINITY);
        // no neighbours: open interval
        let (lo, hi) = afc_bounds(1000.0, std::iter::empty());
        assert!(lo == f64::NEG_INFINITY && hi == f64::INFINITY);
    }

    #[test]
    fn a_silenced_channel_has_no_final_text_either() {
        use cw_core::token::encode;
        let mut e = engine_with(Mode::Multi { max_channels: 4 });
        let text = |channel| judged_event(channel, 9.0, JudgedTo::default());
        let left = |ev: &[EngineEvent]| -> Vec<u32> {
            let of = |x: &EngineEvent| match x {
                EngineEvent::FinalText { channel, .. } => *channel,
                other => panic!("{other:?}"),
            };
            ev.iter().map(of).collect()
        };
        // the copy guard: the channel 1 is a weaker copy of the channel 0
        let mut guard = CopyGuard::new(CopyGuardConfig {
            window_chars: 8,
            ..CopyGuardConfig::default()
        });
        let near = |id: u32| {
            Some(Peer {
                freq_hz: 600.0 + 10.0 * f64::from(id),
                level_db: None,
            })
        };
        for (i, &token) in encode("CQ SP9ABC TEST DE SP9ABC")
            .unwrap()
            .iter()
            .enumerate()
        {
            for (channel, confidence) in [(0, 0.95), (1, 0.6)] {
                let ch = DecodedChar::new(token, 0.2 * i as f64, confidence);
                let _ = guard.push_char(channel, &ch, &near);
            }
        }
        assert!(guard.is_muted(1) && !guard.is_muted(0));
        e.copy_guard = Some(guard);
        let mut ev = vec![text(0), text(1), text(2)];
        e.apply_copy_guard(0, &mut ev);
        assert_eq!(left(&ev), [0, 2]);
        // the guard against interference
        e.set_qrn_guard(Some(QrnGuardConfig::default()));
        if let Some(g) = &mut e.qrn_guard {
            g.record(QrnDecision {
                channel: 2,
                time_s: 1.0,
                fired: true,
                values: [None; 5],
                chars: 0,
            });
        }
        e.apply_qrn_guard(0, &mut ev);
        assert_eq!(left(&ev), [0]);
    }

    #[test]
    fn afc_bounds_are_set_in_multi_only() {
        let mut e = engine_with(Mode::Multi { max_channels: 4 });
        let mut ev = Vec::new();
        let tone = |hz: f32| -> Vec<f32> {
            (0..8000 * 4)
                .map(|i| 0.3 * (2.0 * std::f32::consts::PI * hz * i as f32 / 8000.0).sin())
                .collect()
        };
        let mix: Vec<f32> = tone(900.0)
            .iter()
            .zip(tone(930.0))
            .map(|(a, b)| a + b)
            .collect();
        e.push_audio(&mix, &mut ev);
        assert!(e.channels().len() >= 2);
        assert!(e.bounds.iter().any(|b| b.is_some()), "{:?}", e.bounds);
        let mut f = engine_with(Mode::Fixed { freq_hz: 900.0 });
        f.push_audio(&mix, &mut ev);
        assert!(f.bounds.is_empty());
    }

    #[test]
    fn peak_levels_in_dbfs() {
        assert!(peak_dbfs(1.0).abs() < 0.01);
        assert!((peak_dbfs(0.5) + 6.02).abs() < 0.01);
        assert_eq!(peak_dbfs(0.0), SILENCE_DBFS);
        assert_eq!(peak_dbfs(f32::NAN), SILENCE_DBFS);
        assert_eq!(
            peak_dbfs(1e-9),
            SILENCE_DBFS,
            "never below the silence level"
        );
    }

    #[test]
    fn the_engine_reports_the_input_peak_since_the_last_call() {
        let mut e = engine_with(Mode::Fixed { freq_hz: 600.0 });
        let mut ev = Vec::new();
        assert_eq!(e.take_input_peak_dbfs(), SILENCE_DBFS);
        // a half-scale tone at 8 kHz (the resampler passes the rate through)
        let tone: Vec<f32> = (0..4000)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 600.0 * i as f32 / 8000.0).sin())
            .collect();
        e.push_audio(&tone, &mut ev);
        let p = e.take_input_peak_dbfs();
        assert!((p + 6.02).abs() < 0.3, "{p}");
        // the next call starts from silence again
        assert_eq!(e.take_input_peak_dbfs(), SILENCE_DBFS);
        e.push_audio(&vec![0.0; 4000], &mut ev);
        assert_eq!(e.take_input_peak_dbfs(), SILENCE_DBFS);
        // an overload is visible
        e.push_audio(&vec![1.0; 800], &mut ev);
        assert!(e.take_input_peak_dbfs() > -1.0);
    }

    #[test]
    fn tracks_are_exposed_read_only_with_their_last_seen_time() {
        let mut e = engine_with(Mode::Multi { max_channels: 4 });
        let mut ev = Vec::new();
        assert!(e.tracks().is_empty());
        let tone: Vec<f32> = (0..8000 * 4)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 900.0 * i as f32 / 8000.0).sin())
            .collect();
        e.push_audio(&tone, &mut ev);
        // a pure tone also leaves weak spurs: the strongest track is the tone
        let strongest = |e: &Engine| {
            e.tracks()
                .iter()
                .max_by(|a, b| a.snr_db.total_cmp(&b.snr_db))
                .cloned()
                .unwrap()
        };
        let t = strongest(&e);
        assert!(t.confirmed && (t.freq_hz - 900.0).abs() < 10.0, "{t:?}");
        assert!(e.tracks().windows(2).all(|w| w[0].freq_hz <= w[1].freq_hz));
        let now = e.stream_time_s();
        assert!(now - t.last_seen_s < 1.0, "{} {now}", t.last_seen_s);
        // the accessor is a pure read: calling it changes nothing, last_seen never runs ahead
        assert_eq!(e.tracks(), e.tracks());
        assert!(e.tracks().iter().all(|x| x.last_seen_s <= now));
        let mut rng = cw_core::rng::Rng::from_seed(7);
        let noise: Vec<f32> = (0..8000).map(|_| 0.01 * rng.normal() as f32).collect();
        e.push_audio(&noise, &mut ev);
        assert!(e
            .tracks()
            .iter()
            .all(|x| x.last_seen_s <= e.stream_time_s()));
    }

    #[test]
    fn keying_sidebands_are_odd_multiples_of_the_dot_rate_of_a_fast_station() {
        let track = |freq_hz: f64, snr_db: f32| Track {
            id: 0,
            freq_hz,
            snr_db,
            confirmed: true,
            last_seen_s: 0.0,
        };
        let own = track(670.0, 29.0);
        // 45 WPM: dot rate 18.75 Hz; side tracks seen at 577, 725 and 764 Hz
        for f in [577.0, 725.0, 764.0, 670.0 + 7.0 * 18.75] {
            assert!(is_keying_sideband(&track(f, 8.0), &own, 45.0), "{f}");
        }
        // between the odd multiples, at an even one, too strong, too slow
        assert!(!is_keying_sideband(&track(600.0, 8.0), &own, 45.0));
        assert!(!is_keying_sideband(
            &track(670.0 + 4.0 * 18.75, 8.0),
            &own,
            45.0
        ));
        assert!(!is_keying_sideband(&track(577.0, 25.0), &own, 45.0));
        assert!(!is_keying_sideband(&track(577.0, 8.0), &own, 25.0));
        assert!(!is_keying_sideband(&track(577.0, 8.0), &own, f64::NAN));
    }

    #[test]
    fn the_track_limit_is_32_in_multi_and_16_elsewhere() {
        assert_eq!(
            engine_with(Mode::Multi { max_channels: 8 })
                .detector
                .max_tracks(),
            32
        );
        assert_eq!(
            engine_with(Mode::Fixed { freq_hz: 600.0 })
                .detector
                .max_tracks(),
            16
        );
        let single = Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        };
        assert_eq!(engine_with(single.clone()).detector.max_tracks(), 16);
        // the limit follows a mode change in both directions
        let mut e = engine_with(Mode::Fixed { freq_hz: 600.0 });
        let mut ev = Vec::new();
        e.set_mode(Mode::Multi { max_channels: 4 }, &mut ev);
        assert_eq!(e.detector.max_tracks(), 32);
        e.set_mode(single, &mut ev);
        assert_eq!(e.detector.max_tracks(), 16);
    }

    #[test]
    fn afc_capture_default_follows_the_mode() {
        assert!(!engine_with(Mode::Fixed { freq_hz: 600.0 }).afc_capture());
        let single = Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        };
        assert!(engine_with(single).afc_capture());
        // its channels open at the tone of a track (T67.66)
        assert!(!engine_with(Mode::Multi { max_channels: 4 }).afc_capture());
        // an explicit override wins in both directions
        let mut e = engine_with(Mode::Fixed { freq_hz: 600.0 });
        e.set_afc_capture(true);
        assert!(e.afc_capture());
        let mut e = engine_with(Mode::Multi { max_channels: 4 });
        e.set_afc_capture(true);
        assert!(e.afc_capture());
        let mut e = engine_with(Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        });
        e.set_afc_capture(false);
        assert!(!e.afc_capture());
    }

    #[test]
    fn the_prosign_rule_is_off_by_default_and_can_be_set_and_cleared() {
        use cw_core::decoder::ProsignFallback;
        let mut e = engine_with(Mode::Fixed { freq_hz: 600.0 });
        assert_eq!(e.prosign_rule(), None);
        let rule = ProsignRule {
            min_conf: 0.9,
            fallback: ProsignFallback::Alternative,
        };
        e.set_prosign_rule(Some(rule));
        assert_eq!(e.prosign_rule(), Some(rule));
        e.set_prosign_rule(None);
        assert_eq!(e.prosign_rule(), None);
    }

    #[test]
    fn clear_forgets_the_cq_station_of_the_zone_check() {
        // L8-a15: the open channel keeps its checker, only its CQ station goes
        let table = std::sync::Arc::new(
            cw_lang::cty::CtyTable::parse(
                "Poland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP;\nGermany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL;\n",
            )
            .unwrap(),
        );
        let mut e = engine_with(Mode::Multi { max_channels: 2 });
        let mut ev = Vec::new();
        e.open(600.0, None, None, &mut ev);
        e.channels[0].zone = Some(ZoneChecker::new(table));
        let warnings = |e: &mut Engine, t: f64, text: &str| {
            e.channels[0]
                .zone
                .as_mut()
                .map_or(0, |z| z.check(text, t).len())
        };
        assert_eq!(warnings(&mut e, 0.0, "CQ TEST SP9ABC"), 0);
        assert_eq!(warnings(&mut e, 3.0, "DL1XYZ 5NN 14"), 1, "SP9ABC sends 14");
        e.forget_zone_stations();
        assert_eq!(warnings(&mut e, 10.0, "DL1XYZ 5NN 14"), 0, "no CQ station");
        assert_eq!(e.channels().len(), 1, "the channel stays open");
    }

    #[test]
    fn channel_ids_saturate_instead_of_wrapping() {
        let mut e = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Multi { max_channels: 2 },
            decoder: DecoderKind::Classic,
            afc: false,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap();
        e.next_id = u32::MAX - 1;
        let mut ev = Vec::new();
        e.open(600.0, None, None, &mut ev);
        assert_eq!(e.channels()[0].channel, u32::MAX - 1);
        e.open(700.0, None, None, &mut ev);
        // the counter is exhausted: no wrap to 0, no duplicate id
        assert_eq!(e.channels().len(), 1);
        assert_eq!(e.next_id, u32::MAX);
    }

    #[test]
    fn sanitiser_counts_and_clamps() {
        let mut e = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Classic,
            afc: false,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap();
        let mut ev = Vec::new();
        e.push_audio(
            &[f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30, 0.5, -9.0],
            &mut ev,
        );
        assert_eq!(e.bad_samples(), 5);
        assert!(e.debug_buffer_bytes() > 0);
    }
    /// FUNC7.8: a channel whose model failed writes nothing more; the window is told, once.
    #[test]
    fn a_decoder_that_stopped_is_told_once() {
        struct Broken(bool);
        impl ChannelDecoder for Broken {
            fn push_frame(&mut self, _: u64, _: &FeatFrame, _: &mut Vec<DecodedChar>) {}
            fn flush(&mut self, _: &mut Vec<DecodedChar>) {}
            fn wpm(&self) -> Option<f32> {
                None
            }
            fn take_error(&mut self) -> Option<String> {
                std::mem::take(&mut self.0).then(|| "the model failed".into())
            }
        }
        let mut e = Engine::new(EngineConfig {
            sample_rate: 8000,
            rtty: None,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Classic,
            afc: false,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap();
        let mut ev = Vec::new();
        e.push_audio(&[0.0; 8000], &mut ev);
        assert!(!ev
            .iter()
            .any(|x| matches!(x, EngineEvent::DecoderStopped(_))));
        for _ in 0..2 {
            e.channels[0].decoder = Box::new(Broken(true)); // the second one: another channel of the same model
            e.push_audio(&[0.0; 8000], &mut ev);
        }
        let told: Vec<_> = ev
            .iter()
            .filter(|x| matches!(x, EngineEvent::DecoderStopped(m) if m == "the model failed"))
            .collect();
        assert_eq!(told.len(), 1);
    }

    /// A decoder that only hands out given transmissions.
    struct FakeTx(Vec<Transmission>);

    impl ChannelDecoder for FakeTx {
        fn push_frame(&mut self, _: u64, _: &FeatFrame, _: &mut Vec<DecodedChar>) {}
        fn flush(&mut self, _: &mut Vec<DecodedChar>) {}
        fn wpm(&self) -> Option<f32> {
            None
        }
        fn take_transmissions(&mut self, out: &mut Vec<Transmission>) {
            out.append(&mut self.0);
        }
    }

    /// A decoder that only hands out given revisions and a settled time.
    struct FakeRolling {
        revs: Vec<Revision>,
        settled: Option<f64>,
    }

    impl ChannelDecoder for FakeRolling {
        fn push_frame(&mut self, _: u64, _: &FeatFrame, _: &mut Vec<DecodedChar>) {}
        fn flush(&mut self, _: &mut Vec<DecodedChar>) {}
        fn wpm(&self) -> Option<f32> {
            None
        }
        fn take_revisions(&mut self, out: &mut Vec<Revision>) {
            out.append(&mut self.revs);
        }
        fn take_settled(&mut self) -> Option<f64> {
            self.settled.take()
        }
    }

    fn rev(t_start: f64, t_end: f64) -> Revision {
        Revision {
            t_start,
            t_end,
            raw: "AB".into(),
            ctx: "AC".into(),
            alternatives: Vec::new(),
            raw_tokens: Vec::new(),
            ctx_tokens: Vec::new(),
            ctx_times: Vec::new(),
            second: false,
            apart: false,
        }
    }

    /// The characters and the revisions of a channel with a second opinion whose text is cut at every `|`: every part is `raw` and becomes `ctx`.
    /// The revision of a part comes `late` characters after its end.
    fn revised_parts(raw: &str, ctx: &str, late: usize) -> (Vec<DecodedChar>, Vec<EngineEvent>) {
        struct Parts(Vec<DecodedChar>, Vec<(usize, Revision)>, usize);
        impl ChannelDecoder for Parts {
            fn push_frame(&mut self, _: u64, _: &FeatFrame, out: &mut Vec<DecodedChar>) {
                out.extend(self.0.get(self.2).cloned());
                self.2 += 1;
            }
            fn flush(&mut self, _: &mut Vec<DecodedChar>) {}
            fn wpm(&self) -> Option<f32> {
                None
            }
            fn take_revisions(&mut self, out: &mut Vec<Revision>) {
                let at = self.2;
                let (now, later) = std::mem::take(&mut self.1)
                    .into_iter()
                    .partition(|r| r.0 <= at);
                self.1 = later;
                let now: Vec<(usize, Revision)> = now;
                out.extend(now.into_iter().map(|r| r.1));
            }
        }
        // `encode` leaves the spaces at the ends out; here they count
        let token = |c: char| match c {
            ' ' => SPACE,
            c => cw_core::token::encode(&c.to_string()).unwrap()[0],
        };
        let tokens = |t: &str| t.chars().map(token).collect::<Vec<u8>>();
        let (mut chars, mut revs) = (Vec::new(), Vec::new());
        for (raw, ctx) in raw.split('|').zip(ctx.split('|')) {
            let from = chars.len() as f64;
            for t in tokens(raw) {
                chars.push(DecodedChar::new(t, chars.len() as f64 * 0.2, 0.6));
            }
            let revision = Revision {
                raw: raw.into(),
                ctx: ctx.into(),
                raw_tokens: tokens(raw),
                ctx_tokens: tokens(ctx),
                alternatives: vec![raw.into()],
                second: true,
                ..rev(from * 0.2, (chars.len() as f64 - 1.0) * 0.2)
            };
            revs.push((chars.len() + late, revision));
        }
        let mut e = Engine::new(EngineConfig {
            sample_rate: 8000,
            rtty: None,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Classic,
            afc: false,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap();
        let mut ev = Vec::new();
        e.push_audio(&[0.0; 800], &mut ev);
        ev.clear();
        let c = &mut e.channels[0];
        c.decoder = Box::new(Parts(chars, revs, 0));
        c.runs = Some(RunLog::default());
        c.run_filter = RunFilter::spaces_at_once();
        e.push_audio(&[0.0; 8000], &mut ev);
        let shown = ev.iter().filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        });
        (shown.collect(), ev)
    }

    /// The program (`cw-app`, revision.rs) and the page (`tools/web/test-transcript-marks.mjs`) show the same cases: what they get is in the file.
    #[test]
    fn the_correction_of_a_part_that_begins_in_a_run_of_t_has_its_place_in_the_text() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/run-of-t.json")).unwrap();
        let cases = file["cases"].as_array().unwrap();
        assert!(cases.len() >= 9);
        for c in cases {
            let of = |key: &str| c[key].as_str().unwrap();
            for late in [0, 1, 3, 20] {
                let (chars, ev) = revised_parts(of("raw"), of("ctx"), late);
                let ms = |s: f64| (s * 1000.0).round() as i64;
                let shown = chars
                    .iter()
                    .map(|c| serde_json::json!([decode(&[c.token]), ms(c.time_s)]));
                let shown: Vec<serde_json::Value> = shown.collect();
                assert_eq!(serde_json::json!(shown), c["chars"], "{} {late}", c["raw"]);
                let own: Vec<u8> = chars.iter().map(|c| c.token).collect();
                assert_eq!(decode(&own), of("first"));
                // every revision finds its raw text, also when all is there; the characters of no part keep their place
                let (mut now, mut from, mut told) = (Vec::new(), 0, Vec::new());
                for e in &ev {
                    let EngineEvent::Revision {
                        t_start,
                        t_end,
                        raw,
                        ctx,
                        raw_tokens,
                        ctx_tokens,
                        ..
                    } = e
                    else {
                        continue;
                    };
                    told.push(serde_json::json!({"t_start": ms(*t_start), "t_end": ms(*t_end), "raw": raw, "ctx": ctx}));
                    let at = cw_lang::revised::stretch(&chars, *t_start, *t_end);
                    assert_eq!(&own[at.clone()], raw_tokens, "{} {late}", c["raw"]);
                    now.extend(&own[from..at.start]);
                    now.extend(ctx_tokens);
                    from = at.end;
                }
                assert_eq!(
                    serde_json::json!(told),
                    c["revisions"],
                    "{} {late}",
                    c["raw"]
                );
                assert_eq!(decode(&now), of("last"), "{} {late}", c["raw"]);
            }
        }
    }

    #[test]
    fn a_revision_of_which_the_filter_leaves_nothing_is_not_reported() {
        let tokens = |t: &str| cw_core::token::encode(t).unwrap();
        let (mut f, mut log) = (RunFilter::spaces_at_once(), RunLog::default());
        for (i, t) in tokens("TTTTTT TT").into_iter().enumerate() {
            f.push(DecodedChar::new(t, 0.2 * i as f64, 0.6), &mut Vec::new());
            log.note(0.2 * i as f64, &f);
        }
        // the context puts a space before a text after two seconds; the filter has reported that space
        let spaced = [vec![SPACE], tokens("K1ABC")].concat();
        let of = |ctx: &[u8], second: bool, log: Option<&RunLog>| {
            let revision = Revision {
                raw: "K1ABC".into(),
                ctx: decode(ctx),
                raw_tokens: tokens("K1ABC"),
                ctx_tokens: ctx.to_vec(),
                second,
                ..rev(3.6, 4.4)
            };
            revision_event(revision, 0, 0.0, log).is_some()
        };
        assert!(!of(&spaced, false, Some(&log)));
        // letters that the second opinion has judged, a text that nobody has changed, and one with a change are told
        assert!(of(&spaced, true, Some(&log)));
        assert!(of(&tokens("K1ABC"), false, Some(&log)));
        assert!(of(&tokens("K1ABD"), false, Some(&log)));
        // without a second opinion everything is as it was
        assert!(of(&spaced, false, None));
    }

    #[test]
    fn a_revision_older_than_the_horizon_is_dropped_counted_and_reported_in_the_next_settled() {
        // the channel started at stream second 100; the revisions begin at 102, 110 and 90 s
        // (channel time 2, 10 and -10) and it is now stream second 114
        let mut d = FakeRolling {
            revs: vec![rev(2.0, 9.0), rev(10.0, 12.0), rev(-10.0, -1.0)],
            settled: Some(12.0),
        };
        let (mut late, mut ev) = (LateCount::default(), Vec::new());
        push_rolling(&mut d, 4, 100.0, 114.0, &mut late, None, &mut ev);
        // 114 - 102 = 12.0 s is still allowed, 114 - 90 = 24 s is not
        assert_eq!(ev.len(), 3, "{ev:?}");
        assert!(matches!(&ev[0], EngineEvent::Revision { t_start, .. } if *t_start == 102.0));
        assert!(matches!(&ev[1], EngineEvent::Revision { t_start, .. } if *t_start == 110.0));
        match &ev[2] {
            EngineEvent::Settled { channel, t, late } => {
                assert_eq!((*channel, *late), (4, 1));
                assert!((t - 112.0).abs() < 1e-9);
            }
            e => panic!("{e:?}"),
        }
        assert_eq!((late.total, late.since_settled), (1, 0));
        // a revision just over the limit
        let mut d = FakeRolling {
            revs: vec![rev(2.0, 9.0)],
            settled: None,
        };
        let mut ev = Vec::new();
        push_rolling(&mut d, 4, 100.0, 114.001, &mut late, None, &mut ev);
        assert!(ev.is_empty(), "no Settled without a new settled time");
        assert_eq!((late.total, late.since_settled), (2, 1));
        // the count goes out with the next Settled, once
        let mut d = FakeRolling {
            revs: Vec::new(),
            settled: Some(13.0),
        };
        push_rolling(&mut d, 4, 100.0, 114.5, &mut late, None, &mut ev);
        assert!(matches!(&ev[0], EngineEvent::Settled { late: 1, .. }));
        assert_eq!((late.total, late.since_settled), (2, 0));
    }

    #[test]
    fn without_the_option_a_decoder_that_settles_is_not_asked() {
        let mut d = FakeRolling {
            revs: vec![rev(-50.0, -40.0)],
            settled: Some(1.0),
        };
        let mut ev = Vec::new();
        push_revisions(&mut d, 1, 100.0, None, &mut ev);
        assert_eq!(ev.len(), 1, "an old revision is reported as before");
        assert_eq!(d.settled, Some(1.0));
    }

    #[test]
    fn zone_warnings_come_from_every_transmission_with_stream_times() {
        let table = Arc::new(
            CtyTable::parse(
                "Poland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP;\nGermany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL;\n",
            )
            .unwrap(),
        );
        let tx = |t: f64, s: &str| Transmission {
            t_start: t,
            t_end: t + 1.0,
            text: s.into(),
        };
        // unchanged transmissions (no revision) count too: the CQ call comes from one of them
        let mut d = FakeTx(vec![
            tx(0.0, "CQ TEST SP9ABC"),
            tx(3.0, "DL1XYZ 5NN 14"),
            tx(5.0, "TU 5NN 14"),
        ]);
        let mut zone = Some(ZoneChecker::new(table));
        let mut ev = Vec::new();
        push_zone_warnings(&mut d, &mut zone, 7, 100.0, &mut ev);
        assert_eq!(ev.len(), 1, "{ev:?}");
        match &ev[0] {
            EngineEvent::ZoneWarnings {
                channel,
                t_start,
                text,
                warnings,
                ..
            } => {
                assert_eq!((*channel, text.as_str()), (7, "DL1XYZ 5NN 14"));
                assert!((t_start - 103.0).abs() < 1e-9);
                assert_eq!(
                    (warnings[0].call.as_str(), warnings[0].zone),
                    ("SP9ABC", 14)
                );
            }
            e => panic!("{e:?}"),
        }
        // without a checker nothing is taken or reported
        let mut d = FakeTx(vec![tx(0.0, "CQ TEST SP9ABC")]);
        let mut ev = Vec::new();
        push_zone_warnings(&mut d, &mut None, 7, 0.0, &mut ev);
        assert!(ev.is_empty() && d.0.len() == 1);
    }

    #[test]
    fn the_zone_check_runs_only_for_a_contest_profile_with_a_cq_zone() {
        let c = |e| ContextProfile::Contest { exchange: e };
        assert!(zone_check_wanted(&c(cw_lang::ExchangeFormat::RstZone)));
        assert!(!zone_check_wanted(&c(cw_lang::ExchangeFormat::RstSerial)));
        assert!(!zone_check_wanted(&ContextProfile::General));
    }

    #[test]
    fn mode_model_follows_the_profile_and_sits_next_to_lm() {
        assert_eq!(
            LmMode::of_profile(&ContextProfile::General),
            LmMode::Ragchew
        );
        assert_eq!(
            LmMode::of_profile(&ContextProfile::Dx { dx_call: None }),
            LmMode::Dx
        );
        let contest = ContextProfile::Contest {
            exchange: cw_lang::ExchangeFormat::RstZone,
        };
        assert_eq!(LmMode::of_profile(&contest), LmMode::Contest);
        let names = [LmMode::Contest, LmMode::Ragchew, LmMode::Dx].map(LmMode::file_name);
        assert_eq!(
            names,
            ["lm-contest-v1.json", "lm-ragchew-v1.json", "lm-dx-v1.json"]
        );
        let mut c = ContextConfig {
            lm_path: PathBuf::from("models/lm-v1.json"),
            scp_path: None,
            active_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: contest,
            cty_path: None,
            length_bonus: 0.0,
            beam: 16,
            n_best: 3,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        // off: the file of `--lm`, as before
        assert_eq!(effective_lm_path(&c), PathBuf::from("models/lm-v1.json"));
        c.lm_mode = true;
        assert_eq!(
            effective_lm_path(&c),
            PathBuf::from("models/lm-contest-v1.json")
        );
        c.profile = ContextProfile::General;
        assert_eq!(
            effective_lm_path(&c),
            PathBuf::from("models/lm-ragchew-v1.json")
        );
    }

    #[test]
    fn the_rolling_configuration_has_the_tuned_values_and_validates() {
        let base = ContextConfig {
            lm_path: PathBuf::from("models/lm-v1.json"),
            scp_path: Some(PathBuf::from("x.scp")),
            active_path: None,
            lm_weight: 0.1,
            call_bonus: 7.0,
            profile: ContextProfile::General,
            cty_path: None,
            length_bonus: 1.0,
            beam: 16,
            n_best: 2,
            lm_mode: true,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        let c = rolling_context(
            base.clone(),
            PathBuf::from("models").join(ROLLING_LM_FILE),
            Some(PathBuf::from(ROLLING_WORDS_FILE)),
            Some(PathBuf::from(ROLLING_ABBREV_FILE)),
        );
        assert!(c.rolling && !c.lm_mode);
        assert_eq!(c.lm_path, PathBuf::from("models/lm-ragchew-open-v2.json"));
        assert_eq!((c.lm_weight, c.call_bonus), (0.2, 4.0));
        assert_eq!(
            (c.word_bonus, c.word_letter_bonus, c.length_bonus),
            (0.25, 0.0, 0.3)
        );
        assert_eq!((c.beam, c.n_best), (32, 3));
        assert_eq!(c.scp_path, base.scp_path);
        assert!(c.words_wanted());
        c.validate().unwrap();
        assert_eq!(c.second, None);
        // the second opinion of the base stays, and it knows conversations
        let mut two = base.clone();
        two.second = Some(SecondOpinion {
            lm_path: PathBuf::from("models").join(SECOND_LM_FILE),
            at_once: 2,
            talk: false,
            in_parts: true,
            later_sound: true,
            one_station: true,
            foreign: None,
        });
        let second = rolling_context(two, PathBuf::from("m.json"), None, None).second;
        let second = second.unwrap();
        assert!(second.talk && second.in_parts && second.one_station && second.at_once == 2);
        assert_eq!(second.lm_path, PathBuf::from("models/lm-v1.json"));
        // no word list: no bonus and no lists at all, the rest as before
        let n = rolling_context(
            base,
            PathBuf::from("m.json"),
            None,
            Some(PathBuf::from(ROLLING_ABBREV_FILE)),
        );
        assert!(n.rolling && n.words_path.is_none() && n.abbrev_path.is_none());
        assert_eq!(n.word_bonus, 0.0);
        assert!(!n.words_wanted());
        n.validate().unwrap();
    }

    /// T67.70 d: the memory of the context counts against the callsigns that are expected, the marks know all of them.
    #[test]
    fn the_memory_counts_against_the_expected_callsigns_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let list = ActiveCalls::from_bytes(b"* 0\nK1ABC 3\n").unwrap();
        let book = CallBook::from_calls(["DL1XYZ".to_string()]).joined(&list);
        let context = ContextConfig {
            memory: true,
            ..crate::rtty_context::rtty_context(
                root.join("models/lm-v1.json"),
                None,
                ContextProfile::General,
            )
        };
        let cfg = EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Neural {
                model_dir: root.join("testdata/model-tiny"),
            },
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: Some(context.clone()),
        };
        let model = Model::load(&root.join("testdata/model-tiny")).unwrap();
        let lm = NgramModel::load(&context.lm_path).unwrap();
        let parts = EngineParts {
            model: Some(Arc::new(model)),
            scorer: Some(scorer_from_parts(&context, lm, Some(&book)).unwrap()),
            book: Some(Arc::new(book)),
            ..EngineParts::default()
        };
        let e = Engine::with_parts(cfg, parts).unwrap();
        let memory = e.memory_book.unwrap();
        assert!(memory.contains("K1ABC") && !memory.contains("DL1XYZ"));
    }

    /// T67.84: a revision whose raw text has a pause after which a row begins is told in parts, and the final text is filled from the whole.
    #[test]
    fn a_revision_over_the_beginning_of_a_row_is_told_in_parts() {
        /// One character a frame; after them the revisions, then the text is judged up to 10 s.
        struct Told(VecDeque<DecodedChar>, Vec<Revision>, Option<JudgedTo>);
        impl ChannelDecoder for Told {
            fn push_frame(&mut self, _: u64, _: &FeatFrame, out: &mut Vec<DecodedChar>) {
                out.extend(self.0.pop_front());
            }
            fn flush(&mut self, _: &mut Vec<DecodedChar>) {}
            fn wpm(&self) -> Option<f32> {
                None
            }
            fn take_revisions(&mut self, out: &mut Vec<Revision>) {
                if self.0.is_empty() {
                    out.append(&mut self.1);
                }
            }
            fn take_judged(&mut self) -> Option<JudgedTo> {
                (self.0.is_empty() && self.1.is_empty()).then(|| self.2.take())?
            }
        }
        let t = |s: &str| cw_core::token::encode(s).unwrap();
        // "K" at 1 s, "0K2" from 4.6 s, with the space of the network between them
        let chars = |gap: f64| -> VecDeque<DecodedChar> {
            let k = t("K0K2");
            let of = |token, time| DecodedChar::new(token, time, 0.6);
            VecDeque::from([
                of(k[0], 1.0),
                of(SPACE, 1.2),
                of(k[1], 1.0 + gap),
                of(k[2], 1.2 + gap),
                of(k[3], 1.4 + gap),
            ])
        };
        let run = |gap: f64, second: bool, ctx: &str, divided: bool| {
            let tokens = |s: &str| -> Vec<u8> {
                let token = |c: char| match c {
                    ' ' => SPACE,
                    c => t(&c.to_string())[0],
                };
                s.chars().map(token).collect()
            };
            let revision = Revision {
                raw: "K 0K2".into(),
                ctx: ctx.into(),
                raw_tokens: tokens("K 0K2"),
                ctx_tokens: tokens(ctx),
                alternatives: vec!["K 0K2".into()],
                second,
                apart: true,
                ..rev(1.0, 1.4 + gap)
            };
            let mut e = Engine::new(EngineConfig {
                sample_rate: 8000,
                rtty: None,
                mode: Mode::Fixed { freq_hz: 600.0 },
                decoder: DecoderKind::Classic,
                afc: false,
                emit_spectrum: false,
                capture_features: false,
                context: None,
            })
            .unwrap();
            let mut ev = Vec::new();
            e.push_audio(&[0.0; 800], &mut ev);
            ev.clear();
            e.finals = Some(FinalTexts::new(None));
            e.row_parts = divided.then(|| RowParts::new(Stamp::AfterEnd));
            let judged = JudgedTo {
                upto_s: 10.0,
                over_s: Vec::new(),
            };
            let c = &mut e.channels[0];
            c.decoder = Box::new(Told(chars(gap), vec![revision], Some(judged)));
            c.second = true;
            e.push_audio(&[0.0; 8000], &mut ev);
            assert!(e.debug_buffer_bytes() > 0);
            ev
        };
        let told = |ev: &[EngineEvent]| -> Vec<String> {
            let one = |e: &EngineEvent| match e {
                EngineEvent::Revision {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    ctx_tokens,
                    alternatives,
                    second,
                    apart,
                    ..
                } => {
                    assert_eq!(decode(ctx_tokens).trim(), ctx.trim());
                    let marks = [*second, *apart, !alternatives.is_empty()].map(u8::from);
                    Some(format!("{t_start:.1}-{t_end:.1} {raw}>{ctx} {marks:?}"))
                }
                _ => None,
            };
            ev.iter().filter_map(one).collect()
        };
        let finals = |ev: &[EngineEvent]| -> Vec<String> {
            let is_final = |e: &&EngineEvent| matches!(e, EngineEvent::FinalText { .. });
            let all = ev.iter().filter(is_final);
            all.map(|e| format!("{e:?}")).collect()
        };
        let (parts, whole) = (
            run(3.6, true, "K 0K2", true),
            run(3.6, true, "K 0K2", false),
        );
        assert_eq!(told(&whole), ["1.0-5.0 K 0K2>K 0K2 [1, 1, 1]"]);
        assert_eq!(
            told(&parts),
            ["1.0-1.0 K>K [1, 1, 0]", "4.6-5.0 0K2>0K2 [1, 0, 0]"]
        );
        assert_eq!(finals(&parts), finals(&whole));
        assert!(parts
            .iter()
            .any(|e| matches!(e, EngineEvent::FinalText { chars, .. } if !chars.is_empty())));
        // the parts stand where the whole stood, before the final text
        assert!(matches!(
            parts.iter().rev().nth(1),
            Some(EngineEvent::Revision { .. })
        ));
        // a word that goes over the border takes no sign with it, and a part of a revision of the context that changes nothing is not told
        assert_eq!(
            told(&run(3.6, true, "OK2", true)),
            ["1.0-1.0 K> [0, 1, 0]", "4.6-5.0 0K2>OK2 [1, 0, 0]"]
        );
        assert_eq!(
            told(&run(3.6, false, "K OK2", true)),
            ["4.6-5.0 0K2>OK2 [0, 0, 0]"]
        );
        // no row inside (a pause of 2 s): as it is
        assert_eq!(
            told(&run(2.0, true, "K 0K2", true)),
            told(&run(2.0, true, "K 0K2", false))
        );
        assert_eq!(told(&run(2.0, true, "K 0K2", true)).len(), 1);
    }
}
