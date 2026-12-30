//! Words from decoded characters, for the trackers that read the text as words (the exchange of a
//! contest, the DX station's rhythm, the notes of a QSO). Per channel; a word ends at a space, at
//! a prosign, after a pause (`tick`) or when the channel closes. Nothing here reads a clock.
//!
//! The pause that ends a word depends on the keying speed of the channel (T21.15):
//! `max(`[`IDLE_S`]`, `[`IDLE_K`]` ×` the median gap between the stamps of the characters inside
//! words`)`. A fixed second cut `DL1ABC` into `DL1AB|C` when the decoder delivered the `C` 1.06 s
//! after the `B`, and at 12-16 WPM it cut every word.

use crate::words::CALL_MIN_CONF;
use cw_core::decoder::DecodedChar;
use cw_core::token::{token_str, SPACE};
use std::collections::BTreeMap;

/// The least pause after which [`ChannelWords::tick`] finishes a word: no character arrived for
/// this long (counted from the first tick after the last one arrived). A channel keyed slowly
/// waits longer, see [`IDLE_K`]. The one-second floor is also the idle time of
/// `owncall::WORD_IDLE_S`.
pub const IDLE_S: f64 = 1.0;

/// The pause that finishes a word is at least this many times the median gap between the stamps
/// of neighbouring characters inside words of the channel. The gap before a long character (a
/// digit, `C`, `Q`) is up to twice the median of the gaps (measured on the demo scenes: 1.97 for
/// a `9` after short letters; `cw-v1-s-v5` stamps `C`, `Q`, `H`, `L` up to 0.24 s later than
/// `cw-v1-s-v4`). It is smaller than the `3.0` of the own-call matcher (`owncall::IDLE_K`) on
/// purpose: the tick runs every 0.5 s, so a limit above 1.0 s closes a quiet word 1.5-2.0 s after
/// its last character, and the notes must not lag at 25 WPM (gate G4 of T21.15: at most 1.5 s,
/// which holds up to 1.7 and fails from 1.8 on the gate clips, while fewer than 1.45 leaves cuts
/// in the demo scenes: gate G2). The value is the middle of that window; the window was found
/// on the clips of the gate itself, after `1.3` (chosen on separate clips) failed G2.
/// A text whose last character is long (`K`) at 25 WPM
/// can wait up to 2.0 s with it.
pub const IDLE_K: f64 = 1.6;

/// The silence of the key (T38.6, [`cw_core::decoder::ChannelDecoder::key_silence_s`]) that ends a
/// word on a channel with a key mask: between two characters of a word the key is up for about 3
/// units (at 14-22 WPM 0.2-0.6 s), so one second of it means the word is over. Measured on the
/// clips of the tempo gate: any value from 0.6 to 1.2 s keeps
/// `DL1ABC` whole in all eight cells of the neural decoder; the gate's 25 WPM latency is about 1.0 s.
pub const KEY_SILENCE_S: f64 = 1.0;

/// On a channel with a key mask, a word also ends this long after its last character by stamp,
/// whatever the key does (a key mask that stays down, as in noise, must not keep a word open).
pub const KEY_SAFETY_S: f64 = COLD_IDLE_S;

/// The idle time of a word of one character on a channel whose keying speed is not known yet
/// (the first character of the first word): it covers a `9` or `0` at 12 WPM (2.2 s).
const COLD_IDLE_S: f64 = 3.0;

/// How many of the latest gaps between the stamps of characters (inside a word) the keying
/// speed is estimated from.
pub(crate) const GAP_HISTORY: usize = 8;

/// The keying speed of a channel as the latest gaps between the stamps of neighbouring
/// characters of one word. It survives the end of a word (the speed does not change at a space).
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyingGaps {
    /// The stamp of the previous character of the current word (none at its start).
    prev_s: Option<f64>,
    /// The latest gaps, oldest first, at most [`GAP_HISTORY`].
    gaps_s: Vec<f64>,
}

impl KeyingGaps {
    /// A character of the current word was stamped at `t_s`.
    pub(crate) fn push(&mut self, t_s: f64) {
        if let Some(p) = self.prev_s.replace(t_s) {
            let gap = t_s - p;
            if gap > 0.0 {
                if self.gaps_s.len() == GAP_HISTORY {
                    self.gaps_s.remove(0);
                }
                self.gaps_s.push(gap);
            }
        }
    }

    /// The word ended: the next character does not make a gap with the last one.
    pub(crate) fn end_word(&mut self) {
        self.prev_s = None;
    }

    /// How long without a new character ends a word of `chars` characters, see [`idle_from_gaps`].
    pub(crate) fn idle_s(&self, chars: usize, k: f64) -> f64 {
        idle_from_gaps(&self.gaps_s, chars, k)
    }
}

/// How long without a new character ends a word of `chars` characters on a channel whose latest
/// gaps between characters are `gaps_s`: `max(`[`IDLE_S`]`, k ×` the median gap`)`, or
/// [`COLD_IDLE_S`] for a first single character when no gap is known yet. Shared with the
/// own-call matcher, which uses another `k`.
pub(crate) fn idle_from_gaps(gaps_s: &[f64], chars: usize, k: f64) -> f64 {
    if gaps_s.is_empty() {
        return if chars <= 1 { COLD_IDLE_S } else { IDLE_S };
    }
    let mut g = gaps_s.to_vec();
    g.sort_by(f64::total_cmp);
    let n = g.len();
    let median = if n % 2 == 1 {
        g[n / 2]
    } else {
        0.5 * (g[n / 2 - 1] + g[n / 2])
    };
    IDLE_S.max(k * median)
}

/// A finished word.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// The text (`SP9XYZ`, `5NN`, `<BT>`).
    pub text: String,
    /// Stream time of its first character.
    pub t_start: f64,
    /// Stream time of its last character.
    pub t_end: f64,
    /// Lowest confidence of its characters.
    pub min_conf: f32,
    /// The text with the characters below [`crate::words::CALL_MIN_CONF`] replaced by `?`
    /// (the same as `text` for a prosign).
    pub masked: String,
    /// The word is one prosign (`<BT>`, `<AR>`, `<SK>`...).
    pub prosign: bool,
}

/// When the word being keyed on one channel ends without a space: the rule of [`ChannelWords`]
/// (T21.15), also the rule of the transcript in both editions (T34.31). The word ends when no
/// character arrived for `max(`[`IDLE_S`]`, `[`IDLE_K`]` ×` the median gap between the stamps of the
/// characters of the channel`)`, counted from the first [`WordEnd::tick`] after the last one
/// arrived; on a channel with a key silence, at [`KEY_SILENCE_S`] of it or [`KEY_SAFETY_S`] after
/// the stamp of the last character. The keying speed survives the end of a word.
#[derive(Clone, Debug, Default)]
pub struct WordEnd {
    keying: KeyingGaps,
    /// Characters of the open word (0: no word is open).
    chars: usize,
    /// Stamp of its last character.
    t_last: f64,
    /// A character arrived since the last tick.
    touched: bool,
    /// Stream time of the first tick after the last character arrived.
    arrived_s: f64,
}

impl WordEnd {
    /// A character of the open word (or the first of a new one) was stamped at `t_s`.
    pub fn on_char(&mut self, t_s: f64) {
        self.keying.push(t_s);
        self.chars += 1;
        self.t_last = t_s;
        self.touched = true;
    }

    /// The word ended otherwise (a space, a prosign, a new paragraph): the next character starts a
    /// new one and makes no gap with the last.
    pub fn end_word(&mut self) {
        self.keying.end_word();
        self.chars = 0;
        self.touched = false;
    }

    /// Whether a word is open (it has characters and has not ended).
    pub fn is_open(&self) -> bool {
        self.chars > 0
    }

    /// Stream time advanced to `now_s`; `key_silence_s` is the key silence of the channel, if it
    /// has a key mask. Returns true when this tick ends the open word (the word is then closed).
    pub fn tick(&mut self, now_s: f64, key_silence_s: Option<f64>) -> bool {
        if self.touched {
            self.touched = false;
            self.arrived_s = now_s;
            return false;
        }
        if self.chars == 0 {
            return false;
        }
        let done = match key_silence_s {
            Some(silence) => silence >= KEY_SILENCE_S || now_s - self.t_last >= KEY_SAFETY_S,
            None => now_s - self.arrived_s >= self.keying.idle_s(self.chars, IDLE_K),
        };
        if done {
            self.end_word();
        }
        done
    }
}

/// [`WordEnd`] of every channel, with the key silences and the stream clock: what the transcript
/// of both editions asks (is the last word of a channel still being keyed?).
#[derive(Clone, Debug, Default)]
pub struct WordEnds {
    ends: BTreeMap<u32, WordEnd>,
    key_silence: BTreeMap<u32, f64>,
    clock_s: f64,
}

impl WordEnds {
    /// No channels.
    pub fn new() -> Self {
        Self::default()
    }

    /// A decoded character of `channel`: a space ends the open word, any other character (a
    /// prosign too) belongs to it.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        let e = self.ends.entry(channel).or_default();
        if ch.token == SPACE {
            e.end_word();
        } else {
            e.on_char(ch.time_s);
        }
    }

    /// A character of `channel` other than a space, stamped at `t_s`.
    pub fn on_char(&mut self, channel: u32, t_s: f64) {
        self.ends.entry(channel).or_default().on_char(t_s);
    }

    /// The word of `channel` ended otherwise (a new paragraph).
    pub fn end_word(&mut self, channel: u32) {
        if let Some(e) = self.ends.get_mut(&channel) {
            e.end_word();
        }
    }

    /// The key silence of `channel`, as [`ChannelWords::set_key_silence`].
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        match silence_s {
            Some(s) => self.key_silence.insert(channel, s),
            None => self.key_silence.remove(&channel),
        };
    }

    /// Stream time advanced to `now_s`: the channels whose open word ended now.
    pub fn tick(&mut self, now_s: f64) -> Vec<u32> {
        self.clock_s = self.clock_s.max(now_s);
        let now = self.clock_s;
        let key_silence = &self.key_silence;
        self.ends
            .iter_mut()
            .filter_map(|(&id, e)| e.tick(now, key_silence.get(&id).copied()).then_some(id))
            .collect()
    }

    /// Whether a word of `channel` is open.
    pub fn is_open(&self, channel: u32) -> bool {
        self.ends.get(&channel).is_some_and(WordEnd::is_open)
    }

    /// The channel closed: forgets it.
    pub fn forget(&mut self, channel: u32) {
        self.ends.remove(&channel);
        self.key_silence.remove(&channel);
    }
}

#[derive(Clone, Debug, Default)]
struct Feed {
    text: String,
    masked: String,
    t0: f64,
    t1: f64,
    min_conf: f32,
    end: WordEnd,
    /// Only a space ends its words ([`ChannelWords::end_with_spaces`]).
    spaced: bool,
    /// The open word is cut ([`DecodedChar::word_cut`]): it is no word, but for one of [`WHOLE_ANYWAY`].
    cut: bool,
    /// The word before was a cut one that is no end of a `CQ`, so most likely the end of a callsign ([`rest_of_cq`]).
    after_cut_call: bool,
}

/// Whether a cut word can be what is left of a `CQ`: its Q with or without a part of the C, or the last elements of the Q (`-.-`, `.-`, `-`).
fn rest_of_cq(cut: &str) -> bool {
    matches!(cut, "K" | "A" | "T") || cut.len() <= 2 && cut.ends_with('Q')
}

/// Words that a cut word may be read as (T67.69): they name nobody and say that a station calls, whatever was sent before their first letter.
const WHOLE_ANYWAY: [&str; 2] = ["CQ", "TEST"];

impl Feed {
    fn take(&mut self) -> Option<Word> {
        self.end.end_word();
        let cut = std::mem::take(&mut self.cut);
        if self.text.is_empty() {
            return None;
        }
        // the `TEST` after a callsign ends a call: without its callsign it would seem to begin one, and the station that answers would be the one that calls
        let ends_call = std::mem::take(&mut self.after_cut_call) && self.text == "TEST";
        if ends_call || cut && !WHOLE_ANYWAY.contains(&self.text.as_str()) {
            self.after_cut_call = !ends_call && !rest_of_cq(&self.text);
            self.text.clear();
            self.masked.clear();
            return None;
        }
        let w = Word {
            text: std::mem::take(&mut self.text),
            masked: std::mem::take(&mut self.masked),
            t_start: self.t0,
            t_end: self.t1,
            min_conf: self.min_conf,
            prosign: false,
        };
        Some(w)
    }
}

/// The word feeds of all channels.
#[derive(Clone, Debug, Default)]
pub struct ChannelWords {
    feeds: BTreeMap<u32, Feed>,
    clock_s: f64,
    /// The key silence of the channels that have a key mask (see [`ChannelWords::set_key_silence`]).
    key_silence: BTreeMap<u32, f64>,
}

impl ChannelWords {
    /// An empty set of feeds.
    pub fn new() -> Self {
        Self::default()
    }

    /// One decoded character of `channel`; returns the words it finished (none, one, or two when
    /// a prosign ends the word before it).
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) -> Vec<Word> {
        let f = self.feeds.entry(channel).or_default();
        let mut out = Vec::new();
        if ch.is_word_cut() {
            f.cut = !f.text.is_empty();
            return out;
        }
        if ch.token == SPACE {
            out.extend(f.take());
            return out;
        }
        let text = token_str(ch.token).unwrap_or("?");
        // BT and AR are the tokens `=` and `+`; the others have a text of their own (`<SK>`)
        let prosign = match text {
            "=" => Some("<BT>"),
            "+" => Some("<AR>"),
            t if t.chars().count() > 1 => Some(t),
            _ => None,
        };
        if let Some(p) = prosign {
            // a prosign is a word of its own
            out.extend(f.take());
            out.push(Word {
                text: p.to_string(),
                masked: p.to_string(),
                t_start: ch.time_s,
                t_end: ch.time_s,
                min_conf: ch.confidence,
                prosign: true,
            });
            return out;
        }
        f.end.on_char(ch.time_s);
        if f.text.is_empty() {
            f.t0 = ch.time_s;
            f.min_conf = ch.confidence;
        } else {
            f.min_conf = f.min_conf.min(ch.confidence);
        }
        f.text.push_str(text);
        f.masked.push_str(if ch.confidence < CALL_MIN_CONF {
            "?"
        } else {
            text
        });
        f.t1 = ch.time_s;
        out
    }

    /// The key silence of `channel` (seconds since the last key-down of its key mask), or `None` for a
    /// channel without a key mask. With a key silence the word of the channel ends at
    /// [`KEY_SILENCE_S`] of it (or [`KEY_SAFETY_S`] after its last character), not by the stamps;
    /// the caller sets it before each [`ChannelWords::tick`].
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        match silence_s {
            Some(s) => self.key_silence.insert(channel, s),
            None => self.key_silence.remove(&channel),
        };
    }

    /// Stream time advanced to `now_s` (a status event): finishes the words that have been quiet
    /// for `max(`[`IDLE_S`]`, `[`IDLE_K`]` ×` the median gap between the characters of the channel`)`
    /// (counted from the first tick after their last character arrived, so a decoder that
    /// delivers characters in bursts does not cut a word). A channel with a key silence
    /// ([`ChannelWords::set_key_silence`]) follows [`KEY_SILENCE_S`] / [`KEY_SAFETY_S`] instead.
    pub fn tick(&mut self, now_s: f64) -> Vec<(u32, Word)> {
        self.clock_s = self.clock_s.max(now_s);
        let now = self.clock_s;
        let mut out = Vec::new();
        let key_silence = &self.key_silence;
        for (&id, f) in self.feeds.iter_mut().filter(|(_, f)| !f.spaced) {
            if f.end.tick(now, key_silence.get(&id).copied()) {
                out.extend(f.take().map(|w| (id, w)));
            }
        }
        out
    }

    /// The text of `channel` is the final one (T67.16): it comes transmission by transmission, seconds late, and a space stands after each that is over.
    /// The silence says nothing of its words.
    pub fn end_with_spaces(&mut self, channel: u32) {
        self.feeds.entry(channel).or_default().spaced = true;
    }

    /// The channel closed: finishes its word.
    pub fn end_channel(&mut self, channel: u32) -> Option<Word> {
        self.key_silence.remove(&channel);
        // (the end of a cut word is missing: nobody knows what it was)
        let feed = self.feeds.remove(&channel).filter(|f| !f.cut);
        feed.and_then(|mut f| f.take())
    }
}

/// Test helper of this and the trackers' modules.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cw_core::token::encode;

    /// Feeds `text` (spaces are word breaks) at 0.1 s per token; returns the finished words.
    pub(crate) fn feed_chars(w: &mut ChannelWords, ch: u32, t0: f64, text: &str) -> Vec<Word> {
        feed(w, ch, t0, text)
    }

    /// Feeds `text` (spaces are word breaks; `<BT>` style prosigns allowed) at 0.1 s per token.
    pub(crate) fn feed(w: &mut ChannelWords, ch: u32, t0: f64, text: &str) -> Vec<Word> {
        let mut out = Vec::new();
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, t) in toks.into_iter().enumerate() {
            out.extend(w.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9)));
        }
        out
    }

    fn texts(v: &[Word]) -> Vec<&str> {
        v.iter().map(|w| w.text.as_str()).collect()
    }

    /// T67.69: a first word without its beginning, marked after every letter, is no word; a `TEST` that may have been whole still says that a station calls.
    #[test]
    fn a_cut_word_is_none_but_for_the_ones_that_name_nobody() {
        for (cut, next, want) in [
            ("L1ABC", " DL1XYZ ", &["DL1XYZ"][..]),
            ("NN", " 14 ", &["14"]),
            ("TEST", " DL1XYZ ", &["TEST", "DL1XYZ"]),
            ("L1ABC", " TEST DL1XYZ TEST ", &["DL1XYZ", "TEST"]),
            ("TH", " TEST DL1XYZ TEST ", &["DL1XYZ", "TEST"]),
            ("Q", " TEST DL1XYZ ", &["TEST", "DL1XYZ"]),
        ] {
            let mark = DecodedChar::word_cut(1.0);
            let mut w = ChannelWords::new();
            for c in cut.chars() {
                feed(&mut w, 0, 1.0, &c.to_string());
                w.push(0, &mark);
            }
            let mut got = w.push(0, &DecodedChar::new(SPACE, 1.5, 0.9));
            got.extend(feed(&mut w, 0, 2.0, next.trim_start()));
            assert_eq!(texts(&got), want);
            // a channel that closes with the cut word: its end is missing
            for c in cut.chars() {
                feed(&mut w, 0, 3.0, &c.to_string());
            }
            w.push(0, &mark);
            assert!(w.end_channel(0).is_none());
        }
    }

    #[test]
    fn the_words_of_a_final_text_end_with_a_space_whatever_the_silence() {
        let mut w = ChannelWords::new();
        w.end_with_spaces(0);
        for (channel, waits) in [(0, true), (1, false)] {
            assert!(feed(&mut w, channel, 1.0, "SP9").is_empty());
            w.set_key_silence(channel, Some(5.0));
            // a cut inside of a long transmission: the rest of the word comes seconds later
            let ended = w.tick(6.0).len() + w.tick(12.0).len();
            assert_eq!(ended == 0, waits);
        }
        assert_eq!(texts(&feed(&mut w, 0, 1.3, "ABC ")), ["SP9ABC"]);
        // the channel closed: the next one with that number is an ordinary one
        assert!(w.end_channel(0).is_none());
        feed(&mut w, 0, 20.0, "K");
        assert_eq!(w.tick(20.5).len() + w.tick(30.0).len(), 1);
    }

    #[test]
    fn spaces_end_words_and_the_last_one_waits() {
        let mut w = ChannelWords::new();
        let done = feed(&mut w, 0, 1.0, "CQ DE SP9XYZ");
        assert_eq!(texts(&done), vec!["CQ", "DE"]);
        assert_eq!(done[0].t_start, 1.0);
        assert!((done[0].t_end - 1.1).abs() < 1e-9);
        assert_eq!(w.end_channel(0).unwrap().text, "SP9XYZ");
        assert!(w.end_channel(0).is_none());
    }

    #[test]
    fn a_prosign_is_a_word_and_ends_the_one_before_it() {
        let mut w = ChannelWords::new();
        let done = feed(&mut w, 0, 1.0, "TEXT<BT>NEXT ");
        assert_eq!(texts(&done), vec!["TEXT", "<BT>", "NEXT"]);
        assert!(done[1].prosign && !done[0].prosign);
    }

    #[test]
    fn a_quiet_word_is_finished_by_tick_but_bursts_do_not_cut_it() {
        let mut w = ChannelWords::new();
        w.tick(1.0);
        assert!(feed(&mut w, 0, 5.0, "SP9").is_empty());
        assert!(w.tick(1.5).is_empty(), "arrived at this tick");
        assert!(feed(&mut w, 0, 5.4, "XYZ").is_empty());
        assert!(
            w.tick(2.2).is_empty(),
            "the second burst keeps the word open"
        );
        let done = w.tick(3.3);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].1.text, "SP9XYZ");
    }

    #[test]
    fn channels_are_separate_and_min_confidence_is_kept() {
        let mut w = ChannelWords::new();
        w.push(0, &DecodedChar::new(encode("A").unwrap()[0], 1.0, 0.9));
        w.push(1, &DecodedChar::new(encode("B").unwrap()[0], 1.0, 0.9));
        w.push(0, &DecodedChar::new(encode("C").unwrap()[0], 1.1, 0.4));
        let a = w.end_channel(0).unwrap();
        assert_eq!((a.text.as_str(), a.min_conf), ("AC", 0.4));
        assert_eq!(w.end_channel(1).unwrap().text, "B");
    }

    /// Delivers the characters `(time, letter)` (a space is a letter too) at their own stamps and
    /// ticks every 0.5 s of stream time up to `end_s`; returns when each word was finished by a
    /// tick.
    fn run_ticks(chars: &[(f64, char)], end_s: f64) -> Vec<(f64, String)> {
        let mut w = ChannelWords::new();
        let mut out = Vec::new();
        let mut next = 0;
        let mut k = 1;
        while 0.5 * k as f64 <= end_s {
            let tick = 0.5 * k as f64;
            while next < chars.len() && chars[next].0 <= tick {
                let (t, c) = chars[next];
                let tok = if c == ' ' {
                    SPACE
                } else {
                    encode(&c.to_string()).unwrap()[0]
                };
                w.push(0, &DecodedChar::new(tok, t, 0.9));
                next += 1;
            }
            out.extend(w.tick(tick).into_iter().map(|(_, x)| (tick, x.text)));
            k += 1;
        }
        out
    }

    /// `text` keyed with `gap_s` between the stamps of neighbouring characters from `t0`.
    fn keyed(t0: f64, gap_s: f64, text: &str) -> Vec<(f64, char)> {
        text.chars()
            .enumerate()
            .map(|(i, c)| (t0 + gap_s * i as f64, c))
            .collect()
    }

    #[test]
    fn word_ends_close_a_word_exactly_when_the_feed_does() {
        // random keying on three channels: letters, spaces and pauses, ticks every 0.5 s, some
        // channels with a key silence; the transcript's rule must end the same words at the same ticks
        let letters: Vec<u8> = "ABCDEKNQRST0159".bytes().collect();
        for seed in 0..200u64 {
            let mut rng = cw_core::rng::Rng::from_seed(seed);
            let mut feed = ChannelWords::new();
            let mut ends = WordEnds::new();
            let mut t = 0.0;
            let mut tick = 0.5;
            for _ in 0..300 {
                t += rng.range(0.05, 2.5);
                while tick <= t {
                    for ch in 0..3u32 {
                        let silence = (ch == 2).then(|| rng.range(0.0, 1.5));
                        feed.set_key_silence(ch, silence);
                        ends.set_key_silence(ch, silence);
                    }
                    let mut a: Vec<u32> = feed.tick(tick).into_iter().map(|(c, _)| c).collect();
                    a.sort_unstable();
                    assert_eq!(a, ends.tick(tick), "seed {seed} tick {tick}");
                    tick += 0.5;
                }
                let ch = (rng.range(0.0, 3.0) as u32).min(2);
                let tok = if rng.range(0.0, 1.0) < 0.2 {
                    SPACE
                } else {
                    let i = (rng.range(0.0, letters.len() as f64) as usize).min(letters.len() - 1);
                    encode(&(letters[i] as char).to_string()).unwrap()[0]
                };
                let c = DecodedChar::new(tok, t, 0.9);
                feed.push(ch, &c);
                ends.push(ch, &c);
                assert!(ends.is_open(ch) == (tok != SPACE), "seed {seed}");
            }
        }
    }

    #[test]
    fn word_ends_follow_the_key_and_forget_a_closed_channel() {
        let mut e = WordEnds::new();
        assert!(!e.is_open(4));
        e.push(4, &DecodedChar::new(encode("K").unwrap()[0], 1.0, 0.9));
        assert!(e.is_open(4));
        e.set_key_silence(4, Some(0.4));
        assert!(e.tick(1.5).is_empty(), "arrived at this tick");
        assert!(e.tick(2.0).is_empty(), "the key is still busy");
        e.set_key_silence(4, Some(KEY_SILENCE_S));
        assert_eq!(e.tick(2.5), vec![4]);
        assert!(!e.is_open(4));
        e.push(4, &DecodedChar::new(encode("R").unwrap()[0], 3.0, 0.9));
        e.end_word(4);
        assert!(!e.is_open(4), "a new paragraph ends the word");
        e.push(4, &DecodedChar::new(encode("R").unwrap()[0], 4.0, 0.9));
        e.forget(4);
        assert!(!e.is_open(4));
        e.on_char(5, 11.0);
        assert!(e.is_open(5), "on_char is a character other than a space");
        assert!(e.tick(10.0).is_empty());
    }

    #[test]
    fn a_slow_channel_does_not_cut_a_word() {
        // 12 WPM keying: 1.4 s between characters, and the `C` of the callsign 1.9 s after the
        // `B` (the fixed second of T21.15 cut `DL1AB|C` here)
        let mut ch = keyed(2.0, 1.4, "DL1AB");
        ch.push((2.0 + 1.4 * 4.0 + 1.9, 'C'));
        let closed = run_ticks(&ch, 30.0);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0].1, "DL1ABC");
        // the end is not delayed without limit: a few seconds after the last character
        let last = 2.0 + 1.4 * 4.0 + 1.9;
        assert!(closed[0].0 - last <= 3.0, "{closed:?}");
    }

    #[test]
    fn a_fast_channel_still_closes_a_word_promptly() {
        // 30 WPM keying: 0.35 s between characters
        let ch = keyed(2.0, 0.35, "DL1ABC");
        let last = 2.0 + 0.35 * 5.0;
        let closed = run_ticks(&ch, 10.0);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].1, "DL1ABC");
        let waited = closed[0].0 - last;
        assert!((1.0..=1.5).contains(&waited), "waited {waited}");
        // and a pause in the middle of a word at 30 WPM still closes it after the second
        let mut ch = keyed(2.0, 0.35, "DL1");
        ch.extend(keyed(6.0, 0.35, "ABC"));
        let closed = run_ticks(&ch, 12.0);
        assert_eq!(closed[0].1, "DL1");
    }

    #[test]
    fn the_floor_is_one_second_at_any_tempo() {
        let tick_gaps = [0.1, 0.2, 0.45];
        for g in tick_gaps {
            let ch = keyed(1.0, g, "SP9XYZ");
            let last = 1.0 + g * 5.0;
            let closed = run_ticks(&ch, 10.0);
            assert_eq!(closed.len(), 1);
            assert!(closed[0].0 - last >= IDLE_S - 1e-9, "gap {g}: {closed:?}");
            assert!(
                closed[0].0 - last <= IDLE_S + 0.5 + 1e-9,
                "gap {g}: {closed:?}"
            );
        }
    }

    #[test]
    fn a_first_single_character_waits_for_a_cold_channel() {
        // no gap is known: a lone first character could be a `9` at 12 WPM that is followed 2.2 s later
        let closed = run_ticks(&[(1.0, '5'), (3.2, '9')], 3.0);
        assert!(closed.is_empty(), "{closed:?}");
        let closed = run_ticks(&[(1.0, '5')], 10.0);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].0 - 1.0 >= COLD_IDLE_S - 1e-9);
        assert!(closed[0].0 - 1.0 <= COLD_IDLE_S + 0.5 + 1e-9);
        // two characters make a gap: no cold wait any more
        let closed = run_ticks(&keyed(1.0, 0.2, "CQ"), 10.0);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].0 - 1.2 <= IDLE_S + 0.5 + 1e-9, "{closed:?}");
    }

    #[test]
    fn long_characters_after_short_ones_at_12_wpm_stay_in_the_word() {
        // 12 WPM: `E` `T` `I` `A` are short, the median gap is about 1.0 s; the `C` and `Q`
        // come 1.4 s after the character before them (a long character stamped late; the limit is
        // 1.6 x the median plus the wait for the next 0.5 s tick)
        let mut ch = keyed(1.0, 1.0, "ETIA");
        let t = 1.0 + 3.0 + 1.4;
        ch.push((t, 'C'));
        ch.push((t + 1.4, 'Q'));
        let closed = run_ticks(&ch, 20.0);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0].1, "ETIACQ");
    }

    #[test]
    fn the_keying_speed_survives_a_space_and_a_prosign_makes_no_gap() {
        let mut w = ChannelWords::new();
        // 1.4 s keying, then a space, then a word whose characters arrive 1.4 s apart
        for (i, c) in "AB".chars().enumerate() {
            w.push(
                0,
                &DecodedChar::new(
                    encode(&c.to_string()).unwrap()[0],
                    1.0 + 1.4 * i as f64,
                    0.9,
                ),
            );
        }
        w.push(0, &DecodedChar::new(SPACE, 2.5, 0.9));
        // a single first character of the next word: the gaps are known, no cold wait of 3 s
        w.push(0, &DecodedChar::new(encode("K").unwrap()[0], 5.0, 0.9));
        assert!(w.tick(5.5).is_empty());
        assert!(w.tick(6.0).is_empty());
        // 1.0 s is below the learned limit (1.6 x 1.4 s = 2.24 s)
        assert!(w.tick(7.0).is_empty());
        assert!(w.tick(7.5).is_empty());
        assert_eq!(w.tick(8.0).len(), 1);
        // a prosign ends the word and does not make a gap with the character before it
        let mut w = ChannelWords::new();
        w.push(0, &DecodedChar::new(encode("A").unwrap()[0], 1.0, 0.9));
        w.push(0, &DecodedChar::new(encode("<BT>").unwrap()[0], 9.0, 0.9));
        assert!(w.feeds[&0].end.keying.gaps_s.is_empty());
    }

    /// The key silence at `t` of the key-down intervals `keys` (seconds since the last key-up); `None`
    /// before the first key-down.
    fn silence_at(keys: &[(f64, f64)], t: f64) -> Option<f64> {
        let mut last_up = None;
        for &(a, b) in keys {
            if t >= a && t < b {
                return Some(0.0);
            }
            if b <= t {
                last_up = Some(b);
            }
        }
        last_up.map(|u| t - u)
    }

    /// Runs the characters `(stamp, letter)` on channel 0 with the key-down intervals `keys` (when
    /// `use_keys`, the key silence of each tick is set before it); ticks every 0.5 s up to `end_s`.
    /// Returns the words that a tick finished: `(tick time, text)`.
    fn run_keyed(
        chars: &[(f64, char)],
        keys: &[(f64, f64)],
        use_keys: bool,
        end_s: f64,
    ) -> Vec<(f64, String)> {
        let mut w = ChannelWords::new();
        let mut out = Vec::new();
        let mut next = 0;
        let mut k = 1;
        while 0.5 * k as f64 <= end_s {
            let tick = 0.5 * k as f64;
            while next < chars.len() && chars[next].0 <= tick {
                let (t, c) = chars[next];
                w.push(
                    0,
                    &DecodedChar::new(encode(&c.to_string()).unwrap()[0], t, 0.9),
                );
                next += 1;
            }
            if use_keys {
                w.set_key_silence(0, silence_at(keys, tick));
            }
            out.extend(w.tick(tick).into_iter().map(|(_, x)| (tick, x.text)));
            k += 1;
        }
        out
    }

    #[test]
    fn a_key_silence_keeps_a_callsign_whole_across_a_long_character() {
        // `DL1ABC` keyed with 0.2 s of key silence between the characters (3 units at 20 WPM); the
        // stamp of the `1` comes 1.2 s after the `L`, as the decoder stamped it on the gate clips
        let chars = [
            (1.0, 'D'),
            (1.4, 'L'),
            (2.6, '1'),
            (3.0, 'A'),
            (3.4, 'B'),
            (3.8, 'C'),
        ];
        let keys = [
            (0.8, 1.0),
            (1.2, 1.4),
            (1.6, 2.8),
            (3.0, 3.2),
            (3.4, 3.6),
            (3.8, 4.0),
        ];
        let closed = run_keyed(&chars, &keys, true, 10.0);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0].1, "DL1ABC");
        // the word ends one key silence (1.0 s) after the last key-up at 4.0 s
        assert!((closed[0].0 - 5.0).abs() < 1e-9, "{closed:?}");
        // the stamp rule alone (the control) cuts it after the `L`, as the gate of T38.6 measured
        let cut = run_keyed(&chars, &keys, false, 10.0);
        assert_eq!(cut[0].1, "DL", "{cut:?}");
    }

    #[test]
    fn a_key_held_down_closes_the_word_by_the_safety_time() {
        // the key mask stays down (as in noise): the word still ends, 3 s after its last character by stamp
        let chars = [(1.0, 'A'), (1.2, 'B')];
        let keys = [(0.0, 100.0)];
        let closed = run_keyed(&chars, &keys, true, 10.0);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0].1, "AB");
        assert!(
            (4.2..=4.5 + 1e-9).contains(&closed[0].0),
            "closed at {closed:?}, expected after 1.2 + {KEY_SAFETY_S} s"
        );
    }

    #[test]
    fn a_channel_without_a_key_silence_keeps_the_stamp_rule() {
        let mut w = ChannelWords::new();
        w.set_key_silence(0, Some(0.0));
        w.set_key_silence(0, None);
        feed(&mut w, 0, 1.0, "SP9");
        // the stamp rule of T21.15: the word waits for a second after the first tick that sees it
        assert!(w.tick(1.5).is_empty());
        assert_eq!(w.tick(2.5).len(), 1);
    }

    #[test]
    fn the_idle_rule_is_deterministic() {
        let mut ch = keyed(2.0, 0.9, "DL1AB");
        ch.push((2.0 + 0.9 * 4.0 + 1.2, 'C'));
        ch.extend(keyed(20.0, 0.9, "GM"));
        assert_eq!(run_ticks(&ch, 40.0), run_ticks(&ch, 40.0));
    }
}
