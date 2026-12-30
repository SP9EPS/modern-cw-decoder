//! Decoding of the tracks of an IQ file: the tracks become transmissions with text, time and frequency (T20.7,
//! SPEC §12.9). Every track is converted to audio ([`Ddc`]) and decoded by its own engine in
//! `Fixed` mode, without context unless [`DecodeOptions::context`] is given (T38.3); the file
//! is read once, in blocks.

use crate::ddc::{check_decoding_rate, Ddc};
use crate::detect::MATCH_HZ;
use crate::error::IqError;
use crate::iqfile::IqReader;
use crate::progress::{Flow, Phase, Progress};
use crate::scan::TrackLine;
use crate::stats::{gaps_overlapping, normalization_gain, normalization_level, Gap};
use crate::trackdec::{
    AfcRange, TrackContext, TrackDecoder, TrackRevision, TRACK_PITCH_HZ, TRACK_WIDTH_HZ,
};
use cw_core::decoder::{ChannelMemory, DecodedChar};
use cw_core::score::{callsign_shaped, normalize_for_scoring};
use cw_core::token::{decode, token_str, SPACE};
use cw_decode::context::MEMORY_WINDOW_S;
use cw_decode::Model;
use cw_engine::annotation::transmissions_of;
use cw_engine::{ContextConfig, ContextProfile};
use cw_lang::revised::{kept_letters, takes_all, WordBorders};
use cw_lang::words::{mask_low_confidence, masked_call_ok, CALL_MIN_CONF};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{Read, Seek};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Tracks with fewer hits are not decoded.
pub const MIN_HITS: u32 = 8;
/// A track is decoded from this long before its first hit, seconds.
pub const WINDOW_BEFORE_S: f64 = 5.0;
/// A track is decoded until this long after its last hit, seconds.
pub const WINDOW_AFTER_S: f64 = 3.0;
/// A transmission that starts or ends within this many seconds of the file's edge is marked cut.
pub const CUT_EDGE_S: f64 = 1.0;
/// Two transmissions this close in frequency (Hz) may be duplicates.
pub const DUP_MAX_HZ: f64 = 150.0;
/// Fraction of the shorter transmission that must overlap in time to be a duplicate.
pub const DUP_MIN_OVERLAP: f64 = 0.5;
/// A transmission is marked as cut by a recording gap when a gap overlaps its time span widened by
/// this many seconds before and after (T20.18). This margin is the choice of T20.18, not of the
/// plan: the decoder needs a moment to settle after a hole, and `t_start`/`t_end` are only as exact
/// as the decoder's stamps.
pub const GAP_MARGIN_S: f64 = 0.5;
/// Seconds of the file read per block.
const BLOCK_S: f64 = 2.0;
/// Beam width of the acoustic n-best list of `--nbest-out` (P2; fixed by the reading rule before the measurement).
pub const NBEST_BEAM: usize = 64;
/// Hypotheses of the acoustic n-best list of `--nbest-out` (P2).
pub const NBEST_N: usize = 50;

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero_f64(x: &f64) -> bool {
    *x == 0.0
}

impl TxHeader {
    /// The key of the source file: `file_id`, or the bare `file` name in results of before
    /// T20.26 (where two files of one name cannot be told apart).
    pub fn key(&self) -> &str {
        self.file_id.as_deref().unwrap_or(&self.file)
    }
}

/// Header line of a `*.tx.jsonl` file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxHeader {
    /// Always `header`.
    pub ev: String,
    /// Layout version.
    pub version: u32,
    /// Always `tx`.
    pub kind: String,
    /// Source file name (no directory).
    pub file: String,
    /// Unique identifier of the source file, copied from the tracks file
    /// ([`crate::scan::TracksHeader::file_id`]); absent for results of before T20.26.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    /// Frames per second of the source.
    pub sample_rate: u32,
    /// Centre frequency, Hz.
    pub center_hz: Option<f64>,
    /// UTC of the first frame, Unix seconds.
    pub start_unix: Option<f64>,
    /// Frames of data.
    pub frames: u64,
    /// FFT length of the scan that made the tracks.
    pub fft: usize,
    /// Hop of the scan, frames.
    pub hop: usize,
    /// Name of the model directory.
    pub model: String,
    /// Commit of the tools (given by the caller).
    pub commit: Option<String>,
    /// The context the transmissions were decoded with; absent when there was none (T38.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<TxContext>,
    /// The copies are told by the strength of their tracks ([`CopyOrder::Track`]); written only then (T70.4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copies_by_track: bool,
    /// The gate of the detector that found the tracks, dB, copied from the tracks file; absent = 12 dB, as before T70.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_db: Option<f64>,
    /// How far the AFC of a track might go, Hz ([`AfcRange`]); absent = without a limit, as before T70.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afc_range_hz: Option<f64>,
}

/// The context of a `*.tx.jsonl` file (T38.3), as given on the command line. The file names are
/// written as given.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxContext {
    /// Profile, as the interface names it (`general`, `contest (zone)`, `DX (CALL)`, ...).
    pub profile: String,
    /// Expedition callsign of the DX profile, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dx_call: Option<String>,
    /// Language model file.
    pub lm: String,
    /// Callsign book file, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scp: Option<String>,
    /// Country file, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cty: Option<String>,
    /// Weight of the language model.
    pub lm_weight: f32,
    /// Bonus for a known callsign.
    pub call_bonus: f32,
    /// Transmissions of the file whose text the context changed.
    #[serde(default)]
    pub revised: usize,
    /// Revisions of the context that no transmission took (they reach over the border of a
    /// transmission, or no transmission is left where they were made).
    #[serde(default)]
    pub revisions_unmatched: usize,
    /// Log-score per token of the revision search (0 = off). Files written before T38.4 have
    /// none: 0.
    #[serde(default)]
    pub length_bonus: f32,
    /// Beam width of the revision search. Files written before T38.4 have 16.
    #[serde(default = "default_beam")]
    pub beam: usize,
    /// Hypotheses kept by the revision search. Files written before T38.4 have 3.
    #[serde(default = "default_n_best")]
    pub n_best: usize,
    /// Language model of the profile's traffic (T38.4, stage 3): the mode model next to `lm`.
    /// Files written before it have `false`.
    #[serde(default)]
    pub lm_mode: bool,
    /// Memory of the channel (T38.4, stage 4): the tracks of one frequency that follow each other
    /// within [`MEMORY_WINDOW_S`] are decoded in turn and the memory passes from one to the next
    /// (see [`memory_chains`]). Files written before it have `false`.
    /// Written only when it is on, so that results without the memory are the same bytes as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub memory: bool,
    /// The second opinion (T67.7): what the network heard badly was read again; the file of the character model it reads with.
    /// Written only when it is on, so that results without it are the same bytes as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_lm: Option<String>,
    /// It read the transmissions in parts (T67.29; `cw_engine::SecondOpinion::in_parts`). Written only when it is on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub second_parts: bool,
    /// The list of callsigns of ordinary traffic (T67.68), when the profile uses it. Written only then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_calls: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_beam() -> usize {
    cw_engine::DEFAULT_BEAM
}

fn default_n_best() -> usize {
    cw_engine::DEFAULT_N_BEST
}

impl TxContext {
    /// Whether `other` was made with the same context settings (the counters are not compared).
    pub fn same_setup(&self, other: &TxContext) -> bool {
        TxContext {
            revised: 0,
            revisions_unmatched: 0,
            ..self.clone()
        } == TxContext {
            revised: 0,
            revisions_unmatched: 0,
            ..other.clone()
        }
    }

    /// The header record of `c`.
    pub fn from_config(c: &ContextConfig) -> Self {
        let dx_call = match &c.profile {
            ContextProfile::Dx { dx_call } => dx_call.clone(),
            _ => None,
        };
        TxContext {
            profile: c.profile.label(),
            dx_call,
            lm: c.lm_path.display().to_string(),
            scp: c.scp_path.as_ref().map(|p| p.display().to_string()),
            cty: c.cty_path.as_ref().map(|p| p.display().to_string()),
            lm_weight: c.lm_weight,
            call_bonus: c.call_bonus,
            revised: 0,
            revisions_unmatched: 0,
            length_bonus: c.length_bonus,
            beam: c.beam,
            n_best: c.n_best,
            lm_mode: c.lm_mode,
            memory: c.memory,
            second_lm: c.second.as_ref().map(|s| s.lm_path.display().to_string()),
            second_parts: c.second.as_ref().is_some_and(|s| s.in_parts),
            active_calls: (c.active_path.as_ref())
                .filter(|_| c.scp_path.is_some() && cw_engine::active_calls_apply(&c.profile))
                .map(|p| p.display().to_string()),
        }
    }
}

/// One character of a transmission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxChar {
    /// Time, seconds from the first frame of the file.
    pub t: f64,
    /// Text of the character (a space for a word gap).
    pub c: String,
    /// Confidence.
    pub p: f64,
}

/// Reference to another transmission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxRef {
    /// Track.
    pub track: u32,
    /// Number within the track.
    pub seq: u32,
}

/// A transmission (`ev: "tx"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxLine {
    /// Always `tx`.
    pub ev: String,
    /// Track id (from the tracks file).
    pub track: u32,
    /// Number of the transmission within the track.
    pub seq: u32,
    /// Start, seconds from the first frame: the start of the first character minus the margin of
    /// `annotate` ([`transmission_start`]).
    pub t_start: f64,
    /// End, seconds.
    pub t_end: f64,
    /// Start as Unix time, when the file has one.
    pub unix_start: Option<f64>,
    /// Baseband frequency of the track (where the conversion was tuned), Hz.
    pub bb_hz: f64,
    /// Radio frequency `center + bb + (channel frequency − 600)` (nominal, no clock correction).
    pub rf_hz: Option<f64>,
    /// Speed estimate, WPM.
    pub wpm: Option<f64>,
    /// Mean level (`4 · feature 6`), the measure of `bench --suite real:`.
    pub level: Option<f64>,
    /// Peak-to-floor ratio of the track, dB (mean over its hits).
    pub snr_db: f64,
    /// The text: with context, the text after the revision (`text_raw` when there is none).
    pub text: String,
    /// With context only (T38.3): the text the decoder gave before the context. Without a
    /// revision it equals `text`; absent from the file when there was no context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_raw: Option<String>,
    /// Words of `text` with the shape of a callsign (low-confidence characters masked as in
    /// `cw-lang`; with context, the text after the revision).
    pub calls: Vec<String>,
    /// Lowest confidence of a character.
    pub conf_min: f64,
    /// Mean confidence.
    pub conf_mean: f64,
    /// Starts within [`CUT_EDGE_S`] of the start of the file.
    pub cut_start: bool,
    /// Ends within [`CUT_EDGE_S`] of the end of the file.
    pub cut_end: bool,
    /// The stronger transmission of another track that this one repeats (a side band or a
    /// neighbour's leakage); nothing is removed.
    pub dup_of: Option<TxRef>,
    /// Recording gaps (SPEC §12.8: runs of exact zeros) overlapping `[t_start − GAP_MARGIN_S,
    /// t_end + GAP_MARGIN_S]`; absent from the file when 0 (T20.18).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub gaps: u32,
    /// Total length of those gaps, seconds (whole gaps); absent when there is none.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub gap_s: f64,
    /// The characters.
    pub chars: Vec<TxChar>,
}

/// Options of [`decode_tracks`]: what is decoded and how. (The options of a file on disk, such as the overwrite flag
/// or the output directories, are `DecodeFileOptions` in `cw-wide`.)
#[derive(Clone, Debug, Default)]
pub struct DecodeOptions {
    /// Only tracks overlapping this stretch, decoded within it (seconds from the first frame).
    pub from_s: Option<f64>,
    /// See `from_s`.
    pub to_s: Option<f64>,
    /// Only tracks with `snr_db_max` at least this.
    pub min_snr_db: Option<f64>,
    /// Threads for the tracks of a block (the result does not depend on it); 0 is taken as 1.
    pub jobs: usize,
    /// Context of the decoders (T38.3); `None` = decoding without context, the old layout.
    pub context: Option<Arc<TrackContext>>,
    /// Keep the acoustic n-best lists of the transmissions (P2, [`NbestLine`]) in [`TracksDecoded::nbest`]. Needs `context`
    /// (only then the engine has the rows); the transmissions do not change.
    pub nbest: bool,
    /// Keep the events of the engines of the tracks (T43.4a), for [`DecodeRun::take_events`]; only keeps data: the
    /// transmissions do not change.
    pub keep_events: bool,
    /// How far the AFC of a track may go (T70.6).
    pub afc: AfcRange,
}

/// Header line of a `*.nbest.jsonl` file (P2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NbestHeader {
    /// Always `header`.
    pub ev: String,
    /// Layout version.
    pub version: u32,
    /// Always `nbest`.
    pub kind: String,
    /// Source file name (no directory), as in the `.tx.jsonl` header.
    pub file: String,
    /// Key of the source file, as in the `.tx.jsonl` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    /// UTC of the first frame, Unix seconds.
    pub start_unix: Option<f64>,
    /// Name of the model directory.
    pub model: String,
    /// Commit of the tools (given by the caller).
    pub commit: Option<String>,
    /// Beam width of the search ([`NBEST_BEAM`]).
    pub beam: usize,
    /// Hypotheses kept ([`NBEST_N`]).
    pub n_best: usize,
}

/// The acoustic n-best list of one transmission of the engine (P2, `ev: "nbest"`): the
/// callsign-shaped words of the `n_best` best hypotheses of a CTC beam search without language
/// model and without book, on the rows the revision search sees. The engine cuts transmissions after
/// 1.5 s of silence, so these are not the `tx` lines (2 s between characters): they are matched by
/// track and time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NbestLine {
    /// Always `nbest`.
    pub ev: String,
    /// Track id.
    pub track: u32,
    /// Time of the first output frame of the transmission, seconds from the first frame of the file.
    pub t_start: f64,
    /// Time of the last output frame, seconds.
    pub t_end: f64,
    /// Hypotheses the search gave.
    pub hyps: usize,
    /// `log_am` of the best hypothesis.
    pub best_log_am: Option<f32>,
    /// The words with the rank and loss of the first hypothesis that has each.
    pub words: Vec<cw_lang::callposterior::NbestWord>,
}

/// What [`decode_tracks`] gives.
#[derive(Clone, Debug, PartialEq)]
pub struct TracksDecoded {
    /// Transmissions sorted by `(track, seq)`, duplicates marked.
    pub tx: Vec<TxLine>,
    /// Tracks decoded.
    pub decoded: usize,
    /// Tracks left out for fewer than [`MIN_HITS`] hits.
    pub few_hits: usize,
    /// Revisions of the context that no transmission took.
    pub unmatched: usize,
    /// The memory chains.
    pub memory: MemoryChains,
    /// The acoustic n-best lists sorted by `(track, t_start)` (empty without `nbest`).
    pub nbest: Vec<NbestLine>,
}

pub(crate) struct Work {
    pub(crate) id: u32,
    /// Where the conversion is tuned.
    pub(crate) bb_hz: f64,
    /// Where the station is now: the middle of the range of the AFC.
    pub(crate) tone: f64,
    /// Where it goes: `(from this frame, Hz)`, in the order of time.
    pub(crate) moves: VecDeque<(u64, f64)>,
    pub(crate) snr: f64,
    pub(crate) f0: u64,
    pub(crate) f1: u64,
    pub(crate) ddc: Option<Ddc>,
    pub(crate) dec: Option<TrackDecoder>,
    pub(crate) done: Option<Vec<TxLine>>,
    /// The track is taken away from a station that may still send ([`TrackDecoder::cut_sound`] before the decoder is finished).
    pub(crate) cut: bool,
    /// Revisions of this track that no transmission took (see [`revisions_within`]).
    pub(crate) unmatched: usize,
    /// The memory the channel starts with, on this track's time base (T38.4, stage 4).
    pub(crate) memory_in: Option<ChannelMemory>,
    /// The memory the channel leaves when it is finished, on this track's time base (T38.4,
    /// stage 4); `None` without the memory on.
    pub(crate) memory_out: Option<ChannelMemory>,
    /// The acoustic n-best lists of the track (P2), file time.
    pub(crate) nbest: Vec<NbestLine>,
    /// The engine events of the track in file time that the caller has not taken yet (only with `keep_events`).
    pub(crate) pending: Vec<TrackEvent>,
}

pub(crate) struct Ctx<'a> {
    pub(crate) model: &'a Arc<Model>,
    pub(crate) sample_rate: u32,
    pub(crate) gain: f64,
    pub(crate) center_hz: Option<f64>,
    pub(crate) start_unix: Option<f64>,
    pub(crate) duration_s: f64,
    pub(crate) context: Option<&'a TrackContext>,
    /// Whether the decoders keep the acoustic n-best lists (P2).
    pub(crate) nbest: bool,
    /// Whether the decoders keep the events of their engines ([`DecodeOptions::keep_events`]).
    pub(crate) keep_events: bool,
    /// How far the AFC of the decoders may go.
    pub(crate) afc: AfcRange,
}

/// Slack of the comparison of a revision's time with a transmission's.
const REV_EPS: f64 = 1e-9;

/// The time of the first and the last character (spaces left out) a revision covers, or `None`
/// when it covers none. `chars` and `r` are in the same time base. A revision's own span runs on
/// past its last character (the engine ends a transmission after 1.5 s of silence), so the
/// characters are what tells where it belongs.
pub fn revision_span(chars: &[DecodedChar], r: &TrackRevision) -> Option<(f64, f64)> {
    let mut times = chars
        .iter()
        .filter(|c| {
            c.token != SPACE && c.time_s >= r.t_start - REV_EPS && c.time_s <= r.t_end + REV_EPS
        })
        .map(|c| c.time_s);
    let first = times.next()?;
    Some((first, times.next_back().unwrap_or(first)))
}

/// The indices of the revisions (not yet `used`) whose characters (`spans`, see
/// [`revision_span`]) all lie within a transmission spanning `t_start..=t_end` (file time). A
/// revision that reaches outside it belongs to more than this transmission (the tools split at 2 s
/// between characters, the engine at 1.5 s of silence) and is left to nobody: the raw text stays
/// and the revision is counted as not given.
pub fn revisions_within(
    t_start: f64,
    t_end: f64,
    spans: &[Option<(f64, f64)>],
    used: &[bool],
) -> Vec<usize> {
    spans
        .iter()
        .enumerate()
        .filter(|(i, sp)| {
            !used.get(*i).copied().unwrap_or(false)
                && sp.is_some_and(|(a, b)| a >= t_start - REV_EPS && b <= t_end + REV_EPS)
        })
        .map(|(i, _)| i)
        .collect()
}

/// The parts of a text of the second opinion for the transmissions (`spans` = their start and end) that hold characters of the network
/// (`chars`) which it replaces. The engine ends a transmission after 1.5 s without anything from the network, the tools after 2 s
/// between two characters (a space of the network may lie between them), so the text may be of more than one. Every word goes to
/// the transmission whose replaced characters are nearest in time ([`TrackRevision::ctx_times`]); a space that the text begins or
/// ends with goes with its first or last word. A revision of the context, whose characters have no times, and one that no
/// transmission holds stay as they are.
pub fn shared_out(
    rev: &TrackRevision,
    chars: &[DecodedChar],
    spans: &[(f64, f64)],
) -> Vec<TrackRevision> {
    if !rev.second || rev.ctx_times.len() != rev.ctx_tokens.len() {
        return vec![rev.clone()];
    }
    // of every transmission with characters that are replaced: its part, with the times of the first and the last of them
    let mut parts: Vec<(TrackRevision, (f64, f64))> = spans
        .iter()
        .filter_map(|&(a, b)| {
            let part = TrackRevision {
                t_start: rev.t_start.max(a),
                t_end: rev.t_end.min(b),
                raw: rev.raw.clone(),
                second: true,
                ..TrackRevision::default()
            };
            let held = revision_span(chars, &part)?;
            Some((part, held))
        })
        .collect();
    if parts.is_empty() {
        return vec![rev.clone()];
    }
    let tokens: Vec<(u8, f64)> = rev
        .ctx_tokens
        .iter()
        .copied()
        .zip(rev.ctx_times.iter().copied())
        .collect();
    let space = |t: Option<&(u8, f64)>| t.copied().filter(|t| t.0 == SPACE);
    let (mut before, mut after) = (space(tokens.first()), space(tokens.last()));
    let words: Vec<&[(u8, f64)]> = tokens
        .split(|t| t.0 == SPACE)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        // nothing but a space: it still parts what is before from what comes after
        if let (Some((p, _)), Some(t)) = (parts.first_mut(), before.take()) {
            p.ctx_tokens.push(t.0);
            p.ctx_times.push(t.1);
        }
        after = None;
    }
    for (k, word) in words.iter().enumerate() {
        let (from, to) = (word[0].1, word[word.len() - 1].1);
        let middle = (from + to) / 2.0;
        let far = |held: (f64, f64)| (held.0 - middle).max(middle - held.1).max(0.0);
        let near = parts
            .iter_mut()
            .min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
        if let Some((p, _)) = near {
            let first = p.ctx_tokens.is_empty();
            let space = if first {
                before.take()
            } else {
                Some((SPACE, from))
            };
            let end = after.filter(|_| k + 1 == words.len());
            for t in space.iter().chain(*word).chain(&end) {
                p.ctx_tokens.push(t.0);
                p.ctx_times.push(t.1);
            }
        }
    }
    parts
        .into_iter()
        .map(|(mut p, _)| {
            p.ctx = decode(&p.ctx_tokens);
            p
        })
        .collect()
}

/// The characters of a transmission with `revs` applied, as `cw-cli decode` does: the characters
/// inside the time span of a revision are replaced by the tokens of its text with context. The
/// new characters take the mean confidence of the characters they replace (0 when there is none),
/// so a callsign of the revised text is masked like one of the raw text. Those of the second opinion take 1: that
/// decoder has a threshold of its own (SPEC §35), and the network's doubt was the reason to ask it. A revision that only adds spaces
/// leaves its characters as they are ([`kept_letters`]). A space stands where a revision took a
/// whole text away between two letters ([`WordBorders`]). `chars` and `revs` are in the same time base.
pub fn apply_revisions(chars: &[DecodedChar], revs: &[&TrackRevision]) -> Vec<DecodedChar> {
    let inside = |r: &TrackRevision, t: f64| t >= r.t_start - REV_EPS && t <= r.t_end + REV_EPS;
    // (time, order, whether a whole text is gone here, characters): a revision comes before the characters of the same instant
    let mut items: Vec<(f64, u8, bool, Vec<DecodedChar>)> = Vec::new();
    for r in revs {
        let own: Vec<&DecodedChar> = chars.iter().filter(|c| inside(r, c.time_s)).collect();
        let raw: Vec<u8> = own.iter().map(|c| c.token).collect();
        if let Some(kept) = kept_letters(&raw, &r.ctx_tokens).filter(|_| !r.second) {
            // an added space has the time of the character before it
            let mut time_s = r.t_start;
            let of = |k: &Option<usize>| match k {
                Some(i) => {
                    time_s = own[*i].time_s;
                    own[*i].clone()
                }
                None => DecodedChar::new(SPACE, time_s, 1.0),
            };
            let new = kept.iter().map(of).collect();
            items.push((r.t_start, 0, false, new));
            continue;
        }
        let conf: Vec<f32> = own
            .iter()
            .filter(|c| c.token != SPACE)
            .map(|c| c.confidence)
            .collect();
        let mean = if r.second {
            1.0
        } else if conf.is_empty() {
            0.0
        } else {
            conf.iter().sum::<f32>() / conf.len() as f32
        };
        let new = r
            .ctx_tokens
            .iter()
            .map(|&t| DecodedChar::new(t, r.t_start, mean))
            .collect();
        items.push((r.t_start, 0, takes_all(&r.raw, &r.ctx), new));
    }
    for c in chars
        .iter()
        .filter(|c| !revs.iter().any(|r| inside(r, c.time_s)))
    {
        items.push((c.time_s, 1, false, vec![c.clone()]));
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut borders = WordBorders::default();
    let mut out = Vec::with_capacity(chars.len());
    for (_, _, gone, new) in items {
        if gone {
            borders.gone();
        }
        for c in new {
            if borders.missing_before(c.token == SPACE) {
                out.push(DecodedChar::new(SPACE, c.time_s, 1.0));
            }
            out.push(c);
        }
    }
    out
}

fn words_of(chars: &[(&DecodedChar, &str)]) -> Vec<Vec<(String, f32)>> {
    let mut words: Vec<Vec<(String, f32)>> = vec![Vec::new()];
    for (c, text) in chars {
        if c.token == SPACE {
            if !words.last().is_some_and(Vec::is_empty) {
                words.push(Vec::new());
            }
        } else if let Some(w) = words.last_mut() {
            w.push(((*text).to_string(), c.confidence));
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// The callsign-shaped words of a run of characters: the raw word has the shape of a callsign
/// (`cw_core::score::callsign_shaped`) and the word with low-confidence characters masked as `?`
/// passes `cw_lang::words::masked_call_ok`.
pub fn calls_of(chars: &[DecodedChar]) -> Vec<String> {
    let texts: Vec<&str> = chars
        .iter()
        .map(|c| token_str(c.token).unwrap_or("?"))
        .collect();
    let pairs: Vec<(&DecodedChar, &str)> = chars.iter().zip(texts).collect();
    let mut out = Vec::new();
    for w in words_of(&pairs) {
        let raw: String = w.iter().map(|(t, _)| t.as_str()).collect();
        let masked = mask_low_confidence(w.iter().map(|(t, c)| (t.as_str(), *c)), CALL_MIN_CONF);
        if callsign_shaped(&raw) && masked_call_ok(&masked) {
            out.push(raw);
        }
    }
    out
}

/// The frames a track is decoded from and to (T20.7): from [`WINDOW_BEFORE_S`] before its first hit to [`WINDOW_AFTER_S`] after
/// its last, within `lo_s..hi_s` (seconds from the first frame) and the `frames` of the file; `None` when nothing is left. The
/// one rule of the windows, shared by [`DecodeRun`] and the tools that decode the tracks another way (`cw-lab iq product`).
pub fn track_window(
    t: &TrackLine,
    lo_s: f64,
    hi_s: f64,
    fs: f64,
    frames: u64,
) -> Option<(u64, u64)> {
    let s = (t.t_first - WINDOW_BEFORE_S).max(lo_s);
    let e = (t.t_last + WINDOW_AFTER_S).min(hi_s);
    if e <= s {
        return None;
    }
    let f0 = (s * fs).round() as u64;
    let f1 = ((e * fs).round() as u64).min(frames);
    (f1 > f0).then_some((f0, f1))
}

/// What [`track_transmissions`] needs to know about the file and the context of the decoding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileFrame {
    /// Length of the file, seconds (a transmission is cut at its end).
    pub duration_s: f64,
    /// UTC of the first frame, Unix seconds.
    pub start_unix: Option<f64>,
    /// Centre frequency of the file, Hz.
    pub center_hz: Option<f64>,
    /// Whether the decoder had a context (the revisions are put into the transmissions, `text_raw` is written).
    pub with_context: bool,
}

/// The transmissions of one decoded track, as [`track_transmissions`] gives them.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackTransmissions {
    /// The transmissions of the track, `seq` from 0 (duplicates and gaps are not marked yet).
    pub tx: Vec<TxLine>,
    /// The acoustic n-best lists of the track (empty unless the decoder kept them), file time.
    pub nbest: Vec<NbestLine>,
    /// Revisions of the context that no transmission took.
    pub unmatched: usize,
}

/// The transmissions of a finished decoder of the track `id` (baseband frequency `bb_hz`, peak-to-floor ratio `snr_db`): the
/// characters, the frequency and the level of `dec` with `shift_s` added to every time (so that they are seconds from the first
/// frame of the file), split into transmissions, the revisions of the context put in. The one place that makes the `tx` lines of a
/// track: `iq decode` and `cw-lab iq product` both call it, so the text, the times and the marks are made by the same code.
pub fn track_transmissions(
    dec: &TrackDecoder,
    id: u32,
    bb_hz: f64,
    snr_db: f64,
    shift_s: f64,
    file: &FileFrame,
) -> TrackTransmissions {
    let shift = shift_s;
    let chars: Vec<(DecodedChar, Option<f32>)> = dec
        .chars()
        .iter()
        .map(|(c, w)| {
            (
                DecodedChar {
                    time_s: c.time_s + shift,
                    ..c.clone()
                },
                *w,
            )
        })
        .collect();
    let freq: Vec<(f64, f64)> = dec
        .freq_track()
        .iter()
        .map(|&(t, f)| (t + shift, f))
        .collect();
    let level: Vec<(f64, f32)> = dec.level_track().map(|(t, l)| (t + shift, l)).collect();
    let nbest: Vec<NbestLine> = dec
        .nbest()
        .iter()
        .map(|n| NbestLine {
            ev: "nbest".into(),
            track: id,
            t_start: n.t_start + shift,
            t_end: n.t_end + shift,
            hyps: n.list.hyps,
            best_log_am: n.list.best_log_am,
            words: n.list.words.clone(),
        })
        .collect();
    let segs = transmissions_of(&chars, &freq, &level, file.duration_s, true);
    // the revisions in file time (the same shift as the characters)
    let revs: Vec<TrackRevision> = dec
        .revisions()
        .iter()
        .map(|r| TrackRevision {
            t_start: r.t_start + shift,
            t_end: r.t_end + shift,
            raw: r.raw.clone(),
            ctx: r.ctx.clone(),
            ctx_tokens: r.ctx_tokens.clone(),
            ctx_times: r.ctx_times.iter().map(|t| t + shift).collect(),
            second: r.second,
        })
        .collect();
    let all_chars: Vec<DecodedChar> = chars.iter().map(|(c, _)| c.clone()).collect();
    let bounds: Vec<(f64, f64)> = segs.iter().map(|s| (s.t_start, s.t_end)).collect();
    let revs: Vec<TrackRevision> = revs
        .iter()
        .flat_map(|r| shared_out(r, &all_chars, &bounds))
        .collect();
    let mut used = vec![false; revs.len()];
    let spans: Vec<Option<(f64, f64)>> =
        revs.iter().map(|r| revision_span(&all_chars, r)).collect();
    let mut out = Vec::new();
    for (seq, s) in segs.iter().enumerate() {
        let inside: Vec<&(DecodedChar, Option<f32>)> = chars
            .iter()
            .filter(|(c, _)| c.time_s >= s.t_start && c.time_s <= s.t_end)
            .collect();
        let decoded: Vec<DecodedChar> = inside.iter().map(|(c, _)| c.clone()).collect();
        let marks: Vec<f64> = inside
            .iter()
            .filter(|(c, _)| c.token != SPACE)
            .map(|(c, _)| f64::from(c.confidence))
            .collect();
        let conf_mean = if marks.is_empty() {
            0.0
        } else {
            marks.iter().sum::<f64>() / marks.len() as f64
        };
        let first = inside.iter().find(|(c, _)| c.token != SPACE);
        let first_t = first.map_or(s.t_start, |(c, _)| c.time_s);
        // `transmissions_of` already backs the start up by the first character (T21.0).
        let t_start = s.t_start;
        // with context: the revisions inside this transmission are put in place of its characters
        let mut text = s.text.clone();
        let mut calls = calls_of(&decoded);
        if file.with_context {
            let idx = revisions_within(t_start, s.t_end, &spans, &used);
            if !idx.is_empty() {
                let rs: Vec<&TrackRevision> = idx.iter().map(|&i| &revs[i]).collect();
                let rc = apply_revisions(&decoded, &rs);
                let tokens: Vec<u8> = rc.iter().map(|c| c.token).collect();
                let revised = decode(&tokens).trim().to_string();
                // only the second opinion says that nobody sent anything
                if !revised.is_empty() || rs.iter().any(|r| r.second) {
                    for &i in &idx {
                        used[i] = true;
                    }
                    text = revised;
                    calls = calls_of(&rc);
                }
            }
        }
        out.push(TxLine {
            ev: "tx".into(),
            track: id,
            seq: seq as u32,
            t_start,
            t_end: s.t_end,
            unix_start: file.start_unix.map(|u| u + t_start),
            bb_hz,
            rf_hz: file
                .center_hz
                .map(|c| c + bb_hz + (s.freq_hz - TRACK_PITCH_HZ)),
            wpm: s.wpm,
            level: s.level,
            snr_db,
            text_raw: file.with_context.then(|| s.text.clone()),
            text,
            calls,
            conf_min: marks.iter().copied().fold(f64::INFINITY, f64::min).min(1.0),
            conf_mean,
            cut_start: first_t < CUT_EDGE_S,
            cut_end: s.t_end > file.duration_s - CUT_EDGE_S,
            dup_of: None,
            gaps: 0,
            gap_s: 0.0,
            chars: inside
                .iter()
                .map(|(c, _)| TxChar {
                    t: c.time_s,
                    c: token_str(c.token).unwrap_or("?").to_string(),
                    p: f64::from(c.confidence),
                })
                .collect(),
        });
    }
    for t in &mut out {
        if t.conf_min.is_infinite() {
            t.conf_min = 0.0;
        }
    }
    TrackTransmissions {
        unmatched: used.iter().filter(|u| !**u).count(),
        tx: out,
        nbest,
    }
}

impl Work {
    /// A track decoded live from frame `f0` on (T44.6): open-ended until its end is known (`f1` is set by the caller).
    pub(crate) fn live(id: u32, bb_hz: f64, snr: f64, f0: u64) -> Self {
        Work {
            id,
            bb_hz,
            tone: bb_hz,
            moves: VecDeque::new(),
            snr,
            f0,
            f1: u64::MAX,
            ddc: None,
            dec: None,
            done: None,
            cut: false,
            unmatched: 0,
            memory_in: None,
            memory_out: None,
            nbest: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// The last tone that is known, also one the decoder has not come to yet.
    pub(crate) fn last_tone(&self) -> f64 {
        self.moves.back().map_or(self.tone, |m| m.1)
    }

    /// The station is where it is at frame `at`.
    pub(crate) fn move_to(&mut self, at: u64) {
        while self.moves.front().is_some_and(|m| m.0 <= at) {
            self.tone = self.moves.pop_front().map_or(self.tone, |m| m.1);
        }
    }

    pub(crate) fn advance(
        &mut self,
        ctx: &Ctx<'_>,
        block_start: u64,
        block: &[(f32, f32)],
        audio: &mut Vec<f32>,
    ) -> Result<(), IqError> {
        if self.done.is_some() {
            return Ok(());
        }
        let b1 = block_start + block.len() as u64;
        let (lo, hi) = (block_start.max(self.f0), b1.min(self.f1));
        if lo < hi {
            if self.ddc.is_none() {
                self.ddc = Some(Ddc::new(
                    ctx.sample_rate,
                    self.bb_hz,
                    TRACK_PITCH_HZ,
                    TRACK_WIDTH_HZ,
                    ctx.gain,
                )?);
                self.dec = Some(match ctx.context {
                    Some(c) => TrackDecoder::with_context_memory(
                        ctx.model.clone(),
                        c,
                        self.memory_in.take(),
                    )?,
                    None => TrackDecoder::new(ctx.model.clone())?,
                });
                if let Some(d) = self.dec.as_mut() {
                    d.set_afc_range(ctx.afc);
                }
                if ctx.nbest {
                    if let Some(d) = self.dec.as_mut() {
                        d.keep_nbest(NBEST_BEAM, NBEST_N);
                    }
                }
                if ctx.keep_events {
                    if let Some(d) = self.dec.as_mut() {
                        d.keep_events();
                    }
                }
            }
            let before = self.tone;
            self.move_to(lo);
            if let (Some(ddc), Some(dec)) = (self.ddc.as_mut(), self.dec.as_mut()) {
                if self.tone != before {
                    dec.follow(TRACK_PITCH_HZ + self.tone - self.bb_hz);
                }
                audio.clear();
                ddc.process(
                    &block[(lo - block_start) as usize..(hi - block_start) as usize],
                    audio,
                );
                dec.push(audio);
                self.take_kept(ctx);
            }
        }
        if b1 >= self.f1 {
            self.finish(ctx, audio);
        }
        Ok(())
    }

    /// Moves the events the decoder has kept so far into `pending`, in file time.
    fn take_kept(&mut self, ctx: &Ctx<'_>) {
        if !ctx.keep_events {
            return;
        }
        let shift = self.f0 as f64 / f64::from(ctx.sample_rate);
        if let Some(d) = self.dec.as_mut() {
            let id = self.id;
            self.pending.extend(
                d.take_kept()
                    .into_iter()
                    .filter_map(|e| file_event(e, shift, id)),
            );
        }
    }

    pub(crate) fn finish(&mut self, ctx: &Ctx<'_>, audio: &mut Vec<f32>) {
        let (Some(mut ddc), Some(mut dec)) = (self.ddc.take(), self.dec.take()) else {
            self.done = Some(Vec::new());
            return;
        };
        audio.clear();
        ddc.finish(audio);
        dec.push(audio);
        if self.cut {
            dec.cut_sound();
        }
        dec.finish();
        if ctx.keep_events {
            let shift = self.f0 as f64 / f64::from(ctx.sample_rate);
            self.pending.extend(
                dec.take_kept()
                    .into_iter()
                    .filter_map(|e| file_event(e, shift, self.id)),
            );
        }
        self.memory_out = dec.take_memory();
        let fs = f64::from(ctx.sample_rate);
        let shift = self.f0 as f64 / fs;
        let t = track_transmissions(
            &dec,
            self.id,
            self.bb_hz,
            self.snr,
            shift,
            &FileFrame {
                duration_s: ctx.duration_s,
                start_unix: ctx.start_unix,
                center_hz: ctx.center_hz,
                with_context: ctx.context.is_some(),
            },
        );
        self.nbest = t.nbest;
        self.unmatched = t.unmatched;
        self.done = Some(t.tx);
    }
}

/// True when `needle` occurs in `hay` as a contiguous run of tokens.
fn contains_run(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// What says which of two transmissions with the same text is the copy (T70.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyOrder {
    /// The one with the lower `level`. A track beside a loud station is often pulled onto it (AFC): both hear the same signal,
    /// their levels are equal but for some hundredths, and chance says which one is the copy.
    #[default]
    Level,
    /// The one on the weaker track (`snr_db`, the peak-to-floor ratio the detector measured).
    Track,
}

/// Marks transmissions that repeat a stronger one of another track: within [`DUP_MAX_HZ`] in
/// frequency, overlapping in time by at least [`DUP_MIN_OVERLAP`] of the shorter one, and with
/// the same text after normalisation or one containing the other; the one with the lower `level`
/// (a missing level is the lowest) points at the strongest of its stronger neighbours. Nothing
/// is removed.
pub fn mark_duplicates(tx: &mut [TxLine]) {
    mark_duplicates_by(tx, CopyOrder::Level);
}

/// [`mark_duplicates`] with the chosen order of strength. Marks that are there already are made anew.
pub fn mark_duplicates_by(tx: &mut [TxLine], order_by: CopyOrder) {
    let toks: Vec<Vec<u8>> = tx
        .iter()
        .map(|t| normalize_for_scoring(t.text_raw.as_deref().unwrap_or(&t.text)))
        .collect();
    let freq = |t: &TxLine| t.rf_hz.unwrap_or(t.bb_hz);
    let lvl = |t: &TxLine| match order_by {
        CopyOrder::Level => t.level.unwrap_or(f64::NEG_INFINITY),
        CopyOrder::Track => t.snr_db,
    };
    let mut order: Vec<usize> = (0..tx.len()).collect();
    order.sort_by(|&a, &b| tx[a].t_start.total_cmp(&tx[b].t_start));
    let mut best: Vec<Option<usize>> = vec![None; tx.len()];
    for (pi, &i) in order.iter().enumerate() {
        for &j in &order[pi + 1..] {
            if tx[j].t_start >= tx[i].t_end {
                break;
            }
            if tx[i].track == tx[j].track || (freq(&tx[i]) - freq(&tx[j])).abs() > DUP_MAX_HZ {
                continue;
            }
            let overlap = tx[i].t_end.min(tx[j].t_end) - tx[i].t_start.max(tx[j].t_start);
            let shorter = (tx[i].t_end - tx[i].t_start).min(tx[j].t_end - tx[j].t_start);
            if shorter <= 0.0 || overlap / shorter < DUP_MIN_OVERLAP {
                continue;
            }
            let (a, b) = (&toks[i], &toks[j]);
            if !(a == b || contains_run(a, b) || contains_run(b, a)) {
                continue;
            }
            // `weak` is the lower level; ties go to the later (track, seq).
            let key = |k: usize| (tx[k].track, tx[k].seq);
            let (weak, strong) = match lvl(&tx[i]).total_cmp(&lvl(&tx[j])) {
                std::cmp::Ordering::Less => (i, j),
                std::cmp::Ordering::Greater => (j, i),
                std::cmp::Ordering::Equal => {
                    if key(i) > key(j) {
                        (i, j)
                    } else {
                        (j, i)
                    }
                }
            };
            let better = match best[weak] {
                None => true,
                Some(cur) => {
                    lvl(&tx[strong]).total_cmp(&lvl(&tx[cur])).is_gt()
                        || (lvl(&tx[strong]).total_cmp(&lvl(&tx[cur])).is_eq()
                            && key(strong) < key(cur))
                }
            };
            if better {
                best[weak] = Some(strong);
            }
        }
    }
    for (k, b) in best.iter().enumerate() {
        tx[k].dup_of = b.map(|s| TxRef {
            track: tx[s].track,
            seq: tx[s].seq,
        });
    }
}

/// Sets `gaps` and `gap_s` of every transmission whose span widened by [`GAP_MARGIN_S`] on both
/// sides overlaps a gap of `gaps` (as listed by `iq check`); returns the number of marked ones.
/// Decoding is not changed: a marked transmission is only a warning that it may be damaged.
pub fn mark_gaps(tx: &mut [TxLine], gaps: &[Gap], sample_rate: u32) -> usize {
    let mut marked = 0;
    for t in tx.iter_mut() {
        let (n, total) = gaps_overlapping(
            gaps,
            sample_rate,
            t.t_start - GAP_MARGIN_S,
            t.t_end + GAP_MARGIN_S,
        );
        t.gaps = n;
        t.gap_s = total;
        if n > 0 {
            marked += 1;
        }
    }
    marked
}

/// The chains of tracks that the memory of a channel links (T38.4, stage 4). Track `b` follows
/// track `a` when `b` starts after `a` ends by more than the two decoding windows of a track overlap
/// (`WINDOW_BEFORE_S + WINDOW_AFTER_S`, so that the windows do not overlap), at most [`MEMORY_WINDOW_S`]
/// seconds later, and within [`MATCH_HZ`] of `a` in baseband frequency (a gap that is not finite never
/// links). The tracks are visited in the order of their end
/// (then id); each takes the follower nearest in time, then nearest in frequency, then with the
/// lower id, among the tracks that no earlier one has taken. So a track has at most one follower
/// and one predecessor, and every chain is a line. Returns indices into `tracks`, each chain in
/// time order, the chains in the order of their first track.
pub fn memory_chains(tracks: &[&TrackLine]) -> Vec<Vec<usize>> {
    let n = tracks.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        tracks[a]
            .t_last
            .total_cmp(&tracks[b].t_last)
            .then(tracks[a].id.cmp(&tracks[b].id))
    });
    let mut next: Vec<Option<usize>> = vec![None; n];
    let mut has_prev = vec![false; n];
    for &a in &order {
        let ta = tracks[a];
        // (gap, frequency distance, id, index) of the best follower so far
        let mut best: Option<(f64, f64, u32, usize)> = None;
        for (b, tb) in tracks.iter().enumerate() {
            if b == a || has_prev[b] {
                continue;
            }
            let gap = tb.t_first - ta.t_last;
            let df = (tb.bb_hz - ta.bb_hz).abs();
            if !gap.is_finite()
                || gap <= WINDOW_BEFORE_S + WINDOW_AFTER_S
                || gap > MEMORY_WINDOW_S
                || df > MATCH_HZ
            {
                continue;
            }
            let better = match best {
                None => true,
                Some((g, f, id, _)) => gap
                    .total_cmp(&g)
                    .then(df.total_cmp(&f))
                    .then(tb.id.cmp(&id))
                    .is_lt(),
            };
            if better {
                best = Some((gap, df, tb.id, b));
            }
        }
        if let Some((_, _, _, b)) = best {
            next[a] = Some(b);
            has_prev[b] = true;
        }
    }
    let mut chains = Vec::new();
    for start in (0..n).filter(|&i| !has_prev[i]) {
        let mut cur = start;
        let mut chain = vec![cur];
        // a follower starts after its predecessor ends, so the walk cannot loop
        while let Some(b) = next[cur] {
            chain.push(b);
            cur = b;
        }
        chains.push(chain);
    }
    chains
}

/// Reads `want` frames from frame `pos` into `buf` (a block of a chain, see [`run_chain`]); returns how many.
type BlockSource<'a> = dyn FnMut(u64, usize, &mut Vec<(f32, f32)>) -> Result<usize, IqError> + 'a;

/// Decodes the chains of [`memory_chains`] with the memory on (T38.4, stage 4). A chain is one
/// unit of work: its tracks are decoded in time order, each read from the file on its own, and the
/// memory the channel of one track leaves goes to the next track. Chains share nothing, so the
/// result does not depend on `jobs`. `works` is put back in full.
///
/// With one job (or one chain) everything runs on the calling thread. With more, the threads share the reader
/// (a block is a seek and a read under a lock; the decoding runs outside it) and the calling thread reports
/// [`Phase::Chains`] to `progress` as chains finish, so the callback never leaves the calling thread.
#[allow(clippy::too_many_arguments)]
fn run_chains<R: Read + Seek + Send>(
    works: &mut Vec<Work>,
    chains: &[Vec<usize>],
    ctx: &Ctx<'_>,
    reader: &mut IqReader<R>,
    fs: f64,
    jobs: usize,
    first: u64,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<(), IqError> {
    let mut slots: Vec<Option<Work>> = std::mem::take(works).into_iter().map(Some).collect();
    let units: Vec<Vec<Work>> = chains
        .iter()
        .map(|chain| {
            chain
                .iter()
                .filter_map(|&i| slots.get_mut(i).and_then(Option::take))
                .collect()
        })
        .collect();
    let mut all: Vec<Work> = slots.into_iter().flatten().collect();
    let total = units.len() as u64;
    let report = |done: usize| Progress {
        phase: Phase::Chains,
        done: done as u64,
        total,
    };
    if jobs <= 1 || units.len() <= 1 {
        for (n, mut unit) in units.into_iter().enumerate() {
            // after every block (not only after a whole chain) the callback is called and may cancel; the
            // count of finished chains stays `n` until the chain is done
            let mut src = |pos: u64, want: usize, buf: &mut Vec<(f32, f32)>| {
                if progress(report(n)) == Flow::Cancel {
                    return Err(IqError::Cancelled);
                }
                reader.seek(pos)?;
                reader.read(buf, want)
            };
            run_chain(&mut src, ctx, &mut unit, fs, first)?;
            all.extend(unit);
            if progress(report(n + 1)) == Flow::Cancel {
                return Err(IqError::Cancelled);
            }
        }
        *works = all;
        return Ok(());
    }
    let queue = Mutex::new(units.into_iter());
    let shared = Mutex::new(reader);
    let (stop, finished) = (AtomicBool::new(false), AtomicUsize::new(0));
    let threads = jobs.min(total as usize);
    let results: Vec<Result<Vec<Vec<Work>>, IqError>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let (queue, shared, stop, finished, ctx) = (&queue, &shared, &stop, &finished, ctx);
                s.spawn(move || {
                    let work = || -> Result<Vec<Vec<Work>>, IqError> {
                        let mut done = Vec::new();
                        let mut src = |pos: u64, want: usize, buf: &mut Vec<(f32, f32)>| {
                            if stop.load(Ordering::Relaxed) {
                                return Err(IqError::Cancelled);
                            }
                            let mut r = shared.lock().map_err(|_| {
                                IqError::Decoder("a decoding thread panicked".into())
                            })?;
                            r.seek(pos)?;
                            r.read(buf, want)
                        };
                        loop {
                            if stop.load(Ordering::Relaxed) {
                                return Err(IqError::Cancelled);
                            }
                            let next = match queue.lock() {
                                Ok(mut q) => q.next(),
                                Err(_) => {
                                    return Err(IqError::Decoder(
                                        "a decoding thread panicked".into(),
                                    ))
                                }
                            };
                            let Some(mut unit) = next else {
                                return Ok(done);
                            };
                            run_chain(&mut src, ctx, &mut unit, fs, first)?;
                            done.push(unit);
                            finished.fetch_add(1, Ordering::Relaxed);
                        }
                    };
                    let result = work();
                    // a failure of this thread stops the others at their next block
                    if result.is_err() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    result
                })
            })
            .collect();
        while !handles.iter().all(|h| h.is_finished()) {
            // called every turn (about every 20 ms), so a cancel is seen at once and not only when a unit finishes
            let n = finished.load(Ordering::Relaxed);
            if progress(report(n)) == Flow::Cancel {
                stop.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(IqError::Decoder("a decoding thread panicked".into())))
            })
            .collect()
    });
    let mut cancelled = false;
    let mut first_err = None;
    for r in results {
        match r {
            Ok(units) => {
                for unit in units {
                    all.extend(unit);
                }
            }
            Err(IqError::Cancelled) => cancelled = true,
            Err(e) => first_err = first_err.or(Some(e)),
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    if cancelled || stop.load(Ordering::Relaxed) {
        return Err(IqError::Cancelled);
    }
    if progress(report(total as usize)) == Flow::Cancel {
        return Err(IqError::Cancelled);
    }
    *works = all;
    Ok(())
}

/// Decodes the tracks of one chain in order (see [`run_chains`]): the memory of each track's
/// channel, on its time base, becomes the memory of the next one (moved by the difference of
/// the starts of the two windows). Blocks come from `source`.
fn run_chain(
    source: &mut BlockSource<'_>,
    ctx: &Ctx<'_>,
    chain: &mut [Work],
    fs: f64,
    first: u64,
) -> Result<(), IqError> {
    let block_frames = (BLOCK_S * fs).round() as usize;
    // the blocks are those of the whole file (they start at `first`), so a track gets the same pieces of
    // audio as without the memory; `advance` clips each block to the track's window
    let grid = |f: u64| first + (f - first) / block_frames as u64 * block_frames as u64;
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(block_frames);
    let mut audio = Vec::new();
    // the memory of the previous track, and the start of its window (seconds)
    let mut carry: Option<(ChannelMemory, f64)> = None;
    for w in chain.iter_mut() {
        let shift = w.f0 as f64 / fs;
        if let Some((m, from)) = carry.take() {
            w.memory_in = Some(m.shifted(from - shift));
        }
        let mut pos = grid(w.f0);
        while w.done.is_none() && pos < w.f1 {
            buf.clear();
            if source(pos, block_frames, &mut buf)? == 0 {
                break;
            }
            let block_start = pos;
            pos += buf.len() as u64;
            w.advance(ctx, block_start, &buf, &mut audio)?;
        }
        if w.done.is_none() {
            w.finish(ctx, &mut audio);
        }
        carry = w.memory_out.take().map(|m| (m, shift));
    }
    Ok(())
}

/// The memory chains of a run (T38.4, stage 4): how many there are and how many tracks the longest has.
/// Both are 0 without `--memory`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryChains {
    /// Chains of decoded tracks (a track alone is a chain of one).
    pub chains: usize,
    /// Tracks in the longest chain.
    pub longest: usize,
}

/// Decodes the tracks of `tracks_path` in the IQ file `path` and returns the transmissions,
/// sorted by `(track, seq)`, with the counters (tracks decoded, tracks left out for few hits,
/// revisions of the context that no transmission took), the memory chains and, with
/// `opts.nbest`, the acoustic n-best lists.
///
/// `progress` is called on the calling thread after every block ([`Phase::Decode`], frames; with no thread also after
/// every track of a block, T43.1f) or, with the channel
/// memory, as chains finish ([`Phase::Chains`]); [`Flow::Cancel`] ends the decoding with [`IqError::Cancelled`] and no
/// result (use [`crate::progress::no_progress`] for none). With `opts.jobs <= 1` no thread is started (the
/// decoding then also works where threads are not available); the result does not depend on `jobs`.
pub fn decode_tracks<R: Read + Seek + Send>(
    reader: &mut IqReader<R>,
    tracks: &[TrackLine],
    model: &Arc<Model>,
    opts: &DecodeOptions,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<TracksDecoded, IqError> {
    let mut run = DecodeRun::new(reader, tracks, model, opts)?;
    while !run.step(reader, progress)? {}
    Ok(run.finish())
}

/// An event of the engine of a track, in the time of the file (T43.4a, [`DecodeOptions::keep_events`]): what the engine would
/// have reported had the track been decoded live, with the channel the number of the track.
#[derive(Clone, Debug)]
pub struct TrackEvent {
    /// The track (also the channel of `event`).
    pub track: u32,
    /// The time of the event in seconds from the first frame of the file: of the character, of the opening, of the revised
    /// transmission's start, of the callsign's last character (see [`event_time`]).
    pub time_s: f64,
    /// The event; its times are file times, its `channel` is `track`, a [`cw_engine::EngineEvent::CallCandidate`] has an `id`
    /// that is unique over the tracks of the run (`track * 4096 + number within the track`, the number capped at 4095).
    pub event: cw_engine::EngineEvent,
}

/// The time of an engine event that orders it among the others (the time of the character, of the opening or closing, the end of
/// a revised transmission, the last character of a callsign, the time up to which a text is judged); 0 for events without a time.
pub fn event_time(ev: &cw_engine::EngineEvent) -> f64 {
    use cw_engine::EngineEvent as E;
    match ev {
        E::ChannelOpened { time_s, .. }
        | E::WordCut { time_s, .. }
        | E::ChannelClosed { time_s, .. } => *time_s,
        E::Char { ch, .. } => ch.time_s,
        E::Revision { t_end, .. } | E::ZoneWarnings { t_end, .. } => *t_end,
        E::CallCandidate(c) => c.t_last,
        E::Status { stream_time_s, .. } => *stream_time_s,
        E::FinalText { t, .. } => *t,
        _ => 0.0,
    }
}

/// An engine event of a track decoded from the window that starts `shift` seconds into the file: its times in file time, its
/// channel the track, the callsign candidates numbered over the tracks. `None` for the events the job does not keep (the
/// spectrum, the feature frames, the status, the recording).
fn file_event(ev: cw_engine::EngineEvent, shift: f64, track: u32) -> Option<TrackEvent> {
    use cw_engine::EngineEvent as E;
    let call = |c: &mut cw_lang::CallCandidate| {
        c.channel = track;
        c.id = track.saturating_mul(4096).saturating_add(c.id.min(4095));
        c.t_first += shift;
        c.t_last += shift;
    };
    let mut ev = ev;
    match &mut ev {
        E::ChannelOpened {
            channel, time_s, ..
        }
        | E::WordCut {
            channel, time_s, ..
        }
        | E::ChannelClosed { channel, time_s } => {
            *channel = track;
            *time_s += shift;
        }
        E::Char { channel, ch } => {
            *channel = track;
            ch.time_s += shift;
        }
        E::Revision {
            channel,
            t_start,
            t_end,
            ctx_times,
            ..
        } => {
            *channel = track;
            *t_start += shift;
            *t_end += shift;
            ctx_times.iter_mut().for_each(|t| *t += shift);
        }
        E::ZoneWarnings {
            channel,
            t_start,
            t_end,
            ..
        } => {
            *channel = track;
            *t_start += shift;
            *t_end += shift;
        }
        E::CallCandidate(c) => call(c),
        E::FinalText {
            channel,
            t,
            chars,
            calls,
        } => {
            *channel = track;
            *t += shift;
            chars.iter_mut().for_each(|c| c.time_s += shift);
            calls.iter_mut().for_each(call);
        }
        _ => return None,
    }
    Some(TrackEvent {
        track,
        time_s: event_time(&ev),
        event: ev,
    })
}

/// The decoding of the tracks of a file in steps (T43.4a): [`DecodeRun::new`] picks the tracks and the first frame, every
/// [`DecodeRun::step`] reads and decodes one block of the file (2 s), [`DecodeRun::finish`] gives the transmissions.
/// [`decode_tracks`] is this run to its end; the result does not depend on what the caller does between the steps, nor on
/// `jobs`. With the memory of the channels (the context's `memory`) a step is the whole decoding (the chains need the file as
/// a whole), reported by [`Phase::Chains`].
pub struct DecodeRun {
    model: Arc<Model>,
    context: Option<Arc<TrackContext>>,
    nbest: bool,
    keep_events: bool,
    afc: AfcRange,
    jobs: usize,
    sample_rate: u32,
    gain: f64,
    center_hz: Option<f64>,
    start_unix: Option<f64>,
    duration: f64,
    works: Vec<Work>,
    decodable: Vec<TrackLine>,
    few: usize,
    decoded: usize,
    memory: bool,
    mem: MemoryChains,
    first: u64,
    last: u64,
    pos: u64,
    buf: Vec<(f32, f32)>,
    started: bool,
    done: bool,
}

impl DecodeRun {
    /// Picks the tracks to decode (`opts`: the stretch, `min_snr_db`; fewer than [`MIN_HITS`] hits are left out), checks the
    /// rate and reads the level of the file for the gain. Nothing is decoded yet.
    pub fn new<R: Read + Seek>(
        reader: &mut IqReader<R>,
        tracks: &[TrackLine],
        model: &Arc<Model>,
        opts: &DecodeOptions,
    ) -> Result<Self, IqError> {
        let meta = reader.meta().clone();
        let fs = f64::from(meta.sample_rate);
        let duration = meta.frames as f64 / fs;
        let lo_s = opts.from_s.unwrap_or(0.0).max(0.0);
        let hi_s = opts.to_s.unwrap_or(duration).min(duration);
        let (mut few, mut works, mut decodable) = (0usize, Vec::new(), Vec::new());
        for t in tracks {
            if t.hits < MIN_HITS {
                few += 1;
                continue;
            }
            if opts.min_snr_db.is_some_and(|m| t.snr_db_max < m) {
                continue;
            }
            let Some((f0, f1)) = track_window(t, lo_s, hi_s, fs, meta.frames) else {
                continue;
            };
            // the first tone is that of the seconds before the first hit too
            let from =
                |(k, m): (usize, &[f64; 2])| ((k > 0) as u64 * (m[0] * fs).round() as u64, m[1]);
            works.push(Work {
                id: t.id,
                bb_hz: t.bb_hz,
                tone: t.bb_hz,
                moves: t.moves.iter().enumerate().map(from).collect(),
                snr: t.snr_db_mean,
                f0,
                f1,
                ddc: None,
                dec: None,
                done: None,
                cut: false,
                unmatched: 0,
                memory_in: None,
                memory_out: None,
                nbest: Vec::new(),
                pending: Vec::new(),
            });
            decodable.push(t.clone());
        }
        if !works.is_empty() {
            // a rate the conversion cannot take is reported now, before the file is read for the level and before any track
            check_decoding_rate(meta.sample_rate)?;
        }
        let level = normalization_level(reader)?;
        let gain = normalization_gain(level);
        let decoded = works.len();
        let memory = opts.context.as_ref().is_some_and(|c| c.config().memory);
        // the tracks go through the file together, block by block, so each may know what the others have heard; those of the chains
        // (one after another, in any order) may not
        let context = match &opts.context {
            Some(c) if !memory => Some(Arc::new(c.side_by_side())),
            c => c.clone(),
        };
        let first = works.iter().map(|w| w.f0).min().unwrap_or(0);
        let last = works.iter().map(|w| w.f1).max().unwrap_or(0);
        Ok(DecodeRun {
            model: model.clone(),
            context,
            nbest: opts.nbest,
            keep_events: opts.keep_events,
            afc: opts.afc,
            jobs: opts.jobs.max(1),
            sample_rate: meta.sample_rate,
            gain,
            center_hz: meta.center_hz,
            start_unix: meta.start_unix,
            duration,
            works,
            decodable,
            few,
            decoded,
            memory,
            mem: MemoryChains::default(),
            first,
            last,
            pos: first,
            buf: Vec::new(),
            started: false,
            done: false,
        })
    }

    /// The first and the last frame of the windows of the tracks (both 0 when no track is to be decoded).
    pub fn span_frames(&self) -> (u64, u64) {
        (self.first, self.last)
    }

    /// The tracks that are decoded (those left out for few hits or by the filters are not here).
    pub fn tracks(&self) -> &[TrackLine] {
        &self.decodable
    }

    /// The time in the file, seconds, up to which the events of the tracks are final: the end of the last block that was
    /// decoded (the whole span when the run is done). A revision of a transmission can still come for an earlier time.
    pub fn frontier_s(&self) -> f64 {
        if self.done {
            return self.last as f64 / f64::from(self.sample_rate);
        }
        self.pos as f64 / f64::from(self.sample_rate)
    }

    /// Frames decoded and frames to decode (the span from the first window to the last).
    pub fn progress(&self) -> (u64, u64) {
        (
            if self.done {
                self.last - self.first
            } else {
                self.pos - self.first
            },
            self.last - self.first,
        )
    }

    /// The events of the tracks (with [`DecodeOptions::keep_events`]) that came since the last call, in file time; ordered by
    /// track, then as the track's engine gave them (sort by `(time_s, track)` to play them).
    pub fn take_events(&mut self) -> Vec<TrackEvent> {
        self.works
            .iter_mut()
            .flat_map(|w| std::mem::take(&mut w.pending))
            .collect()
    }

    /// Reads and decodes the next block of the file; `true` when everything is decoded (call [`DecodeRun::finish`]). `progress`
    /// is called as in [`decode_tracks`]; [`Flow::Cancel`] ends the step with [`IqError::Cancelled`] (the run is then spoilt).
    pub fn step<R: Read + Seek + Send>(
        &mut self,
        reader: &mut IqReader<R>,
        progress: &mut dyn FnMut(Progress) -> Flow,
    ) -> Result<bool, IqError> {
        if self.done {
            return Ok(true);
        }
        let fs = f64::from(self.sample_rate);
        let ctx = Ctx {
            model: &self.model,
            sample_rate: self.sample_rate,
            gain: self.gain,
            center_hz: self.center_hz,
            start_unix: self.start_unix,
            duration_s: self.duration,
            context: self.context.as_deref(),
            nbest: self.nbest,
            keep_events: self.keep_events,
            afc: self.afc,
        };
        if self.works.is_empty() {
            self.done = true;
            return Ok(true);
        }
        if self.memory {
            let decodable: Vec<&TrackLine> = self.decodable.iter().collect();
            let chains = memory_chains(&decodable);
            self.mem = MemoryChains {
                chains: chains.len(),
                longest: chains.iter().map(Vec::len).max().unwrap_or(0),
            };
            run_chains(
                &mut self.works,
                &chains,
                &ctx,
                reader,
                fs,
                self.jobs,
                self.first,
                progress,
            )?;
            self.done = true;
            return Ok(true);
        }
        let (first, last, jobs) = (self.first, self.last, self.jobs);
        if !self.started {
            reader.seek(first)?;
            self.pos = first;
            self.started = true;
        }
        if self.pos >= last {
            // Tracks whose window reaches the end of the data without a block boundary on it.
            let mut audio = Vec::new();
            for w in self.works.iter_mut().filter(|w| w.done.is_none()) {
                w.finish(&ctx, &mut audio);
            }
            self.done = true;
            return Ok(true);
        }
        let block_frames = (BLOCK_S * fs).round() as usize;
        let buf = &mut self.buf;
        buf.clear();
        let want = ((last - self.pos) as usize).min(block_frames);
        if reader.read(buf, want)? == 0 {
            // the data end earlier than the windows: what is left is finished
            self.pos = last;
            return Ok(false);
        }
        let block_start = self.pos;
        self.pos += buf.len() as u64;
        let (pos, buf) = (self.pos, &self.buf);
        let b1 = pos;
        let mut active: Vec<&mut Work> = self
            .works
            .iter_mut()
            .filter(|w| w.done.is_none() && w.f0 < b1 && block_start < w.f1.max(w.f0 + 1))
            .collect();
        // Every thread takes the next track that nobody has taken yet, so no thread waits
        // while another still has tracks left. A track is advanced by exactly one thread, and what
        // the tracks share (the callsigns heard, for the second opinion) changes only between two
        // blocks, so the result does not depend on who takes which.
        let threads = jobs.min(active.len());
        // With no thread the callback is also called after every track of the block (T43.1f): a block
        // with many tracks takes seconds in a browser, and the callback must not wait for all of them.
        // `done` grows within the block in equal steps up to the end of the block, so it stays increasing.
        let mut reported = false;
        if threads <= 1 {
            let mut audio = Vec::new();
            let n_active = active.len() as u64;
            let mut prev = 0u64;
            for (i, w) in active.into_iter().enumerate() {
                w.advance(&ctx, block_start, buf, &mut audio)?;
                // a short last block has fewer frames than tracks: a report that would not advance is left out
                let Some(within) = report_point(buf.len() as u64, n_active, i as u64, prev) else {
                    continue;
                };
                prev = within;
                if progress(Progress {
                    phase: Phase::Decode,
                    done: block_start - first + within,
                    total: last - first,
                }) == Flow::Cancel
                {
                    return Err(IqError::Cancelled);
                }
                reported = true;
            }
        } else {
            let queue = Mutex::new(active.iter_mut());
            let results: Vec<Result<(), IqError>> = std::thread::scope(|s| {
                let handles: Vec<_> = (0..threads)
                    .map(|_| {
                        let (ctx, queue) = (&ctx, &queue);
                        s.spawn(move || {
                            let mut audio = Vec::new();
                            loop {
                                let next = match queue.lock() {
                                    Ok(mut q) => q.next(),
                                    Err(_) => {
                                        return Err(IqError::Decoder(
                                            "a decoding thread panicked".into(),
                                        ))
                                    }
                                };
                                let Some(w) = next else {
                                    return Ok(());
                                };
                                w.advance(ctx, block_start, buf, &mut audio)?;
                            }
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            Err(IqError::Decoder("a decoding thread panicked".into()))
                        })
                    })
                    .collect()
            });
            for r in results {
                r?;
            }
        }
        if let Some(c) = &self.context {
            c.share_heard();
        }
        if !reported
            && progress(Progress {
                phase: Phase::Decode,
                done: pos - first,
                total: last - first,
            }) == Flow::Cancel
        {
            return Err(IqError::Cancelled);
        }
        Ok(false)
    }

    /// The transmissions of what is decoded (all of it when [`DecodeRun::step`] said `true`; after a stop the tracks that
    /// were not finished have none), sorted by `(track, seq)`, with the counters.
    pub fn finish(mut self) -> TracksDecoded {
        let unmatched: usize = self.works.iter().map(|w| w.unmatched).sum();
        let mut nbest: Vec<NbestLine> = self
            .works
            .iter_mut()
            .flat_map(|w| std::mem::take(&mut w.nbest))
            .collect();
        nbest.sort_by(|a, b| a.track.cmp(&b.track).then(a.t_start.total_cmp(&b.t_start)));
        let mut tx: Vec<TxLine> = self
            .works
            .into_iter()
            .flat_map(|w| w.done.unwrap_or_default())
            .collect();
        tx.sort_by_key(|t| (t.track, t.seq));
        mark_duplicates(&mut tx);
        TracksDecoded {
            tx,
            decoded: self.decoded,
            few_hits: self.few,
            unmatched,
            memory: self.mem,
            nbest,
        }
    }
}

/// Where inside a block of `len` frames the report after track `i` of `n` stands: the equal steps `len * (i + 1) / n`, or `None`
/// when that is not past `prev` (a block shorter than the number of tracks), so the reports of a pass strictly increase and
/// the last of the block is at its end (T43.1f).
fn report_point(len: u64, n: u64, i: u64, prev: u64) -> Option<u64> {
    let at = len.checked_mul(i + 1)? / n.max(1);
    (at > prev).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reports_inside_a_block_strictly_increase_also_in_a_short_block() {
        for (len, n) in [(100u64, 3u64), (1, 2), (2, 5), (7, 7), (3, 1), (1, 1)] {
            let mut prev = 0;
            let mut got = Vec::new();
            for i in 0..n {
                if let Some(at) = report_point(len, n, i, prev) {
                    assert!(at > prev && at <= len);
                    got.push(at);
                    prev = at;
                }
            }
            assert_eq!(got.last().copied(), Some(len), "len {len}, n {n}: {got:?}");
            assert!(got.windows(2).all(|w| w[0] < w[1]));
        }
    }
    fn tline(t_first: f64, t_last: f64) -> TrackLine {
        TrackLine {
            ev: "track".into(),
            id: 1,
            t_first,
            t_last,
            bb_hz: 1000.0,
            bb_min_hz: 1000.0,
            bb_max_hz: 1000.0,
            rf_hz: None,
            snr_db_max: 10.0,
            snr_db_mean: 8.0,
            hits: 10,
            gaps: Vec::new(),
            moves: Vec::new(),
        }
    }

    #[test]
    fn the_window_of_a_track_is_five_seconds_before_and_three_after() {
        let fs = 1000.0;
        let w = track_window(&tline(10.0, 20.0), 0.0, 100.0, fs, 100_000).unwrap();
        assert_eq!(w, (5_000, 23_000));
        // the stretch and the file clip it
        assert_eq!(
            track_window(&tline(2.0, 20.0), 0.0, 100.0, fs, 100_000),
            Some((0, 23_000))
        );
        assert_eq!(
            track_window(&tline(10.0, 20.0), 8.0, 21.0, fs, 100_000),
            Some((8_000, 21_000))
        );
        assert_eq!(
            track_window(&tline(10.0, 20.0), 0.0, 100.0, fs, 12_000),
            Some((5_000, 12_000))
        );
    }

    #[test]
    fn a_track_with_nothing_left_in_the_stretch_or_the_file_has_no_window() {
        let fs = 1000.0;
        // the stretch ends before the window starts
        assert_eq!(
            track_window(&tline(50.0, 60.0), 0.0, 40.0, fs, 100_000),
            None
        );
        // the stretch starts after the window ends
        assert_eq!(
            track_window(&tline(10.0, 20.0), 30.0, 100.0, fs, 100_000),
            None
        );
        // an empty stretch
        assert_eq!(
            track_window(&tline(10.0, 20.0), 15.0, 15.0, fs, 100_000),
            None
        );
        // the window starts beyond the last frame of the file
        assert_eq!(
            track_window(&tline(10.0, 20.0), 0.0, 100.0, fs, 3_000),
            None
        );
    }

    use cw_core::token::encode;

    fn ch(c: &str, t: f64, p: f32) -> DecodedChar {
        let token = if c == " " {
            SPACE
        } else {
            encode(c).unwrap()[0]
        };
        DecodedChar::new(token, t, p)
    }

    fn line(
        track: u32,
        seq: u32,
        t0: f64,
        t1: f64,
        rf: f64,
        level: Option<f64>,
        text: &str,
    ) -> TxLine {
        TxLine {
            ev: "tx".into(),
            track,
            seq,
            t_start: t0,
            t_end: t1,
            unix_start: None,
            bb_hz: rf,
            rf_hz: Some(rf),
            wpm: Some(25.0),
            level,
            snr_db: 10.0,
            text: text.into(),
            text_raw: None,
            calls: vec![],
            conf_min: 0.9,
            conf_mean: 0.95,
            cut_start: false,
            cut_end: false,
            dup_of: None,
            gaps: 0,
            gap_s: 0.0,
            chars: vec![],
        }
    }

    #[test]
    fn calls_use_the_shape_and_the_masked_form() {
        let word = |s: &str, p: f32| -> Vec<DecodedChar> {
            s.chars()
                .enumerate()
                .map(|(i, c)| ch(&c.to_string(), i as f64, p))
                .collect()
        };
        let mut v = word("CQ", 0.9);
        v.push(ch(" ", 2.0, 0.9));
        v.extend(word("SP9ABC", 0.9));
        v.push(ch(" ", 9.0, 0.9));
        v.extend(word("5NN", 0.9));
        assert_eq!(calls_of(&v), vec!["SP9ABC".to_string()]);
        // Digit and every letter but one uncertain: no known digit left -> not a callsign.
        let mut w = word("SP9ABC", 0.9);
        w[2] = ch("9", 2.0, 0.3);
        assert!(calls_of(&w).is_empty());
        // One uncertain letter is fine.
        let mut w = word("SP9ABC", 0.9);
        w[4] = ch("B", 4.0, 0.3);
        assert_eq!(calls_of(&w), vec!["SP9ABC".to_string()]);
        assert!(calls_of(&[]).is_empty());
    }

    #[test]
    fn duplicates_point_from_the_weaker_to_the_stronger() {
        let mut v = vec![
            line(1, 0, 10.0, 20.0, 7_010_000.0, Some(8.0), "CQ TEST SP9ABC"),
            line(2, 0, 10.5, 19.0, 7_010_080.0, Some(3.0), "TEST SP9ABC"),
            line(3, 0, 10.0, 20.0, 7_010_400.0, Some(2.0), "CQ TEST SP9ABC"), // too far
            line(4, 0, 30.0, 40.0, 7_010_050.0, Some(1.0), "CQ TEST SP9ABC"), // not overlapping
            line(5, 0, 12.0, 18.0, 7_010_030.0, None, "XX YY"),               // other text
            line(6, 0, 10.0, 20.0, 7_010_020.0, Some(5.0), "CQ TEST SP9ABC"),
        ];
        mark_duplicates(&mut v);
        assert_eq!(v[0].dup_of, None);
        assert_eq!(v[1].dup_of, Some(TxRef { track: 1, seq: 0 }));
        assert_eq!(v[2].dup_of, None);
        assert_eq!(v[3].dup_of, None);
        assert_eq!(v[4].dup_of, None);
        assert_eq!(v[5].dup_of, Some(TxRef { track: 1, seq: 0 }));
        // Same track never duplicates itself.
        let mut s = vec![
            line(1, 0, 10.0, 20.0, 7_010_000.0, Some(8.0), "CQ"),
            line(1, 1, 10.0, 20.0, 7_010_000.0, Some(2.0), "CQ"),
        ];
        mark_duplicates(&mut s);
        assert!(s.iter().all(|t| t.dup_of.is_none()));
        mark_duplicates(&mut []);
    }

    #[test]
    fn a_copy_can_be_told_by_the_strength_of_the_tracks() {
        // the track beside the station was pulled onto it, hears the same signal and has, by chance, the higher level
        let mut v = vec![
            line(1, 0, 10.0, 20.0, 7_010_000.0, Some(5.31), "CQ TEST SP9ABC"),
            line(2, 0, 10.0, 20.0, 7_010_050.0, Some(5.36), "CQ TEST SP9ABC"),
            line(3, 0, 10.0, 20.0, 7_010_100.0, None, "TEST SP9ABC"),
        ];
        (v[0].snr_db, v[1].snr_db, v[2].snr_db) = (25.0, 11.0, 14.0);
        mark_duplicates(&mut v);
        assert_eq!(v[0].dup_of, Some(TxRef { track: 2, seq: 0 }));
        assert_eq!(v[1].dup_of, None);
        // the marks are made anew, and every copy points at the strongest one
        mark_duplicates_by(&mut v, CopyOrder::Track);
        assert_eq!(v[0].dup_of, None);
        assert_eq!(v[1].dup_of, Some(TxRef { track: 1, seq: 0 }));
        assert_eq!(v[2].dup_of, Some(TxRef { track: 1, seq: 0 }));
        // equal tracks: the later one is the copy, as with the level
        v[1].snr_db = 25.0;
        mark_duplicates_by(&mut v, CopyOrder::Track);
        assert_eq!(v[0].dup_of, None);
        assert_eq!(v[1].dup_of, Some(TxRef { track: 1, seq: 0 }));
        mark_duplicates_by(&mut v, CopyOrder::Level);
        assert_eq!(v[0].dup_of, Some(TxRef { track: 2, seq: 0 }));
    }

    #[test]
    fn duplicates_are_found_by_the_raw_text_when_there_is_one() {
        let mut a = line(1, 0, 10.0, 20.0, 7_010_000.0, Some(8.0), "CQ TEST SP9ABC");
        let mut b = line(2, 0, 10.0, 20.0, 7_010_020.0, Some(3.0), "CQ TEST SP9ABD");
        // the context changed one of them: the raw texts differ, so no duplicate
        a.text_raw = Some("CQ TEST SP9ABC".into());
        b.text_raw = Some("CQ TEST SP9ABX".into());
        let mut v = vec![a.clone(), b.clone()];
        mark_duplicates(&mut v);
        assert_eq!(v[1].dup_of, None);
        // the same raw texts: a duplicate, whatever the revised texts say
        b.text_raw = Some("CQ TEST SP9ABC".into());
        let mut v = vec![a, b];
        mark_duplicates(&mut v);
        assert_eq!(v[1].dup_of, Some(TxRef { track: 1, seq: 0 }));
    }

    #[test]
    fn gaps_mark_by_the_margin_rule() {
        let g = |t: f64, len: f64| Gap {
            frame: (t * 1000.0) as u64,
            frames: (len * 1000.0) as u64,
            t_s: t,
        };
        let gaps = [g(5.0, 0.2), g(20.0, 0.1), g(40.2, 0.1)];
        let mut v = vec![
            line(1, 0, 4.0, 4.4, 7e6, None, "A"), // gap starts 0.6 s after the end: not marked
            line(1, 1, 4.0, 4.6, 7e6, None, "B"), // 0.4 s after the end: marked
            line(1, 2, 5.1, 8.0, 7e6, None, "C"), // gap inside: marked
            line(1, 3, 18.0, 19.4, 7e6, None, "D"), // gap 0.6 s after the end: not marked
            line(1, 4, 20.2, 30.0, 7e6, None, "E"), // gap ended 0.1 s before: marked
            line(1, 5, 20.7, 30.0, 7e6, None, "F"), // gap ended 0.6 s before: not marked
            line(1, 6, 30.0, 40.0, 7e6, None, "G"), // gap starts 0.2 s after the end: marked
        ];
        assert_eq!(mark_gaps(&mut v, &gaps, 1000), 4);
        let got: Vec<(u32, f64)> = v.iter().map(|t| (t.gaps, t.gap_s)).collect();
        let want = [
            (0, 0.0),
            (1, 0.2),
            (1, 0.2),
            (0, 0.0),
            (1, 0.1),
            (0, 0.0),
            (1, 0.1),
        ];
        for (a, b) in got.iter().zip(want) {
            assert_eq!(a.0, b.0);
            assert!((a.1 - b.1).abs() < 1e-9, "{a:?} {b:?}");
        }
        // Nothing is written for a transmission without gaps.
        let j = serde_json::to_string(&v[0]).unwrap();
        assert!(!j.contains("gap"), "{j}");
        let j = serde_json::to_string(&v[1]).unwrap();
        assert!(j.contains("\"gaps\":1") && j.contains("\"gap_s\":"), "{j}");
        // Old files without the fields still read.
        let back: TxLine = serde_json::from_str(&serde_json::to_string(&v[0]).unwrap()).unwrap();
        assert_eq!((back.gaps, back.gap_s), (0, 0.0));
        assert_eq!(mark_gaps(&mut [], &gaps, 1000), 0);
    }

    fn rev(t0: f64, t1: f64, ctx: &str) -> TrackRevision {
        TrackRevision {
            t_start: t0,
            t_end: t1,
            raw: String::new(),
            ctx: ctx.into(),
            ctx_tokens: cw_core::token::encode(ctx).unwrap(),
            ctx_times: Vec::new(),
            second: false,
        }
    }

    #[test]
    fn only_revisions_wholly_inside_a_transmission_are_given_to_it() {
        let chars = [
            ch("C", 1.0, 0.9),
            ch("Q", 1.4, 0.9),
            ch("C", 4.5, 0.9),
            ch("Q", 4.9, 0.9),
            ch("K", 20.0, 0.9),
        ];
        // a window runs on past its last character; a revision without characters has no span
        let revs = [
            rev(0.5, 2.5, "CQ"),
            rev(0.5, 6.0, "CQ CQ"),
            rev(10.0, 12.0, "CQ"),
        ];
        let spans: Vec<_> = revs.iter().map(|r| revision_span(&chars, r)).collect();
        assert_eq!(spans, vec![Some((1.0, 1.4)), Some((1.0, 4.9)), None]);
        let free = [false; 3];
        // the first one is inside, the second reaches over the end, the third has no characters
        assert_eq!(revisions_within(0.5, 3.0, &spans, &free), vec![0]);
        // a transmission that holds both characters of the second gets both revisions
        assert_eq!(revisions_within(0.5, 6.0, &spans, &free), vec![0, 1]);
        // a revision that was used is not given again
        assert_eq!(
            revisions_within(0.5, 6.0, &spans, &[true, false, false]),
            vec![1]
        );
        assert!(revisions_within(30.0, 40.0, &spans, &free).is_empty());
    }

    /// A text of the second opinion with the time of the first character of every word; the characters follow 0.1 s apart.
    fn second(t0: f64, t1: f64, words: &[(&str, f64)]) -> TrackRevision {
        let text = words.iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
        let mut r = rev(t0, t1, &text);
        for (word, at) in words {
            // the space before a word has the time of its first character
            r.ctx_times.extend((!r.ctx_times.is_empty()).then_some(*at));
            r.ctx_times
                .extend((0..word.len()).map(|i| at + 0.1 * i as f64));
        }
        assert_eq!(r.ctx_times.len(), r.ctx_tokens.len());
        r.second = true;
        r
    }

    #[test]
    fn a_text_of_the_second_opinion_is_shared_out_between_the_transmissions_it_covers() {
        // the engine hears one transmission (a space lies in the gap), the tools two
        let chars = [
            ch("T", 1.0, 0.4),
            ch("E", 1.4, 0.4),
            ch(" ", 2.6, 0.9),
            ch("K", 4.0, 0.4),
            ch("1", 4.6, 0.4),
        ];
        let spans = [(0.5, 1.9), (3.5, 5.1)];
        let words = [("DE", 0.2), ("TEST", 1.0), ("A", 2.9), ("K1ABC", 4.0)];
        let r = second(0.9, 6.5, &words);
        let parts = shared_out(&r, &chars, &spans);
        let text = |p: &TrackRevision| (p.t_start, p.t_end, p.ctx.clone());
        // a word outside of both goes to the nearer one: "A" ends 1.5 s after the first and begins 1.1 s before the second
        let want = [
            (0.9, 1.9, "DE TEST".to_string()),
            (3.5, 5.1, "A K1ABC".to_string()),
        ];
        assert_eq!(parts.iter().map(text).collect::<Vec<_>>(), want);
        for p in &parts {
            assert!(p.second && p.ctx_times.len() == p.ctx_tokens.len());
            assert_eq!(cw_core::token::decode(&p.ctx_tokens), p.ctx);
        }
        // each part has its transmission, which the whole text has not
        let free = [false; 2];
        let given = |revs: &[TrackRevision]| {
            let sp: Vec<_> = revs.iter().map(|r| revision_span(&chars, r)).collect();
            spans.map(|(a, b)| revisions_within(a, b, &sp, &free))
        };
        assert_eq!(given(&parts), [vec![0], vec![1]]);
        assert!(given(std::slice::from_ref(&r)).iter().all(Vec::is_empty));
        // nobody sent the first one
        let parts = shared_out(&second(0.9, 6.5, &[("K1ABC", 4.0)]), &chars, &spans);
        assert_eq!(text(&parts[0]), (0.9, 1.9, String::new()));
        assert_eq!(parts[1].ctx, "K1ABC");
        // of one transmission: all of the text
        let parts = shared_out(&r, &chars[..2], &spans);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].ctx, r.ctx);
    }

    #[test]
    fn a_text_that_is_shared_out_keeps_its_space_from_what_is_before_and_after() {
        // two transmissions of the engine in one of the tools: the second one begins and ends with a space
        let chars = [
            ch("T", 1.0, 0.9),
            ch("U", 1.4, 0.9),
            ch(" ", 2.9, 0.4),
            ch("E", 3.0, 0.4),
            ch("K", 3.3, 0.4),
            ch(" ", 3.4, 0.4),
            ch("R", 5.2, 0.9),
        ];
        let spaced = |words: &[(&str, f64)]| {
            let mut r = second(2.8, 5.0, words);
            r.ctx_tokens.insert(0, SPACE);
            r.ctx_times.insert(0, 2.8);
            r.ctx_tokens.push(SPACE);
            r.ctx_times.push(3.5);
            r
        };
        let shown = |r: &TrackRevision, spans: &[(f64, f64)]| {
            let parts = shared_out(r, &chars, spans);
            let all = apply_revisions(&chars, &parts.iter().collect::<Vec<_>>());
            decode(&all.iter().map(|c| c.token).collect::<Vec<_>>())
        };
        let r = spaced(&[("DE", 2.9), ("K", 3.3)]);
        assert_eq!(shown(&r, &[(0.5, 5.7)]), "TU DE K R");
        // nobody sent anything, and the words before and after are still two
        let mut none = r.clone();
        (none.ctx_tokens, none.ctx_times) = (vec![SPACE], vec![3.0]);
        assert_eq!(shown(&none, &[(0.5, 5.7)]), "TU R");
        // the space is there once, also when the text covers two transmissions of the tools
        let two = shared_out(&r, &chars, &[(0.5, 3.1), (3.2, 5.7)]);
        let text: Vec<&str> = two.iter().map(|p| p.ctx.as_str()).collect();
        assert_eq!(text, [" DE", "K "]);
    }

    #[test]
    fn the_times_of_the_characters_of_a_revision_are_those_of_the_file() {
        let ev = cw_engine::EngineEvent::Revision {
            channel: 0,
            t_start: 1.0,
            t_end: 2.0,
            raw: "TT".into(),
            ctx: "M".into(),
            alternatives: Vec::new(),
            raw_tokens: vec![21, 21],
            ctx_tokens: vec![14],
            ctx_times: vec![1.5],
            second: true,
            apart: false,
        };
        let e = file_event(ev, 100.0, 7).unwrap();
        let cw_engine::EngineEvent::Revision {
            channel,
            t_start,
            ctx_times,
            ..
        } = e.event
        else {
            panic!("{:?}", e.event);
        };
        assert_eq!((channel, e.track), (7, 7));
        assert!((t_start - 101.0).abs() < 1e-9 && (ctx_times[0] - 101.5).abs() < 1e-9);
    }

    /// T67.16: the final text of a track in the stream of the file: the times of the file, the number of the track, the callsigns numbered as its raw ones.
    #[test]
    fn the_final_text_of_a_track_has_the_times_of_the_file() {
        use cw_engine::EngineEvent as E;
        let call = cw_lang::CallCandidate {
            id: 3,
            text: "K1ABC".into(),
            min_conf: 1.0,
            mean_conf: 1.0,
            seen: 1,
            agree: 1,
            pos_conf: vec![1.0; 5],
            t_first: 1.0,
            t_last: 2.0,
            status: cw_lang::calltracker::CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 700.0,
            freq_max_hz: 700.0,
            channel: 0,
        };
        let raw = file_event(E::CallCandidate(call.clone()), 100.0, 7).unwrap();
        let E::CallCandidate(raw) = raw.event else {
            panic!("{:?}", raw.event);
        };
        let ev = E::FinalText {
            channel: 0,
            t: 3.5,
            chars: vec![ch("K", 1.0, 1.0)],
            calls: vec![call],
        };
        let e = file_event(ev, 100.0, 7).unwrap();
        assert!(e.track == 7 && (e.time_s - 103.5).abs() < 1e-9);
        let E::FinalText {
            channel,
            t,
            chars,
            calls,
        } = e.event
        else {
            panic!("{:?}", e.event);
        };
        assert!(channel == 7 && (t - 103.5).abs() < 1e-9);
        assert!((chars[0].time_s - 101.0).abs() < 1e-9);
        assert_eq!(calls, [raw]);
        assert_eq!((calls[0].id, calls[0].channel), (7 * 4096 + 3, 7));
    }

    #[test]
    fn a_revision_that_cannot_be_shared_out_stays_as_it_is() {
        let chars = [ch("T", 1.0, 0.4), ch("K", 4.0, 0.4)];
        let spans = [(0.5, 1.5), (3.5, 4.5)];
        let r = second(0.9, 6.5, &[("TEST", 1.0), ("K1ABC", 4.0)]);
        // one of the context, one without times, one that no transmission holds
        let context = TrackRevision {
            second: false,
            ..r.clone()
        };
        let untimed = TrackRevision {
            ctx_times: Vec::new(),
            ..r.clone()
        };
        for (r, spans) in [(&context, &spans[..]), (&untimed, &spans), (&r, &[])] {
            assert_eq!(shared_out(r, &chars, spans), std::slice::from_ref(r));
        }
        assert_eq!(shared_out(&r, &chars, &spans).len(), 2);
    }

    #[test]
    fn revisions_replace_the_characters_of_their_span() {
        let chars = [
            ch("C", 1.0, 0.9),
            ch("Q", 1.4, 0.9),
            ch(" ", 1.7, 1.0),
            ch("T", 3.0, 0.6),
            ch("X", 3.4, 0.4),
            ch(" ", 3.7, 1.0),
            ch("K", 6.0, 0.9),
        ];
        let r = rev(2.9, 3.5, "TEST");
        let out = apply_revisions(&chars, &[&r]);
        let text = cw_core::token::decode(&out.iter().map(|c| c.token).collect::<Vec<_>>());
        assert_eq!(text, "CQ TEST K");
        // the new characters take the mean confidence of the ones they replace
        let t = out.iter().find(|c| c.time_s == 2.9).unwrap();
        assert!((t.confidence - 0.5).abs() < 1e-6, "{}", t.confidence);
        // added spaces say nothing about the letters, which stay as they are
        let (x, y) = (chars[3].token, chars[4].token);
        for (ctx, spaces) in [(vec![SPACE, x, y], vec![0]), (vec![x, SPACE, y], vec![1])] {
            let r = TrackRevision {
                ctx_tokens: ctx,
                ..rev(2.9, 3.5, "TX")
            };
            let mut out = apply_revisions(&chars[3..5], &[&r]);
            for i in spaces {
                assert_eq!(out.remove(i).token, SPACE);
            }
            assert_eq!(out, chars[3..5]);
            // the second opinion judges them
            let judged = TrackRevision { second: true, ..r };
            let out = apply_revisions(&chars[3..5], &[&judged]);
            assert!(out.iter().all(|c| c.confidence > 0.999));
        }
        // no revision: the characters as they were
        assert_eq!(apply_revisions(&chars, &[]).len(), chars.len());
        // a part that nobody sent leaves two words
        let mut noise = second(1.3, 1.5, &[]);
        noise.raw = "Q".into();
        let out = apply_revisions(&[&chars[..2], &chars[3..4]].concat(), &[&noise]);
        let text = cw_core::token::decode(&out.iter().map(|c| c.token).collect::<Vec<_>>());
        assert_eq!(text, "C T");
    }

    #[test]
    fn text_raw_and_context_are_written_only_when_present() {
        let mut t = tx_line_for_test();
        let plain = serde_json::to_string(&t).unwrap();
        assert!(!plain.contains("text_raw"), "{plain}");
        t.text_raw = Some("CQ TEST".into());
        let with = serde_json::to_string(&t).unwrap();
        assert!(with.contains("\"text_raw\":\"CQ TEST\""), "{with}");
        // a line of an older file (no field) still reads
        let back: TxLine = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.text_raw, None);
    }

    #[test]
    fn an_old_header_reads_with_the_default_search_settings_and_another_setting_is_another_setup() {
        // a header written before T38.4 has none of the three fields
        let old: TxContext = serde_json::from_str(
            r#"{"profile":"general","lm":"lm.json","lm_weight":0.1,"call_bonus":4.0}"#,
        )
        .unwrap();
        assert_eq!((old.length_bonus, old.beam, old.n_best), (0.0, 16, 3));
        assert!(!old.lm_mode);
        let c = ContextConfig {
            lm_path: "lm.json".into(),
            scp_path: None,
            active_path: None,
            cty_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        assert!(old.same_setup(&TxContext::from_config(&c)));
        for other in [
            ContextConfig {
                length_bonus: 1.0,
                ..c.clone()
            },
            ContextConfig {
                beam: 64,
                n_best: 50,
                ..c.clone()
            },
            ContextConfig {
                n_best: 2,
                ..c.clone()
            },
            ContextConfig {
                lm_mode: true,
                ..c.clone()
            },
        ] {
            assert!(
                !old.same_setup(&TxContext::from_config(&other)),
                "{other:?}"
            );
        }
    }

    #[test]
    fn contexts_are_the_same_setup_whatever_the_counters_say() {
        let c = ContextConfig {
            lm_path: "lm.json".into(),
            scp_path: None,
            active_path: None,
            cty_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        let a = TxContext::from_config(&c);
        let b = TxContext {
            revised: 3,
            revisions_unmatched: 1,
            ..a.clone()
        };
        assert!(a.same_setup(&b));
        let other = TxContext {
            lm_weight: 0.2,
            ..a.clone()
        };
        assert!(!a.same_setup(&other));
    }

    #[test]
    fn the_context_header_names_the_profile_and_the_files() {
        let c = ContextConfig {
            lm_path: "models/lm-v1.json".into(),
            scp_path: Some("databases/MASTER.SCP".into()),
            active_path: None,
            cty_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::Dx {
                dx_call: Some("3Y0X".into()),
            },
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        let t = TxContext::from_config(&c);
        assert_eq!(t.profile, "DX (3Y0X)");
        assert_eq!(t.dx_call.as_deref(), Some("3Y0X"));
        assert_eq!(t.scp.as_deref(), Some("databases/MASTER.SCP"));
        assert_eq!(t.cty, None);
        let json = serde_json::to_string(&t).unwrap();
        assert!(!json.contains("\"cty\""), "{json}");
    }

    fn tx_line_for_test() -> TxLine {
        line(1, 0, 1.0, 2.0, 7e6, None, "CQ")
    }
}

#[cfg(test)]
mod memory_chain_tests {
    use super::*;

    fn tl(id: u32, t_first: f64, t_last: f64, bb_hz: f64) -> TrackLine {
        TrackLine {
            ev: "track".into(),
            id,
            t_first,
            t_last,
            bb_hz,
            bb_min_hz: bb_hz,
            bb_max_hz: bb_hz,
            rf_hz: None,
            snr_db_max: 10.0,
            snr_db_mean: 8.0,
            hits: 10,
            gaps: Vec::new(),
            moves: Vec::new(),
        }
    }

    fn chains(v: &[TrackLine]) -> Vec<Vec<usize>> {
        let refs: Vec<&TrackLine> = v.iter().collect();
        memory_chains(&refs)
    }

    #[test]
    fn a_track_that_starts_later_on_the_same_frequency_follows_it() {
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 40.0, 50.0, 1005.0)];
        assert_eq!(chains(&v), vec![vec![0, 1]]);
    }

    #[test]
    fn the_follower_starts_after_the_end_and_within_the_window() {
        // exactly MEMORY_WINDOW_S after the end: still a follower
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 620.0, 630.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0, 1]]);
        // 700 s after the end: no (the track after a long gap is decoded alone)
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 720.0, 730.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0], vec![1]]);
        // the windows of the two tracks would overlap (8 s = WINDOW_BEFORE_S + WINDOW_AFTER_S): no;
        // a little more than that: yes
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 28.0, 30.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0], vec![1]]);
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 28.5, 30.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0, 1]]);
        // a start that is not a number never links
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, f64::NAN, 30.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0], vec![1]]);
        // starts before the first one ends: no
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 15.0, 30.0, 1000.0)];
        assert_eq!(chains(&v), vec![vec![0], vec![1]]);
    }

    #[test]
    fn the_frequency_must_be_within_the_tracker_tolerance() {
        // 20 Hz is within MATCH_HZ, 50 Hz is not (a neighbour on another frequency)
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 40.0, 50.0, 1020.0)];
        assert_eq!(chains(&v), vec![vec![0, 1]]);
        let v = [tl(1, 10.0, 20.0, 1000.0), tl(2, 40.0, 50.0, 1050.0)];
        assert_eq!(chains(&v), vec![vec![0], vec![1]]);
    }

    #[test]
    fn the_nearest_follower_in_time_wins_and_the_chain_goes_on() {
        // A ends at 20 s: C starts 10 s after it, B 30 s after it; C then leads to B (15 s later)
        let v = [
            tl(1, 10.0, 20.0, 1000.0),
            tl(2, 50.0, 60.0, 1000.0),
            tl(3, 30.0, 35.0, 1000.0),
        ];
        assert_eq!(chains(&v), vec![vec![0, 2, 1]]);
    }

    #[test]
    fn equal_gaps_go_to_the_nearer_frequency_then_the_lower_id() {
        let v = [
            tl(1, 10.0, 20.0, 1000.0),
            tl(2, 30.0, 40.0, 1015.0),
            tl(3, 30.0, 40.0, 1005.0),
        ];
        assert_eq!(chains(&v), vec![vec![0, 2], vec![1]]);
        let v = [
            tl(1, 10.0, 20.0, 1000.0),
            tl(7, 30.0, 40.0, 1000.0),
            tl(3, 30.0, 40.0, 1000.0),
        ];
        assert_eq!(chains(&v), vec![vec![0, 2], vec![1]]);
    }

    #[test]
    fn a_track_has_one_follower_and_one_predecessor() {
        // A1 ends first and takes the follower B; A2 ends later and gets none
        let v = [
            tl(1, 10.0, 20.0, 1000.0),
            tl(2, 12.0, 22.0, 1000.0),
            tl(3, 30.0, 40.0, 1000.0),
        ];
        assert_eq!(chains(&v), vec![vec![0, 2], vec![1]]);
    }

    #[test]
    fn a_header_says_whether_there_was_a_second_opinion() {
        let c = crate::trackdec::second_tests::context().config().clone();
        let with = TxContext::from_config(&c);
        let lm = with.second_lm.as_deref().unwrap();
        assert!(lm.ends_with(cw_engine::SECOND_LM_FILE), "{lm}");
        let mut parts = c.clone();
        parts.second.as_mut().unwrap().in_parts = true;
        let parts = TxContext::from_config(&parts);
        let without = TxContext::from_config(&ContextConfig { second: None, ..c });
        assert!(parts.second_parts && !parts.same_setup(&with));
        assert!(with.same_setup(&with) && !with.same_setup(&without));
        let json = |c: &TxContext| serde_json::to_string(c).unwrap();
        // nothing is written without one: the results stay the same bytes
        assert!(!json(&without).contains("second"));
        assert!(!json(&with).contains("second_parts"));
        for c in [&with, &without, &parts] {
            assert_eq!(&serde_json::from_str::<TxContext>(&json(c)).unwrap(), c);
        }
    }

    #[test]
    fn a_header_names_the_callsigns_of_ordinary_traffic_when_they_are_used() {
        let mut c = crate::trackdec::second_tests::context().config().clone();
        let without = TxContext::from_config(&c);
        // without a callsign book the list is not used
        c.active_path = Some("data/active-calls.txt".into());
        assert_eq!(TxContext::from_config(&c), without);
        c.scp_path = Some("data/MASTER.SCP".into());
        let with = TxContext::from_config(&c);
        assert_eq!(with.active_calls.as_deref(), Some("data/active-calls.txt"));
        c.profile = ContextProfile::Dx { dx_call: None };
        assert_eq!(TxContext::from_config(&c).active_calls, None);
        let json = |c: &TxContext| serde_json::to_string(c).unwrap();
        // nothing is written without it: the results stay the same bytes
        assert!(!json(&without).contains("active"));
        assert_eq!(
            serde_json::from_str::<TxContext>(&json(&with)).unwrap(),
            with
        );
        assert!(!with.same_setup(&TxContext {
            active_calls: None,
            ..with.clone()
        }));
    }

    #[test]
    fn a_header_without_the_memory_field_reads_as_memory_off() {
        let old =
            r#"{"profile":"general","lm":"models/lm-v1.json","lm_weight":0.1,"call_bonus":4.0}"#;
        let c: TxContext = serde_json::from_str(old).unwrap();
        assert!(!c.memory);
        let on = TxContext {
            memory: true,
            ..c.clone()
        };
        assert!(!on.same_setup(&c));
        assert!(on.same_setup(&on));
    }
}
