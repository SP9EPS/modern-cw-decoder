//! Callsigns as objects: the repeats of a callsign are combined by voting (T14.8).
//!
//! A callsign is usually sent two or three times. [`CallTracker`] reads the characters of the
//! decoder channels, cuts them into words, keeps the words with the shape of a callsign and
//! combines words that look like repeats of one callsign: same length, at most one position
//! apart, nearby in frequency and in time. A character the decoder is unsure about (confidence
//! below [`TrackerConfig::min_conf`]) shows as `?` and is neither a difference nor evidence;
//! agreeing repeats add their confidences (noisy-or), so two doubtful readings of the same
//! character can resolve it. Opposing readings are not thrown away (T27.1): per position the
//! evidence of every letter is summed over all merged readings, the letter with the most
//! evidence is shown, and the reported confidence of the position is lowered by the evidence
//! against it. The tracker does not change what the decoder decodes.

use crate::calls::CallBook;
use crate::turns::FastTurns;
use crate::words::{masked_call_ok, CALL_MIN_CONF};
use cw_core::decoder::DecodedChar;
use cw_core::score::callsign_shaped;
use cw_core::token::{token_str, SPACE};
use std::sync::Arc;

/// Settings of the tracker.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackerConfig {
    /// Characters below this confidence are shown as `?` and do not count as a difference.
    pub min_conf: f32,
    /// Largest frequency distance (Hz) between the channels of two words that are merged.
    pub max_freq_diff_hz: f64,
    /// Largest time gap (s) between two words that are merged.
    pub max_gap_s: f64,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        TrackerConfig {
            min_conf: CALL_MIN_CONF,
            max_freq_diff_hz: 50.0,
            max_gap_s: 60.0,
        }
    }
}

/// What the callsign book says about a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallStatus {
    /// No `?` and the callsign is in the book.
    Exact,
    /// Has `?` and some callsign of the book fits the pattern (see `matches`).
    Partial,
    /// Not in the book (or no book was given).
    Unknown,
}

/// A callsign as the tracker sees it now.
#[derive(Clone, Debug, PartialEq)]
pub struct CallCandidate {
    /// Stable number of the candidate (in order of first appearance): a later candidate with the
    /// same `id` is the same callsign with more evidence.
    pub id: u32,
    /// The text, `?` for characters below the confidence limit.
    pub text: String,
    /// Lowest confidence over the characters (the honest ones of `pos_conf`).
    pub min_conf: f32,
    /// Mean confidence over the characters (the honest ones of `pos_conf`).
    pub mean_conf: f32,
    /// Number of words combined (a callsign heard once has 1), whatever they read.
    pub seen: u32,
    /// How many of the combined words read exactly the letters of `text` (a `?` position counts
    /// by its most likely letter): `agree <= seen`; the difference are words that oppose it.
    pub agree: u32,
    /// Confidence of every position that accounts for opposition: the evidence of the shown
    /// letter times its share of all evidence at the position (equal to the plain noisy-or
    /// evidence when every reading agrees). One value per character of `text`.
    pub pos_conf: Vec<f32>,
    /// Stream time of the first character of the first word.
    pub t_first: f64,
    /// Stream time of the last character of the last word.
    pub t_last: f64,
    /// What the book says.
    pub status: CallStatus,
    /// Callsigns of the book that fit a `Partial` candidate (at most 5); empty otherwise.
    pub matches: Vec<String>,
    /// At most 2 other spellings: the text with **one** position replaced by its runner-up
    /// reading (the losing reading of two repeats, or the decoder's second candidate with
    /// probability of at least [`ALT_MIN_PROB`]), strongest first; a spelling that is in the
    /// callsign book goes first (T15.16).
    pub alts: Vec<String>,
    /// Lowest channel frequency among the combined words.
    pub freq_min_hz: f64,
    /// Highest channel frequency among the combined words.
    pub freq_max_hz: f64,
    /// The decoder channel of the newest word combined into the candidate: the cards per channel route the callsign by it, not
    /// by the frequency (RC-4; a channel's tracked frequency drifts and a closed channel's frequency is free again).
    pub channel: u32,
}

impl CallCandidate {
    /// `text` read once on `channel`; nothing else is known of it.
    pub fn named(text: &str, channel: u32) -> Self {
        CallCandidate {
            id: 0,
            text: text.to_string(),
            min_conf: 1.0,
            mean_conf: 1.0,
            seen: 1,
            agree: 1,
            pos_conf: vec![1.0; text.chars().count()],
            t_first: 0.0,
            t_last: 0.0,
            status: CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 0.0,
            freq_max_hz: 0.0,
            channel,
        }
    }
}

/// Whether a candidate is worth a chip or a card (T23.6, T39.49): at most two of its characters are unknown (`?`), and three
/// times their count is at most its length, so `SP9?` and `52A?` show and `?5?A?` or `????L2A?` do not. Display only: the
/// tracker keeps a hidden candidate, which may complete later.
pub fn display_worthy(masked: &str) -> bool {
    let len = masked.chars().count();
    let unknown = masked.chars().filter(|&c| c == '?').count();
    unknown <= 2 && 3 * unknown <= len
}

/// A callsign of at most so many characters is most often a piece of one (see [`listed`]).
pub const PIECE_CHARS: usize = 3;

/// Whether a callsign of the final text has a place on the list of callsigns (T67.16): a piece of one (`DL6`, `5NT`) waits until it was
/// heard again. The second opinion writes no `?`, so it looks like a whole one. A piece has at most [`PIECE_CHARS`] characters, the book does
/// not have it, and it is not a letter, a digit and a letter (`S9A`), the form of every callsign of three characters in the book. Display
/// only: the tracker keeps it, and the next hearing brings it on the list.
pub fn listed(c: &CallCandidate) -> bool {
    let whole = match c.text.as_bytes() {
        [a, d, b] => a.is_ascii_alphabetic() && d.is_ascii_digit() && b.is_ascii_alphabetic(),
        text => text.len() > PIECE_CHARS,
    };
    whole || c.status == CallStatus::Exact || c.seen > 1
}

/// The decoder's second reading of a position counts as evidence from this probability.
pub const ALT_MIN_PROB: f32 = 0.25;

/// Smallest "miss probability" of one reading when it is turned into a weight: a reading with
/// confidence 1.0 would otherwise have an infinite weight and three of them would count as
/// one. The cap makes every sure reading worth at most `-ln(1e-3)` (about 6.9).
const MISS_FLOOR: f32 = 1e-3;

/// One reading of a character: the letter, the decoder's confidence and its runner-up.
#[derive(Clone, Debug)]
struct Reading {
    ch: char,
    conf: f32,
    /// The decoder's second reading of the position and its probability.
    alt: Option<(char, f32)>,
}

/// The stronger of two optional `(letter, strength)` pairs (the first on a tie).
fn stronger(a: Option<(char, f32)>, b: Option<(char, f32)>) -> Option<(char, f32)> {
    match (a, b) {
        (Some(x), Some(y)) => Some(if y.1 > x.1 { y } else { x }),
        (x, None) => x,
        (None, y) => y,
    }
}

/// One position of a candidate: the evidence of every letter read there.
#[derive(Clone, Debug)]
struct Slot {
    /// `(letter, miss, weight)` in order of first appearance; `miss` is the product of
    /// `1 - conf` over the readings of the letter, so `1 - miss` is their noisy-or; `weight` is
    /// the sum of `-ln(1 - conf)` of the readings, each capped (see [`MISS_FLOOR`]) and the
    /// k-th reading of the letter divided by `sqrt(k)` (repeats in one channel are not
    /// independent); the last number is the count of readings.
    ev: Vec<(char, f32, f32, u32)>,
    /// The strongest second reading of the decoder over all readings.
    dec_alt: Option<(char, f32)>,
}

impl Slot {
    fn new(r: &Reading) -> Self {
        Slot {
            ev: vec![(r.ch, 1.0 - r.conf, Self::weight(1.0 - r.conf), 1)],
            dec_alt: r.alt,
        }
    }

    /// Adds one more reading: its evidence goes to its letter, opposing letters are kept.
    fn add(&mut self, r: &Reading) {
        let miss = 1.0 - r.conf;
        match self.ev.iter_mut().find(|e| e.0 == r.ch) {
            Some(e) => {
                e.1 *= miss;
                e.3 += 1;
                e.2 += Self::weight(miss) / (e.3 as f32).sqrt();
            }
            None => self.ev.push((r.ch, miss, Self::weight(miss), 1)),
        }
        self.dec_alt = stronger(self.dec_alt, r.alt);
    }

    /// Index in `ev` of the letter with the most evidence (the first one on a tie).
    fn win(&self) -> usize {
        let mut w = 0;
        for (i, e) in self.ev.iter().enumerate() {
            if e.2 > self.ev[w].2 {
                w = i;
            }
        }
        w
    }

    /// The letter with the most evidence.
    fn ch(&self) -> char {
        self.ev[self.win()].0
    }

    /// Evidence (noisy-or of the readings) of the shown letter.
    fn conf(&self) -> f32 {
        1.0 - self.ev[self.win()].1
    }

    /// Weight of one reading with miss probability `miss`: `-ln(miss)`, so weights add up.
    fn weight(miss: f32) -> f32 {
        -miss.max(MISS_FLOOR).ln()
    }

    /// Confidence of the position with opposition: the evidence of the shown letter times its
    /// share of the weight of all letters at the position.
    fn honest_conf(&self) -> f32 {
        let total: f32 = self.ev.iter().map(|e| e.2).sum();
        if total <= 0.0 {
            return 0.0;
        }
        self.conf() * (self.ev[self.win()].2 / total)
    }

    /// The strongest other letter: a letter with evidence or the decoder's second reading.
    fn runner_up(&self) -> Option<(char, f32)> {
        let w = self.win();
        let win = self.ev[w].0;
        let mut best = self.dec_alt.filter(|(c, _)| *c != win);
        for (i, e) in self.ev.iter().enumerate() {
            if i != w {
                best = stronger(best, Some((e.0, 1.0 - e.1)));
            }
        }
        best
    }
}

struct Pending {
    channel: u32,
    freq_hz: f64,
    slots: Vec<Reading>,
    bad: bool,
    t_first: f64,
    t_last: f64,
}

struct Cand {
    slots: Vec<Slot>,
    /// The letters read by every combined word (for `agree`).
    words: Vec<Vec<char>>,
    seen: u32,
    t_first: f64,
    t_last: f64,
    freq_hz: f64,
    fmin: f64,
    fmax: f64,
    /// The channel of the newest word.
    channel: u32,
}

/// Combines the repeats of callsigns. Feed it with [`CallTracker::push`] in stream order.
pub struct CallTracker {
    cfg: TrackerConfig,
    book: Option<Arc<CallBook>>,
    pending: Vec<Pending>,
    cands: Vec<Cand>,
    turns: FastTurns,
}

impl CallTracker {
    /// A tracker with `cfg`; `book` is only used for the `status` of candidates.
    pub fn new(cfg: TrackerConfig, book: Option<Arc<CallBook>>) -> Self {
        CallTracker {
            cfg,
            book,
            pending: Vec::new(),
            cands: Vec::new(),
            turns: FastTurns::default(),
        }
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at `at_s`: a word that was heard while it was turned fast is no callsign
    /// ([`crate::turns`]).
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.turns.note(delta_hz, at_s);
    }

    /// One decoded character of channel `channel`, tuned to `freq_hz`. A space ends the word of
    /// that channel; if that word was a callsign, the candidate it made or joined is returned.
    pub fn push(&mut self, channel: u32, freq_hz: f64, ch: &DecodedChar) -> Option<CallCandidate> {
        if ch.token == SPACE {
            return self.end_word(channel);
        }
        let single = token_str(ch.token).and_then(|s| {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            }
        });
        let i = match self.pending.iter().position(|p| p.channel == channel) {
            Some(i) => i,
            None => {
                self.pending.push(Pending {
                    channel,
                    freq_hz,
                    slots: Vec::new(),
                    bad: false,
                    t_first: ch.time_s,
                    t_last: ch.time_s,
                });
                self.pending.len() - 1
            }
        };
        let p = &mut self.pending[i];
        p.freq_hz = freq_hz;
        p.t_last = ch.time_s;
        // the decoder's second reading, when it is a single character and likely enough
        let alt = (ch.alt_prob >= ALT_MIN_PROB)
            .then(|| token_str(ch.alt_token))
            .flatten()
            .and_then(|s| {
                let mut it = s.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) => Some((c, ch.alt_prob)),
                    _ => None,
                }
            });
        match single {
            Some(c) => p.slots.push(Reading {
                ch: c,
                conf: ch.confidence,
                alt,
            }),
            None => p.bad = true, // a prosign inside the word: not a callsign
        }
        None
    }

    /// Ends the open word of `channel` (the channel closed); returns the candidate it made or
    /// joined, if it was a callsign.
    pub fn end_channel(&mut self, channel: u32) -> Option<CallCandidate> {
        self.end_word(channel)
    }

    /// Ends all open words (end of the stream); returns the candidates they made or joined.
    pub fn finish(&mut self) -> Vec<CallCandidate> {
        let channels: Vec<u32> = self.pending.iter().map(|p| p.channel).collect();
        channels
            .into_iter()
            .filter_map(|c| self.end_word(c))
            .collect()
    }

    fn end_word(&mut self, channel: u32) -> Option<CallCandidate> {
        let i = self.pending.iter().position(|p| p.channel == channel)?;
        let p = self.pending.remove(i);
        let raw: String = p.slots.iter().map(|s| s.ch).collect();
        if p.bad || !callsign_shaped(&raw) || crate::words::is_call_lookalike(&raw) {
            return None;
        }
        // read while the band went by: the letters can be those of two stations
        if self.turns.hides(p.t_first, p.t_last) {
            return None;
        }
        let at = self.add(p);
        // a candidate without a known digit and letter stays in the tracker (a repeat can fill
        // it in) but is not shown
        Some(self.view(at)).filter(|c| masked_call_ok(&c.text))
    }

    /// Number of differences between a candidate and a word (`None`: they cannot be merged).
    fn distance(&self, c: &Cand, p: &Pending) -> Option<usize> {
        if c.slots.len() != p.slots.len()
            || (c.freq_hz - p.freq_hz).abs() > self.cfg.max_freq_diff_hz
        {
            return None;
        }
        // the gap limits only the merging of readings that differ: the same text again joins its chip, however long ago
        // (a ragchew over is longer than the gap, L8-d8)
        let same_text = c
            .words
            .iter()
            .any(|w| w.iter().copied().eq(p.slots.iter().map(|r| r.ch)));
        if !same_text && (p.t_first - c.t_last).max(c.t_first - p.t_last) > self.cfg.max_gap_s {
            return None;
        }
        let m = self.cfg.min_conf;
        let d = c
            .slots
            .iter()
            .zip(&p.slots)
            .filter(|(a, b)| a.conf() >= m && b.conf >= m && a.ch() != b.ch)
            .count();
        (d <= 1).then_some(d)
    }

    /// Merges the word into a candidate or makes a new one; returns the candidate's index.
    fn add(&mut self, p: Pending) -> usize {
        // the closest candidate; among equals the one heard last
        let best = (0..self.cands.len())
            .filter_map(|i| self.distance(&self.cands[i], &p).map(|d| (i, d)))
            .min_by(|a, b| {
                a.1.cmp(&b.1)
                    .then(self.cands[b.0].t_last.total_cmp(&self.cands[a.0].t_last))
            });
        match best {
            None => {
                self.cands.push(Cand {
                    slots: p.slots.iter().map(Slot::new).collect(),
                    words: vec![p.slots.iter().map(|r| r.ch).collect()],
                    seen: 1,
                    t_first: p.t_first,
                    t_last: p.t_last,
                    freq_hz: p.freq_hz,
                    fmin: p.freq_hz,
                    fmax: p.freq_hz,
                    channel: p.channel,
                });
                self.cands.len() - 1
            }
            Some((i, _)) => {
                let c = &mut self.cands[i];
                for (a, b) in c.slots.iter_mut().zip(&p.slots) {
                    a.add(b);
                }
                c.words.push(p.slots.iter().map(|r| r.ch).collect());
                c.seen += 1;
                c.t_first = c.t_first.min(p.t_first);
                c.t_last = c.t_last.max(p.t_last);
                c.freq_hz = p.freq_hz;
                c.channel = p.channel;
                c.fmin = c.fmin.min(p.freq_hz);
                c.fmax = c.fmax.max(p.freq_hz);
                i
            }
        }
    }

    /// The candidate with index `i` as it is now.
    fn view(&self, i: usize) -> CallCandidate {
        let c = &self.cands[i];
        let text: String = c
            .slots
            .iter()
            .map(|s| {
                if s.conf() < self.cfg.min_conf {
                    '?'
                } else {
                    s.ch()
                }
            })
            .collect();
        let pos_conf: Vec<f32> = c.slots.iter().map(Slot::honest_conf).collect();
        let n = c.slots.len().max(1) as f32;
        let best: Vec<char> = c.slots.iter().map(Slot::ch).collect();
        let agree = c.words.iter().filter(|w| **w == best).count() as u32;
        let (status, matches) = match &self.book {
            Some(b) if text.contains('?') => {
                let m = b.matches(&text, 5);
                if m.is_empty() {
                    (CallStatus::Unknown, m)
                } else {
                    (CallStatus::Partial, m)
                }
            }
            Some(b) if b.contains(&text) => (CallStatus::Exact, Vec::new()),
            _ => (CallStatus::Unknown, Vec::new()),
        };
        let alts = self.spellings(c, &text);
        CallCandidate {
            id: i as u32,
            text,
            min_conf: pos_conf.iter().copied().fold(1.0, f32::min),
            mean_conf: pos_conf.iter().sum::<f32>() / n,
            seen: c.seen,
            agree,
            pos_conf,
            t_first: c.t_first,
            t_last: c.t_last,
            status,
            matches,
            alts,
            freq_min_hz: c.fmin,
            freq_max_hz: c.fmax,
            channel: c.channel,
        }
    }

    /// Other spellings of a candidate: one position at a time replaced by its runner-up.
    fn spellings(&self, c: &Cand, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut v: Vec<(String, f32)> = c
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let (alt, strength) = s.runner_up()?;
                (alt != chars[i]).then(|| {
                    let mut t = chars.clone();
                    t[i] = alt;
                    (t.into_iter().collect::<String>(), strength)
                })
            })
            .collect();
        // strongest first (the earlier position on a tie)
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
        let in_book = |t: &str| self.book.as_ref().is_some_and(|b| b.contains(t));
        let (mut known, other): (Vec<_>, Vec<_>) = v.into_iter().partition(|(t, _)| in_book(t));
        known.extend(other);
        known.into_iter().take(2).map(|(t, _)| t).collect()
    }

    /// The candidates now, in the order they first appeared, without those that fail
    /// [`masked_call_ok`] (`TU?`); words still open are not included until
    /// [`CallTracker::end_channel`] or [`CallTracker::finish`].
    pub fn candidates(&self) -> Vec<CallCandidate> {
        (0..self.cands.len())
            .map(|i| self.view(i))
            .filter(|c| masked_call_ok(&c.text))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    /// Feeds `text` on `channel` at `freq`, one character per 0.1 s from `t0`, each with
    /// confidence `conf[i]` (1.0 when `conf` is shorter), then a space.
    fn word(t: &mut CallTracker, channel: u32, freq: f64, t0: f64, text: &str, conf: &[f32]) {
        for (i, c) in text.chars().enumerate() {
            let tok = encode(&c.to_string()).unwrap()[0];
            t.push(
                channel,
                freq,
                &DecodedChar::new(
                    tok,
                    t0 + i as f64 * 0.1,
                    conf.get(i).copied().unwrap_or(1.0),
                ),
            );
        }
        t.push(
            channel,
            freq,
            &DecodedChar::new(SPACE, t0 + text.len() as f64 * 0.1, 1.0),
        );
    }

    #[test]
    fn a_candidate_with_too_many_unknown_characters_is_not_shown() {
        // T23.6 examples: these show, these do not (T39.49 measured the masks of the synthetic scenes: `52A?`, `SP9?`, `?5?A?`)
        for shown in ["SP9?", "DL1?BC", "S52AB??", "52A?", "DL?ABC", "SP9ABC"] {
            assert!(display_worthy(shown), "{shown} shows");
        }
        for hidden in ["?52A?", "????L2A?", "?5?A?", "???"] {
            assert!(!display_worthy(hidden), "{hidden} is hidden");
        }
    }

    /// T67.16: `DL6` or `5NT` is a piece of a callsign, unless the book has it or it is heard again.
    #[test]
    fn a_piece_of_a_callsign_waits_for_the_next_hearing() {
        let mut t = CallTracker::new(
            TrackerConfig::default(),
            Some(book(&["K1A", "OK1", "SP9ABC"])),
        );
        let mut hear = |text: &str, t0: f64| {
            let end = t0 + 0.1 * text.len() as f64;
            let at = |i: usize| t0 + 0.1 * i as f64;
            for (i, token) in encode(text).unwrap().into_iter().enumerate() {
                assert!(t
                    .push(0, 600.0, &DecodedChar::new(token, at(i), 1.0))
                    .is_none());
            }
            t.push(0, 600.0, &DecodedChar::new(SPACE, end, 1.0))
                .expect("a callsign")
        };
        for (text, t0, on_the_list) in [
            ("DL6", 1.0, false),
            ("5NT", 5.0, false),
            // the form of a whole one, in the book or not
            ("K1A", 10.0, true),
            ("S9A", 12.0, true),
            // the book has it
            ("OK1", 14.0, true),
            // four characters are a callsign, known or not
            ("G4QR", 16.0, true),
            ("SP9ABC", 20.0, true),
            // the second hearing, however long after the first
            ("DL6", 300.0, true),
        ] {
            let c = hear(text, t0);
            assert_eq!(
                (c.text.as_str(), listed(&c)),
                (text, on_the_list),
                "at {t0}"
            );
        }
    }

    fn tracker() -> CallTracker {
        CallTracker::new(TrackerConfig::default(), None)
    }

    fn book(calls: &[&str]) -> Arc<CallBook> {
        Arc::new(CallBook::from_calls(calls.iter().map(|c| c.to_string())))
    }

    /// Like `word`, one character carries a runner-up reading.
    fn word_alt(t: &mut CallTracker, t0: f64, text: &str, at: usize, alt: char, p: f32) {
        for (i, c) in text.chars().enumerate() {
            let tok = encode(&c.to_string()).unwrap()[0];
            let mut ch = DecodedChar::new(tok, t0 + i as f64 * 0.1, 0.9);
            if i == at {
                ch.alt_token = encode(&alt.to_string()).unwrap()[0];
                ch.alt_prob = p;
            }
            t.push(0, 600.0, &ch);
        }
        t.push(0, 600.0, &DecodedChar::new(SPACE, t0 + 1.0, 1.0));
    }

    #[test]
    fn two_readings_that_differ_give_the_second_spelling_as_an_alternative() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        word(&mut t, 0, 600.0, 5.0, "SP9A6C", &[]);
        let c = &t.candidates()[0];
        // the text follows the old rule (the first reading keeps an equal vote)
        assert_eq!(c.text, "SP9ABC");
        assert_eq!(c.alts, vec!["SP9A6C".to_string()]);
        assert_eq!(c.seen, 2);
    }

    #[test]
    fn a_stronger_second_reading_wins_the_text_and_the_loser_becomes_the_alternative() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[1.0, 1.0, 1.0, 1.0, 0.7]);
        word(&mut t, 0, 600.0, 5.0, "SP9A6C", &[1.0, 1.0, 1.0, 1.0, 0.95]);
        let c = &t.candidates()[0];
        assert_eq!(c.text, "SP9A6C");
        assert_eq!(c.alts, vec!["SP9ABC".to_string()]);
    }

    #[test]
    fn identical_readings_have_no_alternatives_and_the_decoders_runner_up_counts_from_a_quarter() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        word(&mut t, 0, 600.0, 5.0, "SP9ABC", &[]);
        assert!(t.candidates()[0].alts.is_empty());
        // a runner-up of the decoder itself: below 0.25 it is ignored, from 0.25 it is kept
        let mut weak = tracker();
        word_alt(&mut weak, 1.0, "SP9ABC", 4, '6', 0.2);
        assert!(weak.candidates()[0].alts.is_empty());
        let mut strong = tracker();
        word_alt(&mut strong, 1.0, "SP9ABC", 4, '6', 0.37);
        assert_eq!(strong.candidates()[0].alts, vec!["SP9A6C".to_string()]);
    }

    #[test]
    fn a_spelling_in_the_book_comes_first_and_at_most_two_are_kept() {
        let mut t = CallTracker::new(TrackerConfig::default(), Some(book(&["SP9ABC", "SP9XBC"])));
        // three readings differing at different positions: the first reading wins every vote
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        word(&mut t, 0, 600.0, 5.0, "SP9A6C", &[]);
        word(&mut t, 0, 600.0, 9.0, "SP9XBC", &[]);
        word(&mut t, 0, 600.0, 13.0, "SP9ABD", &[]);
        let c = &t.candidates()[0];
        assert!(c.alts.len() <= 2, "{:?}", c.alts);
        assert_eq!(
            c.alts.first().map(String::as_str),
            Some("SP9XBC"),
            "the book first: {:?}",
            c.alts
        );
    }

    #[test]
    fn the_tracker_text_does_not_depend_on_the_runner_ups() {
        let run = |with_alt: bool| {
            let mut t = tracker();
            for (k, w) in ["SP9ABC", "SP9A6C", "SP9ABC"].iter().enumerate() {
                if with_alt {
                    word_alt(&mut t, 1.0 + 4.0 * k as f64, w, 4, 'X', 0.4);
                } else {
                    word(&mut t, 0, 600.0, 1.0 + 4.0 * k as f64, w, &[0.9; 6]);
                }
            }
            let c = &t.candidates()[0];
            (c.text.clone(), c.seen, c.min_conf, c.mean_conf)
        };
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn a_word_heard_once_is_one_candidate_with_question_marks() {
        let mut t = tracker();
        word(
            &mut t,
            0,
            600.0,
            10.0,
            "DL2KXT",
            &[1.0, 1.0, 0.9, 0.3, 1.0, 1.0],
        );
        let c = t.candidates();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "DL2?XT");
        assert_eq!(c[0].seen, 1);
        assert!((c[0].min_conf - 0.3).abs() < 1e-6);
        assert!((c[0].t_first - 10.0).abs() < 1e-9);
        assert!((c[0].t_last - 10.5).abs() < 1e-9);
        assert_eq!((c[0].freq_min_hz, c[0].freq_max_hz), (600.0, 600.0));
        assert_eq!(c[0].channel, 0);
    }

    #[test]
    fn a_candidate_names_the_channel_of_its_newest_word() {
        // RC-4: the cards per channel route a callsign by the channel, not by the frequency
        let mut t = tracker();
        word(&mut t, 7, 600.0, 10.0, "DL2KXT", &[1.0; 6]);
        assert_eq!(t.candidates()[0].channel, 7);
        // the same station again on a new channel id (its track was dropped and opened again 3 Hz off)
        word(&mut t, 9, 603.0, 30.0, "DL2KXT", &[1.0; 6]);
        let c = t.candidates();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].channel, 9, "the newest word's channel");
    }

    #[test]
    fn repeats_fill_question_marks_and_add_up_doubtful_agreement() {
        let mut t = tracker();
        word(
            &mut t,
            0,
            600.0,
            10.0,
            "DL2KXT",
            &[1.0, 1.0, 1.0, 0.3, 0.4, 1.0],
        );
        word(
            &mut t,
            0,
            601.0,
            20.0,
            "DL2KXT",
            &[1.0, 1.0, 1.0, 1.0, 0.4, 1.0],
        );
        let c = t.candidates();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].seen, 2);
        // K resolved by the second word; X at 0.4 and 0.4 gives 0.64 > 0.6
        assert_eq!(c[0].text, "DL2KXT");
        assert!((c[0].t_first - 10.0).abs() < 1e-9 && (c[0].t_last - 20.5).abs() < 1e-9);
        assert_eq!((c[0].freq_min_hz, c[0].freq_max_hz), (600.0, 601.0));
    }

    #[test]
    fn one_confident_difference_merges_and_the_surer_character_wins() {
        let mut t = tracker();
        word(
            &mut t,
            0,
            600.0,
            10.0,
            "DL2KXT",
            &[1.0, 1.0, 1.0, 0.8, 1.0, 1.0],
        );
        word(
            &mut t,
            0,
            600.0,
            20.0,
            "DL2KXD",
            &[1.0, 1.0, 1.0, 1.0, 1.0, 0.9],
        );
        let c = t.candidates();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "DL2KXT"); // T (1.0) against D (0.9)
        assert_eq!(c[0].seen, 2);
    }

    #[test]
    fn what_must_not_be_merged_stays_apart() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 10.0, "DL2KXT", &[]);
        word(&mut t, 0, 600.0, 20.0, "DL2KYZ", &[]); // two confident differences
        word(&mut t, 0, 600.0, 30.0, "DL2KX", &[]); // other length: a candidate of its own
        word(&mut t, 0, 600.0, 40.0, "DL2KXTA", &[]); // longer
        word(&mut t, 0, 700.0, 50.0, "DL2KXT", &[]); // 100 Hz away
        word(&mut t, 0, 600.0, 100.0, "DL2KXD", &[]); // one reading differs and 90 s after the first: too late to merge
        let c = t.candidates();
        let texts: Vec<&str> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["DL2KXT", "DL2KYZ", "DL2KX", "DL2KXTA", "DL2KXT", "DL2KXD"],
            "{texts:?}"
        );
        assert!(c.iter().all(|c| c.seen == 1));
        // L8-d8: the very same text again, however long after, is the same chip (a ragchew over is longer than the gap)
        let mut t = tracker();
        word(&mut t, 0, 600.0, 10.0, "DL2KXT", &[]);
        word(&mut t, 0, 600.0, 200.0, "DL2KXT", &[]);
        assert_eq!(t.candidates().len(), 1);
        assert_eq!(t.candidates()[0].seen, 2);
        // a power figure is no callsign
        let mut t = tracker();
        word(&mut t, 0, 600.0, 10.0, "100W", &[]);
        assert!(t.candidates().is_empty());
        // inside the limits (49 Hz, 59 s) it is merged
        let mut t = tracker();
        word(&mut t, 0, 600.0, 10.0, "DL2KXT", &[]);
        word(&mut t, 1, 649.0, 69.0, "DL2KXT", &[]);
        assert_eq!(t.candidates()[0].seen, 2);
    }

    #[test]
    fn a_word_without_a_known_digit_is_not_shown_but_a_repeat_fills_it_in() {
        let mut t = tracker();
        // `TU5` with an unsure `5` reads `TU?`: no known digit, so no candidate (R-J.2)
        word(&mut t, 0, 600.0, 1.0, "TU5", &[0.9, 0.9, 0.3]);
        assert!(t.candidates().is_empty());
        // while `DL2?XT` and `SP9?` keep their known digit
        word(
            &mut t,
            0,
            600.0,
            3.0,
            "DL2KXT",
            &[0.9, 0.9, 0.9, 0.3, 0.9, 0.9],
        );
        word(&mut t, 0, 600.0, 5.0, "SP9X", &[0.9, 0.9, 0.9, 0.3]);
        let texts: Vec<String> = t.candidates().into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["DL2?XT", "SP9?"]);
        // a sure repeat of `TU5` joins the hidden candidate and it shows as `TU5`
        let c = {
            word(&mut t, 0, 600.0, 7.0, "TU5", &[]);
            t.candidates()
        };
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].text, "TU5");
        assert_eq!(c[0].seen, 2);
    }

    #[test]
    fn only_callsign_shaped_words_without_prosigns_are_kept() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "CQ", &[]);
        word(&mut t, 0, 600.0, 2.0, "TEST", &[]);
        word(&mut t, 0, 600.0, 3.0, "599", &[]);
        word(&mut t, 0, 600.0, 4.0, "5NN", &[]);
        assert!(t.candidates().is_empty());
        // a prosign inside the word
        let ar = encode("<AR>").unwrap()[0];
        for (i, tok) in [encode("D").unwrap()[0], ar, encode("1").unwrap()[0]]
            .into_iter()
            .enumerate()
        {
            t.push(0, 600.0, &DecodedChar::new(tok, 5.0 + i as f64, 1.0));
        }
        t.finish();
        assert!(t.candidates().is_empty());
    }

    #[test]
    fn open_words_count_after_finish_and_channels_are_separate() {
        let mut t = tracker();
        // no trailing space: the word stays open
        for (i, c) in "SP9ABC".chars().enumerate() {
            t.push(
                3,
                700.0,
                &DecodedChar::new(encode(&c.to_string()).unwrap()[0], i as f64, 1.0),
            );
        }
        assert!(t.candidates().is_empty());
        t.finish();
        assert_eq!(t.candidates().len(), 1);
        // two channels at once: their characters do not mix
        let mut t = tracker();
        for (i, (a, b)) in "SP9ABC".chars().zip("DL1XYZ".chars()).enumerate() {
            for (ch, f, c) in [(0, 600.0, a), (1, 900.0, b)] {
                t.push(
                    ch,
                    f,
                    &DecodedChar::new(encode(&c.to_string()).unwrap()[0], i as f64, 1.0),
                );
            }
        }
        t.finish();
        let texts: Vec<String> = t.candidates().into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["SP9ABC", "DL1XYZ"]);
    }

    #[test]
    fn status_follows_the_book() {
        let book = Arc::new(CallBook::from_calls(
            ["DL2KXT", "DL2KXU", "SP9ABC"].map(String::from),
        ));
        let mut t = CallTracker::new(TrackerConfig::default(), Some(book));
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        word(&mut t, 0, 800.0, 20.0, "DL2KX?", &[]); // '?' is not a callsign shape: dropped
        word(
            &mut t,
            0,
            900.0,
            40.0,
            "DL2KXT",
            &[1.0, 1.0, 1.0, 1.0, 1.0, 0.2],
        );
        word(&mut t, 0, 1000.0, 60.0, "OK1ZZZ", &[]);
        let c = t.candidates();
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].status, c[0].matches.len()), (CallStatus::Exact, 0));
        assert_eq!(c[1].text, "DL2KX?");
        assert_eq!(c[1].status, CallStatus::Partial);
        assert_eq!(c[1].matches, ["DL2KXT", "DL2KXU"]);
        assert_eq!(c[2].status, CallStatus::Unknown);
        // without a book everything is Unknown
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        assert_eq!(t.candidates()[0].status, CallStatus::Unknown);
    }

    #[test]
    fn a_finished_word_returns_its_candidate_with_a_stable_id() {
        let mut t = tracker();
        // `word` ends with a space; collect what the pushes return
        let mut ups = Vec::new();
        let mut feed = |t: &mut CallTracker, ch: u32, f: f64, t0: f64, text: &str| {
            for (i, c) in text.chars().chain([' ']).enumerate() {
                let tok = if c == ' ' {
                    SPACE
                } else {
                    encode(&c.to_string()).unwrap()[0]
                };
                let d = DecodedChar::new(tok, t0 + i as f64 * 0.1, 1.0);
                ups.extend(t.push(ch, f, &d));
            }
        };
        feed(&mut t, 0, 600.0, 10.0, "DL2KXT");
        feed(&mut t, 0, 600.0, 20.0, "SP9ABC");
        feed(&mut t, 0, 600.0, 30.0, "DL2KXT");
        assert_eq!(ups.len(), 3);
        assert_eq!((ups[0].id, ups[0].seen), (0, 1));
        assert_eq!((ups[1].id, ups[1].seen), (1, 1));
        assert_eq!(
            (ups[2].id, ups[2].seen, ups[2].text.as_str()),
            (0, 2, "DL2KXT")
        );
        // end_channel and finish return the open word's candidate
        for (i, c) in "OK1ZZZ".chars().enumerate() {
            t.push(
                4,
                900.0,
                &DecodedChar::new(encode(&c.to_string()).unwrap()[0], 40.0 + i as f64, 1.0),
            );
        }
        let up = t.end_channel(4).unwrap();
        assert_eq!((up.id, up.text.as_str()), (2, "OK1ZZZ"));
        assert!(t.end_channel(4).is_none());
        assert!(t.finish().is_empty());
        // the ids are the positions in `candidates()`
        let ids: Vec<u32> = t.candidates().iter().map(|c| c.id).collect();
        assert_eq!(ids, [0, 1, 2]);
    }

    /// The eleven words of one channel of a real recording (KiwiSDR, 18079 kHz, 2026-11-24): the
    /// first letter reads F seven times with confidence 0.25..0.87, C twice (0.91 and 0.30), N
    /// and U once. Mechanism test only: the true callsign is probably UR5BV (the
    /// information, not verified by listening here); what matters is that many weaker agreeing
    /// readings beat one strong opposing one and that the confidence says so.
    #[test]
    fn many_weaker_agreeing_readings_beat_one_strong_opposing_one() {
        // (time, first letter, its confidence, last letters with their confidences)
        let words: [(f64, char, f32, &str, [f32; 3]); 11] = [
            (45.81, 'N', 0.34, "5BV", [1.0, 1.0, 1.0]),
            (53.19, 'F', 0.25, "5BV", [1.0, 1.0, 1.0]),
            (60.33, 'C', 0.91, "5BW", [1.0, 1.0, 0.59]),
            (68.79, 'U', 0.36, "5BV", [1.0, 1.0, 1.0]),
            (72.89, 'F', 0.57, "5BV", [1.0, 1.0, 1.0]),
            (84.22, 'C', 0.30, "5BF", [1.0, 1.0, 0.5]),
            (88.63, 'F', 0.34, "5BV", [1.0, 1.0, 1.0]),
            (105.80, 'F', 0.63, "5BV", [1.0, 1.0, 1.0]),
            (113.73, 'F', 0.62, "5BV", [1.0, 1.0, 1.0]),
            (132.04, 'F', 0.87, "5BK", [1.0, 1.0, 0.5]),
            (135.80, 'F', 0.44, "5BV", [1.0, 1.0, 1.0]),
        ];
        let mut t = tracker();
        for (t0, first, c0, rest, cs) in words {
            let text = format!("{first}{rest}");
            word(&mut t, 14, 1422.0, t0, &text, &[c0, cs[0], cs[1], cs[2]]);
        }
        let c = &t.candidates()[0];
        assert_eq!(c.text, "F5BV");
        assert_eq!(c.seen, 11);
        // 6 of the 11 words read exactly F5BV; the others oppose it somewhere
        assert_eq!(c.agree, 6);
        assert!(c.pos_conf[0] < 0.90, "first position {:?}", c.pos_conf);
        // the other positions are far better supported than the first one
        assert!(c.pos_conf[1] > 0.95 && c.pos_conf[2] > 0.95);
        assert!(c.mean_conf < 0.98 && (c.min_conf - c.pos_conf[0]).abs() < 1e-6);
    }

    #[test]
    fn readings_that_all_agree_keep_the_plain_noisy_or_confidence() {
        let mut t = tracker();
        word(
            &mut t,
            0,
            600.0,
            1.0,
            "SP9ABC",
            &[0.9, 1.0, 0.8, 0.7, 1.0, 0.6],
        );
        word(
            &mut t,
            0,
            600.0,
            5.0,
            "SP9ABC",
            &[0.5, 1.0, 0.8, 0.7, 1.0, 0.6],
        );
        let c = &t.candidates()[0];
        assert_eq!((c.seen, c.agree), (2, 2));
        let want = [0.95, 1.0, 0.96, 0.91, 1.0, 0.84];
        for (g, w) in c.pos_conf.iter().zip(want) {
            assert!((g - w).abs() < 1e-4, "{:?}", c.pos_conf);
        }
    }

    #[test]
    fn an_opposing_reading_lowers_the_confidence_and_the_agree_count() {
        let mut t = tracker();
        word(&mut t, 0, 600.0, 1.0, "SP9ABC", &[]);
        word(&mut t, 0, 600.0, 5.0, "SP9ABC", &[]);
        word(&mut t, 0, 600.0, 9.0, "SP9ABC", &[]);
        let sure = t.candidates()[0].mean_conf;
        word(&mut t, 0, 600.0, 13.0, "SP9A6C", &[]);
        let c = &t.candidates()[0];
        assert_eq!((c.text.as_str(), c.seen, c.agree), ("SP9ABC", 4, 3));
        assert!(c.mean_conf < sure - 0.03, "{} vs {sure}", c.mean_conf);
        assert!((c.pos_conf[4] - 0.70).abs() < 0.01, "{:?}", c.pos_conf);
        assert_eq!(c.alts, vec!["SP9A6C".to_string()]);
    }

    #[test]
    fn the_same_input_gives_the_same_candidates() {
        let run = || {
            let mut t = tracker();
            word(
                &mut t,
                0,
                600.0,
                10.0,
                "DL2KXT",
                &[1.0, 1.0, 0.5, 0.3, 1.0, 1.0],
            );
            word(
                &mut t,
                1,
                610.0,
                20.0,
                "DL2KXT",
                &[1.0, 1.0, 0.5, 1.0, 1.0, 1.0],
            );
            t.candidates()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn a_word_read_while_the_dial_was_turned_fast_is_no_callsign() {
        let mut t = CallTracker::new(TrackerConfig::default(), None);
        t.note_turn(-50.0, 10.0);
        let conf = [0.9; 6];
        word(&mut t, 0, 600.0, 10.0, "LZ3QRP", &conf);
        assert!(t.candidates().is_empty());
        word(&mut t, 0, 600.0, 30.0, "LZ3QRP", &conf);
        assert_eq!(t.candidates().len(), 1);
    }
}
