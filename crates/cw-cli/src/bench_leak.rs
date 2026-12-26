//! `cw-cli bench --suite leak-v1` (T26.3, phase 1): adjacent copies of a strong station.
//!
//! The decoder runs in `Multi` mode (8 channels, the `cw-cli decode` and app default). Per clip
//! the engine's characters are grouped by channel and every channel is classified from its text
//! alone, against the references of the strong and the weak station (SPEC §15.12):
//!
//! * the characters of a channel (spaces dropped) are aligned by minimal edit distance with the
//!   reference characters whose time lies within [`LEAK_WINDOW_S`] of the channel's characters;
//!   `m` is the share of the channel's characters that are matched with an equal reference
//!   character;
//! * a channel with at least [`LEAK_MIN_CHARS`] characters is `S` (strong) when `m_strong >=
//!   LEAK_MATCH` and `m_strong > m_weak`, `W` (weak) in the mirrored case, otherwise `O`; a
//!   shorter one is `T` (tiny);
//! * of the `S` channels, one is a **leak** when another `S` channel overlaps it in character time
//!   for at least [`LEAK_OVERLAP_S`] seconds and ranks before it (smaller distance of the opening
//!   frequency from the strong station's tone, then smaller id). The same rule on `W` channels
//!   counts duplicates of the weak station (`weak_dup`), which are not leaks.
//!
//! Besides the scores, every channel gets features a decoder could see without the references:
//! the text similarity with the best overlapping neighbour channel (same alignment, neighbour's
//! characters instead of the reference), the distance of the two channels, the difference of the
//! detector tracks' levels, whether both read the same track, the confidence, the speed, the
//! lifetime and the onset relative to the strong station. They go to `--dump-clips` and describe,
//! never change, the decoding. The measures come from decoded characters and events
//! (`analyse`, `measure`), so they are deterministic and testable on hand-made channels.

use crate::bench_pileup::MULTI_CHANNELS;
use crate::cmd_bench::{git_commit, parallel, BenchArgs};
use anyhow::{anyhow, bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, CerAccum};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::leak::{leak_cells, leak_clip, weak_spans, LeakCell, LeakKind, LEAK_CLIPS, LEAK_SEED};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// Samples per `push_audio` call (32 ms at 8 kHz).
const CHUNK: usize = 256;
/// A snapshot of the channels and the detector tracks every this many chunks (0.512 s).
const SNAP_EVERY: usize = 16;
/// A channel reads a detector track when the track is within this distance of its frequency.
const TRACK_TOL_HZ: f64 = 6.0;

/// Fewest non-space characters of a channel that is classified (`S`/`W`/`O`); fewer = `T`.
pub(crate) const LEAK_MIN_CHARS: usize = 8;
/// Share of a channel's characters that must match a reference to take its class.
pub(crate) const LEAK_MATCH: f64 = 0.5;
/// Reference characters this far (seconds) outside a channel's character times are compared too.
pub(crate) const LEAK_WINDOW_S: f64 = 3.0;
/// Two `S` channels that overlap in character time for this long (seconds) are copies.
pub(crate) const LEAK_OVERLAP_S: f64 = 2.0;
/// Fewest characters of a channel that gets a neighbour feature.
const NB_MIN_CHARS: usize = 4;
/// Characters of the early-similarity feature (`m_strong12`).
const EARLY_CHARS: usize = 12;
/// Prefix lengths (characters) of the early neighbour similarity and their latency.
pub(crate) const EARLY_KS: [usize; 4] = [8, 12, 16, 24];

/// A character with its time span (a decoded character has `t0 == t1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TChar {
    pub(crate) c: char,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
}

/// What a clip is scored against.
pub(crate) struct Truth {
    pub(crate) f_strong: f64,
    pub(crate) f_weak: Option<f64>,
    pub(crate) strong: Vec<TChar>,
    pub(crate) weak: Vec<TChar>,
    pub(crate) strong_text: String,
    pub(crate) weak_text: Option<String>,
    pub(crate) strong_call: String,
    pub(crate) weak_call: Option<String>,
    /// Start of the strong station's first character.
    pub(crate) strong_t0: f64,
}

/// One snapshot of a channel (every [`SNAP_EVERY`] chunks).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snap {
    pub(crate) k: u32,
    pub(crate) freq_hz: f64,
    pub(crate) wpm: Option<f32>,
    /// Id and level (dB) of the detector track the channel reads.
    pub(crate) track: Option<(u32, f32)>,
}

/// A channel as the engine events show it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChanRec {
    pub(crate) id: u32,
    pub(crate) open_freq: f64,
    pub(crate) open_s: f64,
    pub(crate) close_s: Option<f64>,
    pub(crate) chars: Vec<DecodedChar>,
    pub(crate) snaps: Vec<Snap>,
    /// Stream time at which the copy guard silenced the channel, and its partner (T26.3).
    pub(crate) muted: Option<(f64, u32)>,
    /// Stream time at which the interference guard silenced the channel (T31.2).
    pub(crate) qrn_muted: Option<f64>,
    /// The interference guard's decision on the channel, fired or not (T31.2).
    pub(crate) qrn_dec: Option<cw_engine::QrnDecision>,
}

/// Detector tracks of every snapshot: (id, frequency, level in dB).
pub(crate) type TrackSnap = Vec<(u32, f64, f32)>;

/// Class of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Strong,
    Weak,
    Other,
    Tiny,
}

impl Class {
    fn name(self) -> &'static str {
        match self {
            Class::Strong => "S",
            Class::Weak => "W",
            Class::Other => "O",
            Class::Tiny => "T",
        }
    }
}

/// A channel with its scores and features.
#[derive(Clone, Debug)]
pub(crate) struct ChanFeat {
    pub(crate) id: u32,
    /// The copy guard silenced the channel at this stream time (T26.3); not part of any measure.
    pub(crate) muted: Option<(f64, u32)>,
    pub(crate) class: Class,
    pub(crate) leak: bool,
    pub(crate) weak_dup: bool,
    pub(crate) open_freq: f64,
    pub(crate) end_freq: f64,
    pub(crate) open_s: f64,
    pub(crate) close_s: Option<f64>,
    pub(crate) first_s: f64,
    pub(crate) last_s: f64,
    pub(crate) n_chars: usize,
    pub(crate) text: String,
    pub(crate) conf_mean: Option<f64>,
    pub(crate) wpm_mean: Option<f64>,
    pub(crate) m_strong: f64,
    pub(crate) m_weak: f64,
    pub(crate) m_strong12: Option<f64>,
    /// Time of the `EARLY_KS[i]`-th character minus the opening time of the channel.
    pub(crate) t_k: [Option<f64>; 4],
    pub(crate) lag_strong: Option<f64>,
    pub(crate) d_strong_open: f64,
    pub(crate) d_weak_open: Option<f64>,
    pub(crate) onset_s: f64,
    pub(crate) trk_snr: Option<f64>,
    pub(crate) lvl_vs_strong: Option<f64>,
    pub(crate) nb: Option<Neighbour>,
}

/// The overlapping channel whose text is most similar to a channel's.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Neighbour {
    pub(crate) id: u32,
    pub(crate) sim: f64,
    pub(crate) df_open: f64,
    pub(crate) df_end: f64,
    pub(crate) lvl: Option<f64>,
    pub(crate) shared_track: Option<f64>,
    pub(crate) older: bool,
    pub(crate) overlap_s: f64,
    /// Similarity of the first `EARLY_KS[i]` characters of the channel with the neighbour.
    pub(crate) sim_k: [Option<f64>; 4],
}

/// For every character of `dec`, the index of the character of `reference` it is matched with
/// (an equal character in the minimal edit alignment), or `None`. Ties are resolved towards the
/// diagonal, then the reference character left out, so the result is deterministic.
pub(crate) fn align(reference: &[char], dec: &[char]) -> Vec<Option<usize>> {
    let (n, m) = (reference.len(), dec.len());
    let w = m + 1;
    let mut d = vec![0u32; (n + 1) * w];
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j as u32;
    }
    for i in 1..=n {
        d[i * w] = i as u32;
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + u32::from(reference[i - 1] != dec[j - 1]);
            d[i * w + j] = sub.min(d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1);
        }
    }
    let mut out = vec![None; m];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = d[i * w + j];
        let eq = reference[i - 1] == dec[j - 1];
        if here == d[(i - 1) * w + j - 1] + u32::from(!eq) {
            if eq {
                out[j - 1] = Some(i - 1);
            }
            i -= 1;
            j -= 1;
        } else if here == d[(i - 1) * w + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out
}

/// Result of comparing a channel's characters with a reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Match {
    /// Share of the channel's characters matched with an equal reference character.
    pub(crate) frac: f64,
    /// Median of (channel character time - matched reference character end), seconds.
    pub(crate) lag_med: Option<f64>,
}

/// Compares `dec` (time-ordered) with the characters of `reference` that lie within
/// [`LEAK_WINDOW_S`] of the span of `dec`.
pub(crate) fn window_match(dec: &[TChar], reference: &[TChar]) -> Match {
    let (Some(first), Some(last)) = (dec.first(), dec.last()) else {
        return Match {
            frac: 0.0,
            lag_med: None,
        };
    };
    let win: Vec<&TChar> = reference
        .iter()
        .filter(|r| r.t1 >= first.t0 - LEAK_WINDOW_S && r.t0 <= last.t1 + LEAK_WINDOW_S)
        .collect();
    let rc: Vec<char> = win.iter().map(|r| r.c).collect();
    let dc: Vec<char> = dec.iter().map(|d| d.c).collect();
    let al = align(&rc, &dc);
    let mut lags: Vec<f64> = al
        .iter()
        .enumerate()
        .filter_map(|(j, a)| a.map(|i| dec[j].t0 - win[i].t1))
        .collect();
    let frac = lags.len() as f64 / dec.len() as f64;
    lags.sort_by(f64::total_cmp);
    let lag_med = (!lags.is_empty()).then(|| lags[lags.len() / 2]);
    Match { frac, lag_med }
}

pub(crate) fn tchars(chars: &[DecodedChar]) -> Vec<TChar> {
    chars
        .iter()
        .filter(|c| c.token != SPACE)
        .flat_map(|c| {
            chars_to_string(std::slice::from_ref(c))
                .chars()
                .filter(|x| *x != ' ')
                .map(|x| TChar {
                    c: x,
                    t0: c.time_s,
                    t1: c.time_s,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn mean(v: impl Iterator<Item = f64>) -> Option<f64> {
    let (s, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    (n > 0).then_some(s / n as f64)
}

fn nearest_track(tracks: &TrackSnap, freq_hz: f64) -> Option<(u32, f32)> {
    tracks
        .iter()
        .filter(|t| (t.1 - freq_hz).abs() <= TRACK_TOL_HZ)
        .min_by(|a, b| (a.1 - freq_hz).abs().total_cmp(&(b.1 - freq_hz).abs()))
        .map(|t| (t.0, t.2))
}

/// Classify the channels of a clip and compute their features.
pub(crate) fn analyse(chans: &[ChanRec], tracks: &[TrackSnap], truth: &Truth) -> Vec<ChanFeat> {
    let texts: Vec<Vec<TChar>> = chans.iter().map(|c| tchars(&c.chars)).collect();
    let mut out: Vec<ChanFeat> = Vec::new();
    for (c, tc) in chans.iter().zip(&texts) {
        let n = tc.len();
        let (ms, mw) = (
            window_match(tc, &truth.strong),
            window_match(tc, &truth.weak),
        );
        let class = if n < LEAK_MIN_CHARS {
            Class::Tiny
        } else if ms.frac >= LEAK_MATCH && ms.frac > mw.frac {
            Class::Strong
        } else if mw.frac >= LEAK_MATCH && mw.frac > ms.frac {
            Class::Weak
        } else {
            Class::Other
        };
        let early =
            (n >= EARLY_CHARS).then(|| window_match(&tc[..EARLY_CHARS], &truth.strong).frac);
        let confs = c
            .chars
            .iter()
            .filter(|x| x.token != SPACE)
            .map(|x| f64::from(x.confidence));
        let trk: Vec<Option<(u32, f32)>> = c.snaps.iter().map(|s| s.track).collect();
        let lvl_vs_strong = mean(c.snaps.iter().filter_map(|s| {
            let mine = s.track?;
            let st = nearest_track(tracks.get(s.k as usize)?, truth.f_strong)?;
            Some(f64::from(mine.1 - st.1))
        }));
        out.push(ChanFeat {
            id: c.id,
            muted: c.muted,
            class,
            leak: false,
            weak_dup: false,
            open_freq: c.open_freq,
            end_freq: c.snaps.last().map_or(c.open_freq, |s| s.freq_hz),
            open_s: c.open_s,
            close_s: c.close_s,
            first_s: tc.first().map_or(f64::NAN, |x| x.t0),
            last_s: tc.last().map_or(f64::NAN, |x| x.t1),
            n_chars: n,
            text: chars_to_string(&c.chars),
            conf_mean: mean(confs),
            wpm_mean: mean(c.snaps.iter().filter_map(|s| s.wpm.map(f64::from))),
            m_strong: ms.frac,
            m_weak: mw.frac,
            m_strong12: early,
            t_k: EARLY_KS.map(|k| tc.get(k - 1).map(|x| x.t0 - c.open_s)),
            lag_strong: ms.lag_med,
            d_strong_open: c.open_freq - truth.f_strong,
            d_weak_open: truth.f_weak.map(|f| c.open_freq - f),
            onset_s: c.open_s - truth.strong_t0,
            trk_snr: mean(trk.iter().flatten().map(|t| f64::from(t.1))),
            lvl_vs_strong,
            nb: None,
        });
    }
    mark_copies(&mut out, truth);
    let nbs: Vec<Option<Neighbour>> = (0..out.len())
        .map(|i| best_neighbour(i, &out, chans, &texts))
        .collect();
    for (f, nb) in out.iter_mut().zip(nbs) {
        f.nb = nb;
    }
    out
}

fn overlap(a: &ChanFeat, b: &ChanFeat) -> f64 {
    if a.first_s.is_nan() || b.first_s.is_nan() {
        return 0.0;
    }
    (a.last_s.min(b.last_s) - a.first_s.max(b.first_s)).max(0.0)
}

/// Sets `leak` and `weak_dup` by the rule of the module documentation.
fn mark_copies(feats: &mut [ChanFeat], truth: &Truth) {
    for (class, anchor) in [
        (Class::Strong, Some(truth.f_strong)),
        (Class::Weak, truth.f_weak),
    ] {
        let Some(anchor) = anchor else { continue };
        let rank = |f: &ChanFeat| ((f.open_freq - anchor).abs(), f.id);
        let idx: Vec<usize> = (0..feats.len())
            .filter(|&i| feats[i].class == class)
            .collect();
        let copies: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&a| {
                idx.iter().any(|&b| {
                    b != a
                        && overlap(&feats[a], &feats[b]) >= LEAK_OVERLAP_S
                        && rank(&feats[b]).partial_cmp(&rank(&feats[a]))
                            == Some(std::cmp::Ordering::Less)
                })
            })
            .collect();
        for i in copies {
            if class == Class::Strong {
                feats[i].leak = true;
            } else {
                feats[i].weak_dup = true;
            }
        }
    }
}

/// The channel overlapping `i` (at least [`LEAK_OVERLAP_S`]) whose text is most similar.
fn best_neighbour(
    i: usize,
    feats: &[ChanFeat],
    chans: &[ChanRec],
    texts: &[Vec<TChar>],
) -> Option<Neighbour> {
    if texts[i].len() < NB_MIN_CHARS {
        return None;
    }
    let mut best: Option<(f64, usize, f64)> = None;
    for j in 0..feats.len() {
        if j == i || texts[j].is_empty() {
            continue;
        }
        let ov = overlap(&feats[i], &feats[j]);
        if ov < LEAK_OVERLAP_S {
            continue;
        }
        let sim = window_match(&texts[i], &texts[j]).frac;
        if best.is_none_or(|b| sim > b.0) {
            best = Some((sim, j, ov));
        }
    }
    let (sim, j, ov) = best?;
    let (a, b) = (&chans[i], &chans[j]);
    let common: Vec<(&Snap, &Snap)> = a
        .snaps
        .iter()
        .filter_map(|x| b.snaps.iter().find(|y| y.k == x.k).map(|y| (x, y)))
        .collect();
    let df_end = mean(common.iter().map(|(x, y)| (x.freq_hz - y.freq_hz).abs()))
        .unwrap_or_else(|| (feats[i].end_freq - feats[j].end_freq).abs());
    let lvl = mean(
        common
            .iter()
            .filter_map(|(x, y)| Some(f64::from(x.track?.1 - y.track?.1))),
    );
    let both: Vec<bool> = common
        .iter()
        .filter_map(|(x, y)| Some(x.track?.0 == y.track?.0))
        .collect();
    Some(Neighbour {
        id: b.id,
        sim,
        df_open: (a.open_freq - b.open_freq).abs(),
        df_end,
        lvl,
        shared_track: (!both.is_empty())
            .then(|| both.iter().filter(|&&x| x).count() as f64 / both.len() as f64),
        older: b.open_s < a.open_s || (b.open_s == a.open_s && b.id < a.id),
        overlap_s: ov,
        sim_k: EARLY_KS
            .map(|k| (texts[i].len() >= k).then(|| window_match(&texts[i][..k], &texts[j]).frac)),
    })
}

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LeakMeasure {
    pub(crate) clips: u64,
    pub(crate) audio_s: f64,
    /// Channels opened, and by class.
    pub(crate) channels: u64,
    pub(crate) s_channels: u64,
    pub(crate) w_channels: u64,
    pub(crate) o_channels: u64,
    pub(crate) t_channels: u64,
    /// Channels that decoded no character at all (a track on noise).
    pub(crate) silent_channels: u64,
    /// Leak channels, their characters, clips with at least one leak channel.
    pub(crate) leak_channels: u64,
    pub(crate) leak_chars: u64,
    pub(crate) leak_clips: u64,
    /// Duplicates of the weak station (not leaks).
    pub(crate) weak_dups: u64,
    /// Characters of `O` and `T` channels (false characters in an empty spectrum).
    pub(crate) other_chars: u64,
    /// Strong station: reference characters (no spaces), errors of the text of its non-leak `S`
    /// channels, clips, clips in which its callsign is a token of some channel.
    pub(crate) strong_ref: u64,
    pub(crate) strong_err: u64,
    pub(crate) strong_clips: u64,
    pub(crate) strong_call_found: u64,
    /// The same for the weak station (pair cells only).
    pub(crate) weak_ref: u64,
    pub(crate) weak_err: u64,
    pub(crate) weak_clips: u64,
    pub(crate) weak_call_found: u64,
}

macro_rules! add_fields {
    ($s:ident, $o:ident, $($f:ident),*) => { $( $s.$f += $o.$f; )* };
}

impl LeakMeasure {
    pub(crate) fn add(&mut self, o: &LeakMeasure) {
        add_fields!(
            self,
            o,
            clips,
            audio_s,
            channels,
            s_channels,
            w_channels,
            o_channels,
            t_channels,
            silent_channels,
            leak_channels,
            leak_chars,
            leak_clips,
            weak_dups,
            other_chars,
            strong_ref,
            strong_err,
            strong_clips,
            strong_call_found,
            weak_ref,
            weak_err,
            weak_clips,
            weak_call_found
        );
    }

    fn ratio(num: u64, den: u64) -> Option<f64> {
        (den > 0).then_some(num as f64 / den as f64)
    }

    fn per_min(&self, n: u64) -> f64 {
        n as f64 * 60.0 / self.audio_s.max(1e-9)
    }

    pub(crate) fn strong_cer(&self) -> Option<f64> {
        Self::ratio(self.strong_err, self.strong_ref)
    }

    pub(crate) fn weak_cer(&self) -> Option<f64> {
        Self::ratio(self.weak_err, self.weak_ref)
    }

    pub(crate) fn weak_recall(&self) -> Option<f64> {
        Self::ratio(self.weak_call_found, self.weak_clips)
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        json!({
            "clips": self.clips, "audio_s": self.audio_s,
            "channels": self.channels, "channels_per_clip": self.channels as f64 / self.clips.max(1) as f64,
            "channels_s": self.s_channels, "channels_w": self.w_channels,
            "channels_o": self.o_channels, "channels_t": self.t_channels,
            "channels_silent": self.silent_channels,
            "leak_channels": self.leak_channels,
            "leak_channels_per_clip": self.leak_channels as f64 / self.clips.max(1) as f64,
            "leak_channels_per_min": self.per_min(self.leak_channels),
            "leak_clips": self.leak_clips,
            "leak_chars": self.leak_chars, "leak_chars_per_min": self.per_min(self.leak_chars),
            "weak_dup_channels": self.weak_dups,
            "other_chars": self.other_chars, "other_chars_per_min": self.per_min(self.other_chars),
            "strong_ref_chars": self.strong_ref, "strong_err": self.strong_err,
            "strong_cer": self.strong_cer(),
            "strong_clips": self.strong_clips, "strong_call_found": self.strong_call_found,
            "weak_ref_chars": self.weak_ref, "weak_err": self.weak_err, "weak_cer": self.weak_cer(),
            "weak_clips": self.weak_clips, "weak_call_found": self.weak_call_found,
            "weak_recall": self.weak_recall(),
        })
    }
}

fn join_text(feats: &[&ChanFeat]) -> String {
    let mut v: Vec<&&ChanFeat> = feats.iter().collect();
    v.sort_by(|a, b| a.first_s.total_cmp(&b.first_s).then(a.id.cmp(&b.id)));
    v.iter()
        .map(|f| f.text.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

fn has_token(text: &str, call: &str) -> bool {
    text.split_whitespace().any(|t| t == call)
}

/// Score a clip from its classified channels.
pub(crate) fn measure(feats: &[ChanFeat], truth: &Truth, audio_s: f64) -> LeakMeasure {
    let mut m = LeakMeasure {
        clips: 1,
        audio_s,
        channels: feats.len() as u64,
        ..LeakMeasure::default()
    };
    for f in feats {
        match f.class {
            Class::Strong => m.s_channels += 1,
            Class::Weak => m.w_channels += 1,
            Class::Other => m.o_channels += 1,
            Class::Tiny => m.t_channels += 1,
        }
        m.silent_channels += u64::from(f.n_chars == 0);
        if matches!(f.class, Class::Other | Class::Tiny) {
            m.other_chars += f.n_chars as u64;
        }
        if f.leak {
            m.leak_channels += 1;
            m.leak_chars += f.n_chars as u64;
        }
        m.weak_dups += u64::from(f.weak_dup);
    }
    m.leak_clips = u64::from(m.leak_channels > 0);
    if !truth.strong_call.is_empty() {
        let home: Vec<&ChanFeat> = feats
            .iter()
            .filter(|f| f.class == Class::Strong && !f.leak)
            .collect();
        let mut acc = CerAccum::default();
        acc.add_no_space(&truth.strong_text, &join_text(&home));
        m.strong_ref = acc.ref_len;
        m.strong_err = acc.errors;
        m.strong_clips = 1;
        m.strong_call_found =
            u64::from(feats.iter().any(|f| has_token(&f.text, &truth.strong_call)));
    }
    if let (Some(wt), Some(wc)) = (&truth.weak_text, &truth.weak_call) {
        let home: Vec<&ChanFeat> = feats
            .iter()
            .filter(|f| f.class == Class::Weak && !f.weak_dup)
            .collect();
        let mut acc = CerAccum::default();
        acc.add_no_space(wt, &join_text(&home));
        m.weak_ref = acc.ref_len;
        m.weak_err = acc.errors;
        m.weak_clips = 1;
        m.weak_call_found = u64::from(feats.iter().any(|f| has_token(&f.text, wc)));
    }
    m
}

/// Decode audio in `Multi` mode; returns the channels, the detector tracks of every snapshot and
/// the decode time in seconds.
pub(crate) fn decode_channels(
    audio: &[f32],
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<(Vec<ChanRec>, Vec<TrackSnap>, f64)> {
    let (chans, tracks, _, dt) = decode_channels_ex(audio, decoder, afc_capture, false)?;
    Ok((chans, tracks, dt))
}

/// Channels, detector-track snapshots, per-channel envelope levels and decode seconds.
pub(crate) type DecodedChannels = (Vec<ChanRec>, Vec<TrackSnap>, Vec<Vec<f32>>, f64);

/// [`decode_channels`] that can also return, per channel (same order), the level of the
/// feature `idx 1` (`4 * feat`, SPEC §8.4: the power of the channel's own bin in a 32 ms window
/// against the noise reference, natural log) of every 4 ms frame. With `capture_levels` false the
/// lists are empty and the engine does exactly what `decode_channels` made it do (the
/// `Features` events change no other event).
pub(crate) fn decode_channels_ex(
    audio: &[f32],
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
    capture_levels: bool,
) -> Result<DecodedChannels> {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Multi {
            max_channels: MULTI_CHANNELS,
        },
        decoder: decoder.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: capture_levels,
        context: None,
    })
    .map_err(|e| anyhow!("{e}"))?;
    if let Some(on) = afc_capture {
        e.set_afc_capture(on);
    }
    crate::engine_args::apply_bench_prosign_rule(&mut e);
    crate::engine_args::apply_bench_copy_guard(&mut e);
    crate::engine_args::apply_bench_qrn_guard(&mut e);
    let t0 = Instant::now();
    let mut chans: Vec<ChanRec> = Vec::new();
    let mut tracks: Vec<TrackSnap> = Vec::new();
    let mut levels: Vec<Vec<f32>> = Vec::new();
    let mut ev = Vec::new();
    let take = |ev: &mut Vec<EngineEvent>, chans: &mut Vec<ChanRec>, levels: &mut Vec<Vec<f32>>| {
        for x in ev.drain(..) {
            match x {
                EngineEvent::ChannelOpened {
                    channel,
                    freq_hz,
                    time_s,
                } => {
                    chans.push(ChanRec {
                        id: channel,
                        open_freq: freq_hz,
                        open_s: time_s,
                        close_s: None,
                        chars: Vec::new(),
                        snaps: Vec::new(),
                        muted: None,
                        qrn_muted: None,
                        qrn_dec: None,
                    });
                    levels.push(Vec::new());
                }
                EngineEvent::Features { channel, frames } => {
                    if let Some(i) = chans
                        .iter()
                        .rposition(|c| c.id == channel && c.close_s.is_none())
                    {
                        levels[i].extend(frames.iter().map(|f| 4.0 * f[1]));
                    }
                }
                EngineEvent::ChannelClosed { channel, time_s } => {
                    if let Some(c) = chans
                        .iter_mut()
                        .rev()
                        .find(|c| c.id == channel && c.close_s.is_none())
                    {
                        c.close_s = Some(time_s);
                    }
                }
                EngineEvent::Char { channel, ch } => {
                    if let Some(c) = chans
                        .iter_mut()
                        .rev()
                        .find(|c| c.id == channel && c.close_s.is_none())
                    {
                        c.chars.push(ch);
                    }
                }
                _ => {}
            }
        }
    };
    for (n, b) in audio.chunks(CHUNK).enumerate() {
        e.push_audio(b, &mut ev);
        take(&mut ev, &mut chans, &mut levels);
        if n % SNAP_EVERY == 0 {
            let k = tracks.len() as u32;
            let snap: TrackSnap = e
                .tracks()
                .iter()
                .filter(|t| t.confirmed)
                .map(|t| (t.id, t.freq_hz, t.snr_db))
                .collect();
            for ci in e.channels() {
                let track = nearest_track(&snap, ci.freq_hz);
                if let Some(c) = chans
                    .iter_mut()
                    .rev()
                    .find(|c| c.id == ci.channel && c.close_s.is_none())
                {
                    c.snaps.push(Snap {
                        k,
                        freq_hz: ci.freq_hz,
                        wpm: ci.wpm,
                        track,
                    });
                }
            }
            tracks.push(snap);
        }
    }
    e.finish(&mut ev);
    take(&mut ev, &mut chans, &mut levels);
    for m in e.copy_guard_muted() {
        if let Some(c) = chans.iter_mut().rev().find(|c| c.id == m.channel) {
            c.muted = Some((m.time_s, m.partner));
        }
    }
    for m in e.qrn_guard_muted() {
        if let Some(c) = chans.iter_mut().rev().find(|c| c.id == m.channel) {
            c.qrn_muted = Some(m.time_s);
        }
    }
    for d in e.qrn_guard_decisions() {
        if let Some(c) = chans.iter_mut().rev().find(|c| c.id == d.channel) {
            c.qrn_dec = Some(*d);
        }
    }
    Ok((chans, tracks, levels, t0.elapsed().as_secs_f64()))
}

fn truth_of(sc: &cw_sim::scenario::Scenario, labels: &cw_sim::scenario::Labels) -> Truth {
    let span = |s: &cw_sim::keying::CharSpan| {
        cw_core::token::decode(&[s.token])
            .chars()
            .filter(|c| *c != ' ')
            .map(|c| TChar {
                c,
                t0: s.t_start,
                t1: s.t_end,
            })
            .collect::<Vec<_>>()
    };
    let strong: Vec<TChar> = labels.chars.iter().flat_map(span).collect();
    let weak: Vec<TChar> = weak_spans(sc)
        .unwrap_or_default()
        .iter()
        .flat_map(span)
        .collect();
    Truth {
        f_strong: sc.primary.tx.freq_hz,
        f_weak: sc.qrm.first().map(|q| q.station.tx.freq_hz),
        strong_t0: labels.chars.first().map_or(sc.lead_in_s, |c| c.t_start),
        strong,
        weak,
        strong_text: labels.text.clone(),
        weak_text: sc.qrm.first().map(|q| q.station.text.clone()),
        strong_call: sc.callsigns.first().cloned().unwrap_or_default(),
        weak_call: sc.callsigns.get(1).cloned(),
    }
}

struct ClipResult {
    m: LeakMeasure,
    feats: Vec<ChanFeat>,
    truth: Truth,
    audio_s: f64,
    decode_s: f64,
}

fn run_clip(
    cell: &LeakCell,
    clip: u32,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<ClipResult> {
    let (sc, audio, labels) = leak_clip(cell, clip);
    let truth = truth_of(&sc, &labels);
    let (chans, tracks, dt) = decode_channels(&audio, decoder, afc_capture)?;
    let feats = analyse(&chans, &tracks, &truth);
    let m = measure(&feats, &truth, labels.duration_s);
    Ok(ClipResult {
        m,
        feats,
        truth,
        audio_s: labels.duration_s,
        decode_s: dt,
    })
}

fn opt(v: Option<f64>) -> serde_json::Value {
    match v {
        Some(x) if x.is_finite() => json!((x * 1e4).round() / 1e4),
        _ => serde_json::Value::Null,
    }
}

fn r3(x: f64) -> serde_json::Value {
    opt(Some(x))
}

fn feat_json(f: &ChanFeat) -> serde_json::Value {
    let mut v = json!({
        "id": f.id, "class": f.class.name(), "leak": f.leak, "weak_dup": f.weak_dup,
        "open_freq": r3(f.open_freq), "end_freq": r3(f.end_freq),
        "open_s": r3(f.open_s), "close_s": opt(f.close_s),
        "first_s": opt(Some(f.first_s)), "last_s": opt(Some(f.last_s)),
        "n_chars": f.n_chars, "conf_mean": opt(f.conf_mean), "wpm_mean": opt(f.wpm_mean),
        "m_strong": r3(f.m_strong), "m_weak": r3(f.m_weak), "m_strong12": opt(f.m_strong12),
        "t_k": f.t_k.iter().map(|x| opt(*x)).collect::<Vec<_>>(),
        "lag_strong": opt(f.lag_strong),
        "d_strong_open": r3(f.d_strong_open), "d_weak_open": opt(f.d_weak_open),
        "onset_s": r3(f.onset_s), "trk_snr": opt(f.trk_snr), "lvl_vs_strong": opt(f.lvl_vs_strong),
        "nb": f.nb.as_ref().map(|n| json!({
            "id": n.id, "sim": r3(n.sim), "df_open": r3(n.df_open), "df_end": r3(n.df_end),
            "lvl": opt(n.lvl), "shared_track": opt(n.shared_track), "older": n.older,
            "overlap_s": r3(n.overlap_s),
            "sim_k": n.sim_k.iter().map(|x| opt(*x)).collect::<Vec<_>>(),
        })),
        "text": f.text,
    });
    if let Some((t, partner)) = f.muted {
        v["muted_s"] = r3(t);
        v["muted_partner"] = json!(partner);
    }
    v
}

fn pct(v: Option<f64>) -> String {
    v.map_or("-".to_string(), |x| format!("{:.1}", 100.0 * x))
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
        bail!("--context, --tune, --auto-tune and --conds do not apply to leak-v1");
    }
    if clips < LEAK_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {LEAK_CLIPS} (use --clips {LEAK_CLIPS})"
        );
    }
    let cells = leak_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let capture = a.capture_override();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind, capture)
    })?;
    let mut out_cells = Vec::new();
    let mut total = LeakMeasure::default();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let mut sum = LeakMeasure::default();
        for x in r {
            sum.add(&x.m);
        }
        let mut rng = Rng::from_seed(mix(LEAK_SEED ^ 0xB007)).fork(c.id);
        let wnum: Vec<u64> = r.iter().map(|x| x.m.weak_call_found).collect();
        let wden: Vec<u64> = r.iter().map(|x| x.m.weak_clips).collect();
        let wci = bootstrap_ratio_ci(&wnum, &wden, REPS, &mut rng);
        let lnum: Vec<u64> = r.iter().map(|x| x.m.leak_channels).collect();
        let lden: Vec<u64> = r
            .iter()
            .map(|x| (x.audio_s * 1000.0).round() as u64)
            .collect();
        let lci = bootstrap_ratio_ci(&lnum, &lden, REPS, &mut rng);
        let mut cj = sum.to_json();
        cj["id"] = json!(c.id);
        cj["name"] = json!(c.name);
        cj["kind"] = json!(match c.kind {
            LeakKind::Alone => "alone",
            LeakKind::Pair { .. } => "pair",
            LeakKind::Empty => "empty",
        });
        cj["strong_snr_db"] = json!(c.strong_snr_db);
        cj["impair"] = json!(c.impair.name());
        cj["strong_key"] = json!(c.key.name());
        if let LeakKind::Pair {
            delta_hz,
            weak_snr_db,
        } = c.kind
        {
            cj["delta_hz"] = json!(delta_hz);
            cj["weak_snr_db"] = json!(weak_snr_db);
        }
        cj["weak_recall_ci"] = json!([wci.0, wci.1]);
        // per second in the bootstrap: the denominator is milliseconds
        cj["leak_channels_per_min_ci"] = json!([lci.0 * 60_000.0, lci.1 * 60_000.0]);
        out_cells.push(cj);
        total.add(&sum);
        rows.push(format!(
            "| {} | {:.1} | {:.2} [{:.2}–{:.2}] | {:.1} | {} | {} [{}–{}] | {} | {:.1} |",
            c.name,
            sum.channels as f64 / sum.clips.max(1) as f64,
            sum.per_min(sum.leak_channels),
            lci.0 * 60_000.0,
            lci.1 * 60_000.0,
            sum.per_min(sum.leak_chars),
            pct(sum.strong_cer()),
            pct(sum.weak_recall()),
            pct(Some(wci.0)),
            pct(Some(wci.1)),
            pct(sum.weak_cer()),
            sum.per_min(sum.other_chars),
        ));
    }
    let audio_total: f64 = results.iter().map(|r| r.audio_s).sum();
    let decode_total: f64 = results.iter().map(|r| r.decode_s).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": LEAK_SEED, "mode": "multi",
        "max_channels": MULTI_CHANNELS, "afc_capture": capture, "git_commit": git_commit(),
        "definitions": {
            "min_chars": LEAK_MIN_CHARS, "match": LEAK_MATCH, "window_s": LEAK_WINDOW_S,
            "overlap_s": LEAK_OVERLAP_S,
        },
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total.to_json(), "cells": out_cells,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let dump: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .filter(|(&(ci, _), _)| {
                a.dump_cell
                    .as_ref()
                    .is_none_or(|f| cells[ci].name.contains(f.as_str()))
            })
            .map(|(&(ci, k), r)| {
                json!({
                    "cell": cells[ci].name, "clip": a.clip_start + k, "audio_s": r.audio_s,
                    "f_strong": r3(r.truth.f_strong), "f_weak": opt(r.truth.f_weak),
                    "strong_call": r.truth.strong_call, "weak_call": r.truth.weak_call,
                    "strong_t0": r3(r.truth.strong_t0), "weak_t0": opt(r.truth.weak.first().map(|c| c.t0)),
                    "channels": r.feats.iter().map(feat_json).collect::<Vec<_>>(),
                })
            })
            .collect();
        std::fs::write(p, serde_json::to_string(&dump)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| cell | channels/clip | leak channels/min [95% CI] | leak chars/min | strong CER % | weak call recall % [95% CI] | weak CER % | other chars/min |\n|---|---:|---:|---:|---:|---:|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!(
        "pooled: channels/clip {:.2}, leak channels/min {:.3} ({} in {} of {} clips), leak chars/min {:.2}, other chars/min {:.2}, weak recall {} %",
        total.channels as f64 / total.clips.max(1) as f64,
        total.per_min(total.leak_channels),
        total.leak_channels,
        total.leak_clips,
        total.clips,
        total.per_min(total.leak_chars),
        total.per_min(total.other_chars),
        pct(total.weak_recall()),
    );
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn tc(s: &str, t0: f64, step: f64) -> Vec<TChar> {
        s.chars()
            .enumerate()
            .map(|(i, c)| {
                let t = t0 + step * i as f64;
                TChar {
                    c,
                    t0: t,
                    t1: t + step * 0.8,
                }
            })
            .collect()
    }

    fn chan(id: u32, open_freq: f64, text: &str, t0: f64) -> ChanRec {
        let chars = text
            .chars()
            .enumerate()
            .map(|(i, c)| {
                let tok = if c == ' ' {
                    SPACE
                } else {
                    cw_core::token::encode_lossy(&c.to_string())[0]
                };
                DecodedChar::new(tok, t0 + 0.2 * i as f64, 0.9)
            })
            .collect();
        ChanRec {
            id,
            open_freq,
            open_s: t0 - 1.0,
            close_s: None,
            chars,
            snaps: Vec::new(),
            muted: None,
            qrn_muted: None,
            qrn_dec: None,
        }
    }

    fn truth(strong: &str, weak: &str) -> Truth {
        Truth {
            f_strong: 600.0,
            f_weak: Some(640.0),
            strong: tc(strong, 10.0, 0.2),
            weak: tc(weak, 10.0, 0.2),
            strong_text: strong.to_string(),
            weak_text: Some(weak.to_string()),
            strong_call: "DL1ABC".to_string(),
            weak_call: Some("SP9XYZ".to_string()),
            strong_t0: 10.0,
        }
    }

    const STRONG: &str = "CQTESTDL1ABCDL1ABC5NN123";
    const WEAK: &str = "QRZSP9XYZSP9XYZTU73UP5NN";

    #[test]
    fn alignment_gives_the_matched_reference_index() {
        let a = align(&cs("ABCD"), &cs("AXD"));
        assert_eq!(a, [Some(0), None, Some(3)]);
        assert_eq!(align(&cs("AB"), &cs("AXB")), [Some(0), None, Some(1)]);
        assert_eq!(align(&[], &cs("AB")), [None, None]);
        // the same matches as the fist-v1 alignment, seen from the other side
        let (r, d) = (cs("CQTESTUR5BV"), cs("CQTEUR5V"));
        let flags = crate::bench_fist::matched_ref(&d, &r);
        let back: Vec<bool> = align(&r, &d).iter().map(Option::is_some).collect();
        assert_eq!(flags, back);
    }

    #[test]
    fn window_match_uses_only_nearby_reference_and_gives_the_lag() {
        let r = tc("ABCDEFGHIJ", 10.0, 0.2);
        let d = tc("ABCDEFGHIJ", 10.3, 0.2);
        let m = window_match(&d, &r);
        assert!((m.frac - 1.0).abs() < 1e-12);
        // decoded character time minus the reference end: 0.3 - 0.16
        assert!((m.lag_med.unwrap_or(9.0) - 0.14).abs() < 1e-9);
        // the same text 20 s away is outside the window: nothing to match
        let far = tc("ABCDEFGHIJ", 30.0, 0.2);
        assert!(window_match(&far, &r).frac < 1e-12);
        assert_eq!(
            window_match(&[], &r),
            Match {
                frac: 0.0,
                lag_med: None
            }
        );
    }

    #[test]
    fn random_text_is_rarely_taken_for_a_copy() {
        // chance level of the classifier: 400 random 12-character strings against a 24-character
        // reference of the same alphabet
        let alphabet: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars().collect();
        let mut rng = Rng::from_seed(7);
        let reference: Vec<TChar> = (0..24)
            .map(|i| TChar {
                c: *rng.pick(&alphabet),
                t0: 10.0 + 0.2 * f64::from(i),
                t1: 10.1 + 0.2 * f64::from(i),
            })
            .collect();
        let mut hits = 0;
        for _ in 0..400 {
            let dec: Vec<TChar> = (0..12)
                .map(|i| TChar {
                    c: *rng.pick(&alphabet),
                    t0: 10.5 + 0.2 * f64::from(i),
                    t1: 10.5 + 0.2 * f64::from(i),
                })
                .collect();
            if window_match(&dec, &reference).frac >= LEAK_MATCH {
                hits += 1;
            }
        }
        assert!(hits <= 8, "{hits} of 400 random strings reach {LEAK_MATCH}");
    }

    #[test]
    fn copies_rank_by_the_distance_of_the_opening_frequency() {
        let t = truth(STRONG, WEAK);
        let chans = vec![
            chan(1, 601.0, STRONG, 10.0),
            chan(2, 612.0, STRONG, 10.1), // a copy 12 Hz away, same time
            chan(3, 640.0, WEAK, 10.0),
            chan(4, 800.0, "XQZJKVWPFHBM", 10.0), // garbage
            chan(5, 600.0, "CQT", 10.0),          // tiny
        ];
        let f = analyse(&chans, &[], &t);
        let by = |id: u32| f.iter().find(|x| x.id == id).unwrap();
        assert_eq!(by(1).class, Class::Strong);
        assert!(!by(1).leak);
        assert_eq!(by(2).class, Class::Strong);
        assert!(by(2).leak && !by(2).weak_dup);
        assert_eq!(by(3).class, Class::Weak);
        assert!(!by(3).leak && !by(3).weak_dup);
        assert_eq!(by(4).class, Class::Other);
        assert_eq!(by(5).class, Class::Tiny);
        // the copy's closest neighbour is the original, with the same text
        let nb = by(2).nb.as_ref().unwrap();
        assert_eq!(nb.id, 1);
        assert!(nb.sim > 0.99 && (nb.df_open - 11.0).abs() < 1e-9 && nb.overlap_s > 4.0);
        // the prefixes of 8, 12, 16 and 24 characters are as similar, and show up 2.4 s, 3.2 s,
        // 4.0 s and 5.6 s after the channel opened (0.2 s per character, opened 1 s before the text)
        assert!(nb.sim_k.iter().all(|x| x.unwrap_or(0.0) > 0.99));
        let tk: Vec<f64> = by(2).t_k.iter().map(|x| x.unwrap_or(-1.0)).collect();
        for (got, want) in tk.iter().zip([2.4, 3.2, 4.0, 5.6]) {
            assert!((got - want).abs() < 1e-9, "{tk:?}");
        }
        // a channel shorter than a prefix has no value for it
        assert!(by(5).t_k.iter().all(Option::is_none));
        let m = measure(&f, &t, 40.0);
        assert_eq!(
            (
                m.channels,
                m.s_channels,
                m.w_channels,
                m.o_channels,
                m.t_channels
            ),
            (5, 2, 1, 1, 1)
        );
        assert_eq!((m.leak_channels, m.leak_clips, m.weak_dups), (1, 1, 0));
        assert_eq!(m.leak_chars, STRONG.len() as u64);
        assert_eq!(m.other_chars, 12 + 3);
        // the strong text is read once (the copy is left out): no errors
        assert_eq!((m.strong_err, m.strong_call_found), (0, 0));
        assert_eq!(m.strong_ref, STRONG.len() as u64);
    }

    #[test]
    fn sequential_channels_and_short_overlaps_are_not_leaks() {
        let t = truth(STRONG, WEAK);
        // the same station read by two channels one after the other (a split), and a channel
        // that overlaps for 1 s only
        let first = chan(1, 600.0, &STRONG[..12], 10.0); // chars until 12.2
        let second = chan(2, 603.0, &STRONG[12..], 12.4);
        let late = chan(3, 590.0, &STRONG[4..14], 11.2); // overlaps the first for ~1.0 s
        let f = analyse(&[first, second, late], &[], &t);
        assert!(
            f.iter().all(|x| !x.leak),
            "{:?}",
            f.iter()
                .map(|x| (x.id, x.class, x.leak))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn weak_station_text_is_not_a_leak_and_its_recall_is_counted() {
        let t = truth(STRONG, WEAK);
        let mut weak_text = String::from("SP9XYZ ");
        weak_text.push_str(&WEAK[12..]);
        let chans = vec![
            chan(1, 600.0, STRONG, 10.0),
            chan(2, 641.0, &weak_text, 10.0),
        ];
        let f = analyse(&chans, &[], &t);
        let m = measure(&f, &t, 40.0);
        assert_eq!(m.leak_channels, 0);
        assert_eq!((m.weak_clips, m.weak_call_found), (1, 1));
        assert!(m.weak_cer().unwrap_or(9.0) < 0.6);
        // a missing weak station: no recall, full error
        let f0 = analyse(&chans[..1], &[], &t);
        let m0 = measure(&f0, &t, 40.0);
        assert_eq!((m0.weak_call_found, m0.weak_err), (0, m0.weak_ref));
    }

    #[test]
    fn levels_and_tracks_enter_the_neighbour_features() {
        let t = truth(STRONG, WEAK);
        let mut a = chan(1, 600.0, STRONG, 10.0);
        let mut b = chan(2, 606.0, STRONG, 10.0);
        for k in 0..4u32 {
            a.snaps.push(Snap {
                k,
                freq_hz: 600.0,
                wpm: Some(25.0),
                track: Some((7, 30.0)),
            });
            b.snaps.push(Snap {
                k,
                freq_hz: 606.0,
                wpm: Some(25.0),
                track: Some((if k < 2 { 7 } else { 8 }, 18.0)),
            });
        }
        let tracks: Vec<TrackSnap> = (0..4)
            .map(|_| vec![(7, 600.0, 30.0f32), (8, 606.0, 18.0)])
            .collect();
        let f = analyse(&[a, b], &tracks, &t);
        let nb = f[1].nb.as_ref().unwrap();
        assert!((nb.lvl.unwrap_or(0.0) + 12.0).abs() < 1e-6);
        assert!((nb.shared_track.unwrap_or(0.0) - 0.5).abs() < 1e-9);
        assert!((nb.df_end - 6.0).abs() < 1e-9);
        assert!((f[1].lvl_vs_strong.unwrap_or(0.0) + 12.0).abs() < 1e-6);
        assert!((f[1].wpm_mean.unwrap_or(0.0) - 25.0).abs() < 1e-9);
    }

    #[test]
    fn json_follows_the_counters() {
        let mut m = LeakMeasure {
            clips: 1,
            audio_s: 30.0,
            leak_channels: 1,
            leak_chars: 40,
            ..LeakMeasure::default()
        };
        m.add(&LeakMeasure {
            clips: 1,
            audio_s: 30.0,
            ..LeakMeasure::default()
        });
        let j = m.to_json();
        assert_eq!(j["clips"].as_u64(), Some(2));
        assert!((j["leak_channels_per_min"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-9);
        assert!((j["leak_chars_per_min"].as_f64().unwrap_or(0.0) - 40.0).abs() < 1e-9);
        assert!(j["weak_recall"].is_null() && j["strong_cer"].is_null());
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = leak_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "pair-d40-w+10-s+30")
            .expect("cell");
        let a = run_clip(c, 0, &DecoderKind::Classic, None).expect("clip");
        let b = run_clip(c, 0, &DecoderKind::Classic, None).expect("clip");
        assert_eq!(a.m, b.m);
        assert!(a.audio_s > 45.0 && a.m.channels >= 1);
        let ta: Vec<&str> = a.feats.iter().map(|f| f.text.as_str()).collect();
        let tb: Vec<&str> = b.feats.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(ta, tb);
    }
}
