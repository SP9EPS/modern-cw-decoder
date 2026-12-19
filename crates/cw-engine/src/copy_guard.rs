//! Copy guard of `Multi` mode (T26.3, phase 2; SPEC §14, "Strażnik kopii").
//!
//! Beside a strong station AFC sometimes drags the channel of a weak neighbour towards it, and the
//! channel then reads the strong station's text: a "copy".
//! The guard is causal and works on the characters the engine is about to emit: when two open,
//! not yet silenced channels whose frequencies differ by at most [`COPY_GUARD_MAX_DF_HZ`] have
//! similar recent text, it silences the one with the **lower confidence** (the mean confidence
//! of its characters; on a tie the lower level of its detector track; on a second tie the
//! younger channel, so the result stays deterministic) and notes it in a log. A silenced channel
//! keeps decoding (so channel management, AFC and everything else are unchanged) but emits no
//! further character, revision or zone warning. The guard is an option, off by default.
//!
//! The similarity is the one of the `leak-v1` measure (SPEC §15.12): the last
//! [`CopyGuardConfig::window_chars`] characters of a channel are aligned by minimal edit
//! distance with the characters of the other channel that lie within
//! [`COPY_GUARD_TIME_WINDOW_S`] of their span; the similarity is the share of the window's
//! characters matched with an equal character.

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::token::SPACE;
use std::collections::VecDeque;

/// Channels further apart than this (Hz) are never compared.
pub const COPY_GUARD_MAX_DF_HZ: f64 = 100.0;
/// Characters of the other channel this far (seconds) outside the window's span are compared too.
pub const COPY_GUARD_TIME_WINDOW_S: f64 = 3.0;
/// Characters kept per channel (an upper bound of the window and of the confidence scope).
const HISTORY: usize = 64;
/// Most entries kept in the log of silenced channels.
const LOG_CAP: usize = 1024;
/// Two confidences closer than this are a tie (floating-point noise only).
const CONF_TIE: f64 = 1e-6;
/// Two track levels closer than this (dB) are a tie.
const LEVEL_TIE_DB: f64 = 1e-6;

/// Parameters of the guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopyGuardConfig {
    /// Characters of the compared window (4 to 32); a channel is compared once it has emitted
    /// that many.
    pub window_chars: usize,
    /// Smallest similarity (0.3 to 1) of two windows that makes the channels a pair.
    pub min_sim: f64,
    /// The confidence of a channel is the mean over its last this many characters (1 to 64);
    /// 0 = over all characters it has emitted.
    pub conf_chars: usize,
}

impl Default for CopyGuardConfig {
    /// The values chosen on validation clips.
    fn default() -> Self {
        CopyGuardConfig {
            window_chars: 5,
            min_sim: 0.7,
            conf_chars: 0,
        }
    }
}

impl CopyGuardConfig {
    /// The same parameters forced into their allowed ranges (a NaN `min_sim` becomes 1).
    pub fn sanitised(self) -> Self {
        CopyGuardConfig {
            window_chars: self.window_chars.clamp(4, 32),
            min_sim: if self.min_sim.is_finite() {
                self.min_sim.clamp(0.3, 1.0)
            } else {
                1.0
            },
            conf_chars: self.conf_chars.min(HISTORY),
        }
    }
}

/// What the guard needs to know about a channel from outside: where it is tuned and how strong
/// its detector track is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peer {
    /// Current tuning frequency (follows AFC).
    pub freq_hz: f64,
    /// Level (dB) of the detector track the channel reads, when there is one.
    pub level_db: Option<f32>,
}

/// A channel the guard silenced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MutedChannel {
    /// The silenced channel.
    pub channel: u32,
    /// Stream time of the character that triggered the decision (the channel's text up to
    /// the character before it was emitted).
    pub time_s: f64,
    /// The channel it was found similar to (that one keeps its text).
    pub partner: u32,
    /// The similarity of the windows.
    pub sim: f64,
    /// Confidence of the silenced channel and of its partner at the decision.
    pub conf: f64,
    /// Confidence of the partner.
    pub partner_conf: f64,
}

#[derive(Clone, Copy, Debug)]
struct GChar {
    c: char,
    t: f64,
    conf: f32,
}

#[derive(Debug)]
struct GChan {
    id: u32,
    hist: VecDeque<GChar>,
    conf_sum: f64,
    conf_n: u64,
    muted: bool,
}

impl GChan {
    fn confidence(&self, scope: usize) -> f64 {
        if scope == 0 {
            return if self.conf_n == 0 {
                0.0
            } else {
                self.conf_sum / self.conf_n as f64
            };
        }
        let n = self.hist.len().min(scope);
        if n == 0 {
            return 0.0;
        }
        self.hist
            .iter()
            .skip(self.hist.len() - n)
            .map(|x| f64::from(x.conf))
            .sum::<f64>()
            / n as f64
    }
}

/// For every character of `dec`, whether it is matched with an equal character of `reference` in
/// the minimal edit alignment (ties towards the diagonal, then the reference character left out:
/// the alignment of the `leak-v1` measure).
fn matched(reference: &[char], dec: &[char]) -> usize {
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
    let (mut i, mut j, mut hits) = (n, m, 0);
    while i > 0 && j > 0 {
        let here = d[i * w + j];
        let eq = reference[i - 1] == dec[j - 1];
        if here == d[(i - 1) * w + j - 1] + u32::from(!eq) {
            hits += usize::from(eq);
            i -= 1;
            j -= 1;
        } else if here == d[(i - 1) * w + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    hits
}

/// Similarity of the characters `window` (time-ordered, not empty) with the characters of `other`
/// within [`COPY_GUARD_TIME_WINDOW_S`] of the window's span: the share of `window`'s characters
/// matched with an equal character (0 when `window` is empty).
pub fn window_similarity(window: &[(char, f64)], other: &[(char, f64)]) -> f64 {
    let (Some(first), Some(last)) = (window.first(), window.last()) else {
        return 0.0;
    };
    let rc: Vec<char> = other
        .iter()
        .filter(|(_, t)| {
            *t >= first.1 - COPY_GUARD_TIME_WINDOW_S && *t <= last.1 + COPY_GUARD_TIME_WINDOW_S
        })
        .map(|(c, _)| *c)
        .collect();
    let dc: Vec<char> = window.iter().map(|(c, _)| *c).collect();
    matched(&rc, &dc) as f64 / dc.len() as f64
}

/// The guard's state: the recent characters of every channel and the log of silenced ones.
#[derive(Debug)]
pub struct CopyGuard {
    cfg: CopyGuardConfig,
    chans: Vec<GChan>,
    log: Vec<MutedChannel>,
}

impl CopyGuard {
    /// A guard with `cfg` (forced into range by [`CopyGuardConfig::sanitised`]).
    pub fn new(cfg: CopyGuardConfig) -> Self {
        CopyGuard {
            cfg: cfg.sanitised(),
            chans: Vec::new(),
            log: Vec::new(),
        }
    }

    /// The parameters in force.
    pub fn config(&self) -> CopyGuardConfig {
        self.cfg
    }

    /// The channels silenced so far, oldest first (the last 1024 at most).
    pub fn muted(&self) -> &[MutedChannel] {
        &self.log
    }

    /// Whether `channel` is silenced now.
    pub fn is_muted(&self, channel: u32) -> bool {
        self.chans.iter().any(|c| c.id == channel && c.muted)
    }

    /// Forgets a closed channel (its silenced state ends with it; the log keeps the entry).
    pub fn close(&mut self, channel: u32) {
        self.chans.retain(|c| c.id != channel);
    }

    /// Forgets every channel (the log stays).
    pub fn reset(&mut self) {
        self.chans.clear();
    }

    fn index_of(&mut self, channel: u32) -> usize {
        match self.chans.iter().position(|c| c.id == channel) {
            Some(i) => i,
            None => {
                self.chans.push(GChan {
                    id: channel,
                    hist: VecDeque::new(),
                    conf_sum: 0.0,
                    conf_n: 0,
                    muted: false,
                });
                self.chans.len() - 1
            }
        }
    }

    /// Takes one character the engine is about to emit for `channel`; `peers` tells where a
    /// channel is tuned and how strong its track is. Returns whether the character may be
    /// emitted: `false` for a character of a silenced channel and for the character at which the
    /// channel is silenced. Spaces pass and are not recorded. Silencing the partner (the other
    /// channel of the pair) does not hold this character back.
    pub fn push_char(
        &mut self,
        channel: u32,
        ch: &DecodedChar,
        peers: &dyn Fn(u32) -> Option<Peer>,
    ) -> bool {
        let a = self.index_of(channel);
        if self.chans[a].muted {
            return false;
        }
        if ch.token == SPACE {
            return true;
        }
        for c in chars_to_string(std::slice::from_ref(ch))
            .chars()
            .filter(|c| *c != ' ')
        {
            let g = &mut self.chans[a];
            if g.hist.len() == HISTORY {
                g.hist.pop_front();
            }
            g.hist.push_back(GChar {
                c,
                t: ch.time_s,
                conf: ch.confidence,
            });
            g.conf_sum += f64::from(ch.confidence);
            g.conf_n += 1;
        }
        let n = self.cfg.window_chars;
        if self.chans[a].hist.len() < n {
            return true;
        }
        let Some(pa) = peers(channel) else {
            return true;
        };
        let window: Vec<(char, f64)> = {
            let h = &self.chans[a].hist;
            h.iter().skip(h.len() - n).map(|x| (x.c, x.t)).collect()
        };
        // the most similar neighbour of the window, ties to the earlier channel
        let mut best: Option<(f64, usize, Peer)> = None;
        for b in 0..self.chans.len() {
            if b == a || self.chans[b].muted || self.chans[b].hist.is_empty() {
                continue;
            }
            let Some(pb) = peers(self.chans[b].id) else {
                continue;
            };
            let df = (pa.freq_hz - pb.freq_hz).abs();
            if df.is_nan() || df > COPY_GUARD_MAX_DF_HZ {
                continue;
            }
            let other: Vec<(char, f64)> = self.chans[b].hist.iter().map(|x| (x.c, x.t)).collect();
            let sim = window_similarity(&window, &other);
            if sim >= self.cfg.min_sim && best.is_none_or(|x| sim > x.0) {
                best = Some((sim, b, pb));
            }
        }
        let Some((sim, b, pb)) = best else {
            return true;
        };
        let (ca, cb) = (
            self.chans[a].confidence(self.cfg.conf_chars),
            self.chans[b].confidence(self.cfg.conf_chars),
        );
        let a_loses = if (ca - cb).abs() > CONF_TIE {
            ca < cb
        } else {
            match (pa.level_db, pb.level_db) {
                (Some(la), Some(lb)) if f64::from(la - lb).abs() > LEVEL_TIE_DB => la < lb,
                // second tie: the younger channel (the later one in the guard's list)
                _ => a > b,
            }
        };
        let (lose, keep, c_lose, c_keep) = if a_loses {
            (a, b, ca, cb)
        } else {
            (b, a, cb, ca)
        };
        let entry = MutedChannel {
            channel: self.chans[lose].id,
            time_s: ch.time_s,
            partner: self.chans[keep].id,
            sim,
            conf: c_lose,
            partner_conf: c_keep,
        };
        self.chans[lose].muted = true;
        self.chans[lose].hist.clear();
        if self.log.len() == LOG_CAP {
            self.log.remove(0);
        }
        self.log.push(entry);
        !a_loses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode_lossy;

    fn letter(c: char, t: f64, conf: f32) -> DecodedChar {
        let tok = encode_lossy(&c.to_string())
            .first()
            .copied()
            .unwrap_or(SPACE);
        DecodedChar::new(tok, t, conf)
    }

    fn peers_at(a: f64, b: f64) -> impl Fn(u32) -> Option<Peer> {
        move |id| {
            Some(Peer {
                freq_hz: if id == 0 { a } else { b },
                level_db: None,
            })
        }
    }

    const TEXT: &str = "CQTESTDEDL1ABCDL1ABCK";

    /// Feeds `text` to channels 0 and 1 alternately; channel `k` gets confidence `conf[k]`.
    /// Returns the guard and what was let through per channel.
    fn feed(
        g: &mut CopyGuard,
        texts: [&str; 2],
        conf: [f32; 2],
        peers: &dyn Fn(u32) -> Option<Peer>,
    ) -> [String; 2] {
        let mut out = [String::new(), String::new()];
        let n = texts[0].chars().count().max(texts[1].chars().count());
        for i in 0..n {
            for k in 0..2u32 {
                if let Some(c) = texts[k as usize].chars().nth(i) {
                    let ch = letter(c, i as f64 * 0.6 + f64::from(k) * 0.05, conf[k as usize]);
                    if g.push_char(k, &ch, peers) {
                        out[k as usize].push(c);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn config_is_forced_into_range() {
        let c = CopyGuardConfig {
            window_chars: 1000,
            min_sim: f64::NAN,
            conf_chars: 1000,
        }
        .sanitised();
        assert_eq!((c.window_chars, c.min_sim, c.conf_chars), (32, 1.0, 64));
        let c = CopyGuardConfig {
            window_chars: 0,
            min_sim: -1.0,
            conf_chars: 0,
        }
        .sanitised();
        assert_eq!((c.window_chars, c.min_sim, c.conf_chars), (4, 0.3, 0));
    }

    #[test]
    fn similarity_is_the_matched_share_of_the_window() {
        let w: Vec<(char, f64)> = "ABCDEFGH"
            .chars()
            .enumerate()
            .map(|(i, c)| (c, i as f64))
            .collect();
        assert!((window_similarity(&w, &w) - 1.0).abs() < 1e-12);
        let mut o = w.clone();
        o[3].0 = 'X';
        assert!((window_similarity(&w, &o) - 7.0 / 8.0).abs() < 1e-12);
        // characters outside the time window do not count
        let far: Vec<(char, f64)> = w.iter().map(|(c, t)| (*c, t + 100.0)).collect();
        assert!(window_similarity(&w, &far) < 1e-12);
        assert!(window_similarity(&[], &w) < 1e-12);
    }

    #[test]
    fn the_channel_with_the_lower_confidence_is_silenced() {
        let cfg = CopyGuardConfig {
            window_chars: 8,
            min_sim: 0.7,
            conf_chars: 0,
        };
        for (conf, loser) in [([0.6, 0.9], 0u32), ([0.9, 0.6], 1u32)] {
            let mut g = CopyGuard::new(cfg);
            let out = feed(&mut g, [TEXT, TEXT], conf, &peers_at(600.0, 630.0));
            assert_eq!(g.muted().len(), 1, "{:?}", g.muted());
            assert_eq!(g.muted()[0].channel, loser);
            assert_eq!(g.muted()[0].partner, 1 - loser);
            assert!(g.is_muted(loser) && !g.is_muted(1 - loser));
            // the winner keeps all its text, the loser stops at the decision
            assert_eq!(out[(1 - loser) as usize], TEXT);
            assert!(out[loser as usize].len() < TEXT.len(), "{out:?}");
            assert!(out[loser as usize].len() >= 7, "{out:?}");
        }
    }

    #[test]
    fn it_is_the_confidence_not_the_age_that_decides() {
        // channel 0 is the older one; with the lower confidence it still loses
        let cfg = CopyGuardConfig {
            window_chars: 8,
            ..CopyGuardConfig::default()
        };
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.5, 0.95], &peers_at(600.0, 630.0));
        assert_eq!(g.muted()[0].channel, 0);
    }

    #[test]
    fn a_tie_goes_to_the_lower_track_level_then_to_the_younger_channel() {
        let cfg = CopyGuardConfig {
            window_chars: 8,
            ..CopyGuardConfig::default()
        };
        let lv = |a: f32, b: f32| {
            move |id: u32| {
                Some(Peer {
                    freq_hz: 600.0 + 10.0 * f64::from(id),
                    level_db: Some(if id == 0 { a } else { b }),
                })
            }
        };
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.8, 0.8], &lv(10.0, 20.0));
        assert_eq!(g.muted()[0].channel, 0, "lower level loses");
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.8, 0.8], &lv(20.0, 10.0));
        assert_eq!(g.muted()[0].channel, 1);
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.8, 0.8], &peers_at(600.0, 610.0));
        assert_eq!(g.muted()[0].channel, 1, "second tie: the younger one");
    }

    #[test]
    fn different_text_or_distant_channels_are_left_alone() {
        let cfg = CopyGuardConfig {
            window_chars: 8,
            ..CopyGuardConfig::default()
        };
        let mut g = CopyGuard::new(cfg);
        let other = "QRZDXMUBKP7R9W3NZVXAB";
        let out = feed(&mut g, [TEXT, other], [0.6, 0.9], &peers_at(600.0, 630.0));
        assert!(g.muted().is_empty());
        assert_eq!((out[0].as_str(), out[1].as_str()), (TEXT, other));
        // the same text 150 Hz apart is two stations
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.6, 0.9], &peers_at(600.0, 750.0));
        assert!(g.muted().is_empty());
        // exactly 100 Hz apart still counts
        let mut g = CopyGuard::new(cfg);
        feed(&mut g, [TEXT, TEXT], [0.6, 0.9], &peers_at(600.0, 700.0));
        assert_eq!(g.muted().len(), 1);
    }

    #[test]
    fn a_silenced_channel_stays_silent_and_is_forgotten_when_closed() {
        let cfg = CopyGuardConfig {
            window_chars: 8,
            ..CopyGuardConfig::default()
        };
        let mut g = CopyGuard::new(cfg);
        let p = peers_at(600.0, 630.0);
        feed(&mut g, [TEXT, TEXT], [0.6, 0.9], &p);
        assert!(g.is_muted(0));
        assert!(!g.push_char(0, &letter('A', 99.0, 1.0), &p));
        // spaces of a silenced channel are held back too, those of others pass
        assert!(!g.push_char(0, &DecodedChar::new(SPACE, 99.5, 1.0), &p));
        assert!(g.push_char(1, &DecodedChar::new(SPACE, 99.5, 1.0), &p));
        g.close(0);
        assert!(!g.is_muted(0));
        assert_eq!(g.muted().len(), 1, "the log keeps the entry");
    }

    #[test]
    fn a_lone_channel_and_short_text_never_trigger() {
        let cfg = CopyGuardConfig {
            window_chars: 12,
            ..CopyGuardConfig::default()
        };
        let mut g = CopyGuard::new(cfg);
        let out = feed(&mut g, [TEXT, ""], [0.9, 0.9], &peers_at(600.0, 630.0));
        assert_eq!(out[0], TEXT);
        // fewer characters than the window: no comparison
        let mut g = CopyGuard::new(cfg);
        feed(
            &mut g,
            [&TEXT[..8], &TEXT[..8]],
            [0.5, 0.9],
            &peers_at(600.0, 630.0),
        );
        assert!(g.muted().is_empty());
    }

    #[test]
    fn the_confidence_scope_can_be_the_recent_characters() {
        let cfg = CopyGuardConfig {
            window_chars: 8,
            min_sim: 0.7,
            conf_chars: 4,
        };
        let mut g = CopyGuard::new(cfg);
        // channel 0 starts well and ends badly; over all its characters it would be the better one
        let mut out = [String::new(), String::new()];
        for (i, c) in TEXT.chars().enumerate() {
            for k in 0..2u32 {
                let conf = if k == 1 {
                    0.8
                } else if i < 6 {
                    1.0
                } else {
                    0.3
                };
                let ch = letter(c, i as f64 * 0.6 + f64::from(k) * 0.05, conf);
                if g.push_char(k, &ch, &peers_at(600.0, 630.0)) {
                    out[k as usize].push(c);
                }
            }
        }
        assert_eq!(
            g.muted().first().map(|m| m.channel),
            Some(0),
            "{:?}",
            g.muted()
        );
    }
}
