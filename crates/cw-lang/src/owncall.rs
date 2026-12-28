//! Detection of the operator's own callsign in the decoded stream (T15.7): exact (also glued to
//! the next word), near (one mistake typical of CW) and partial (a fragment ending in `?`).
//!
//! The matcher works on tokens and times from the engine; it reads no clock and holds no
//! randomness. Per channel it keeps the current word (at most [`MAX_WORD`] characters).

use crate::calls::CallBook;
use crate::wordfeed::idle_from_gaps;
use cw_core::decoder::DecodedChar;
use cw_core::morse::morse_distance;
use cw_core::score::{callsign_shaped, edit_distance};
use cw_core::token::{encode, token_str, SPACE};
use std::collections::BTreeMap;
use thiserror::Error;

/// Longest word kept per channel, in characters; older ones are dropped from the start.
pub const MAX_WORD: usize = 32;

/// The least time with no new character after which a word is finished by
/// [`OwnCallMatcher::tick`] (by the clock of `tick`, i.e. since the characters *arrived*, not
/// since the decoder stamped them: the decoder's latency would otherwise cut words in the
/// middle). A channel keying slowly waits longer: see [`OwnCallMatcher::tick`].
pub const WORD_IDLE_S: f64 = crate::wordfeed::IDLE_S;

/// How many of the latest gaps between the stamps of characters (inside a word) the idle time is
/// estimated from (the word feed of the notes uses the same rule with another factor, T21.15).
const GAP_HISTORY: usize = crate::wordfeed::GAP_HISTORY;

/// The idle time of a channel is this many times the median gap between the stamps of its
/// characters (but never less than [`WORD_IDLE_S`]). A digit `9` or `0` comes up to ~1.6 times
/// later than the gaps before it, and a short letter before it pulls the median down.
const IDLE_K: f64 = 3.0;

/// The token of `?`.
const QUESTION: u8 = 39;

/// Errors of the matcher.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum OwnCallError {
    /// The callsign has no callsign shape or is shorter than 3 characters.
    #[error("not a callsign: '{0}'")]
    InvalidCall(String),
}

/// Settings of the matcher.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnCallConfig {
    /// The operator's callsign (made upper case).
    pub call: String,
    /// Characters below this confidence do not count for an exact hit.
    pub min_conf: f32,
    /// Largest [`morse_distance`] of a near hit.
    pub near_max: f32,
    /// After a hit, the same or a weaker kind on that channel is ignored for this long
    /// (stream time).
    pub cooldown_s: f64,
}

impl OwnCallConfig {
    /// The defaults for `call`: confidence 0.6 (like `CallTracker`), near 2.0 (tuned), 4 s.
    pub fn with_call(call: &str) -> Self {
        OwnCallConfig {
            call: call.to_string(),
            min_conf: 0.6,
            near_max: 2.0,
            cooldown_s: 4.0,
        }
    }
}

/// How sure the hit is; later variants are stronger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OwnCallKind {
    /// A fragment ending in `?`.
    Partial,
    /// One typical mistake away.
    Near,
    /// The callsign itself, with every character confident.
    Exact,
}

impl OwnCallKind {
    /// The name in JSON and in the event and session logs: `exact`, `near` or `partial`.
    pub fn as_str(self) -> &'static str {
        match self {
            OwnCallKind::Exact => "exact",
            OwnCallKind::Near => "near",
            OwnCallKind::Partial => "partial",
        }
    }
}

/// A hit.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnCallHit {
    /// How sure.
    pub kind: OwnCallKind,
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first character of the matching part.
    pub t_start: f64,
    /// Stream time of its last character.
    pub t_end: f64,
    /// The word as decoded.
    pub heard: String,
    /// Morse distance to the callsign (0 for exact and partial).
    pub cost: f32,
}

#[derive(Clone, Copy, Debug)]
struct WChar {
    token: u8,
    conf: f32,
    t: f64,
}

#[derive(Clone, Debug, Default)]
struct ChanState {
    word: Vec<WChar>,
    /// The `tick` clock at the first tick after the last character arrived.
    arrived_s: f64,
    /// A character arrived since the last tick.
    touched: bool,
    /// The stamp of the previous character of the current word (none at its start).
    prev_stamp_s: Option<f64>,
    /// The latest gaps between the stamps of neighbouring characters inside a word (at most
    /// [`GAP_HISTORY`]); it survives the end of a word, because it is the keying speed of the
    /// channel.
    gaps_s: Vec<f64>,
    last_hit: Option<(OwnCallKind, f64)>,
}

/// Looks for the operator's callsign in the characters of every channel.
#[derive(Clone, Debug)]
pub struct OwnCallMatcher {
    cfg: OwnCallConfig,
    /// The callsign as tokens.
    own: Vec<u8>,
    /// The part before the first `/` when the callsign has a suffix, as tokens.
    core: Option<Vec<u8>>,
    /// Other callsigns (a near hit that is one of them is no hit).
    others: Option<CallBook>,
    channels: BTreeMap<u32, ChanState>,
    /// The latest time given to `tick` (0 before the first call).
    clock_s: f64,
}

impl ChanState {
    /// How long without a new character ends the word: the keying speed of the channel (the
    /// median gap between the stamps of characters inside a word) decides, with [`WORD_IDLE_S`] as the floor.
    fn idle_s(&self) -> f64 {
        // a word that ends in `?` can only be a partial hit and nothing that follows can
        // improve it (noise after it only spoils it): no waiting for a slow channel
        if self.word.last().is_some_and(|c| c.token == QUESTION) {
            return WORD_IDLE_S;
        }
        idle_from_gaps(&self.gaps_s, self.word.len(), IDLE_K)
    }
}

fn text_of(word: &[WChar]) -> String {
    word.iter()
        .map(|c| token_str(c.token).unwrap_or("?"))
        .collect()
}

impl OwnCallMatcher {
    /// Builds the matcher. The book (optional) is used to reject a near hit that is another
    /// known callsign.
    pub fn new(cfg: OwnCallConfig, book: Option<&CallBook>) -> Result<Self, OwnCallError> {
        let call = cfg.call.trim().to_uppercase();
        if !callsign_shaped(&call) {
            return Err(OwnCallError::InvalidCall(cfg.call));
        }
        let own = encode(&call).map_err(|_| OwnCallError::InvalidCall(call.clone()))?;
        let core = call.split_once('/').and_then(|_| {
            let longest = call.split('/').max_by_key(|p| p.len())?;
            (longest.len() < call.len())
                .then(|| encode(longest).ok())
                .flatten()
        });
        Ok(OwnCallMatcher {
            cfg: OwnCallConfig { call, ..cfg },
            own,
            core,
            others: book.cloned(),
            channels: BTreeMap::new(),
            clock_s: 0.0,
        })
    }

    /// The callsign the matcher looks for (upper case).
    pub fn call(&self) -> &str {
        &self.cfg.call
    }

    /// Takes one decoded character. Returns a hit when this character completes an exact one
    /// (without waiting for a space) or ends a word with a near or partial one.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) -> Option<OwnCallHit> {
        // the token that ends a word: a space, or a prosign (BT, AR, SK, KN, AS, ERR)
        let ends = ch.token == SPACE || (42..=48).contains(&ch.token) && ch.token != 44;
        if ends {
            return self.finish(channel);
        }
        let st = self.channels.entry(channel).or_default();
        if ch.is_word_cut() {
            st.word.clear();
            st.prev_stamp_s = None;
            return None;
        }
        st.touched = true;
        if let Some(p) = st.prev_stamp_s.replace(ch.time_s) {
            let gap = ch.time_s - p;
            if gap > 0.0 {
                if st.gaps_s.len() == GAP_HISTORY {
                    st.gaps_s.remove(0);
                }
                st.gaps_s.push(gap);
            }
        }
        st.word.push(WChar {
            token: ch.token,
            conf: ch.confidence,
            t: ch.time_s,
        });
        if st.word.len() > MAX_WORD {
            st.word.remove(0);
        }
        let hit = self.exact_ending_here(channel)?;
        self.accept(channel, hit)
    }

    /// Sets the clock of arrivals to `now_s` (stream time, non-decreasing; call it as often as
    /// the engine reports a status) and finishes words with no new character for
    /// `max(`[`WORD_IDLE_S`]`, k ×` the median of the latest gaps between characters on the
    /// channel`)` (a slowly keyed channel waits longer); returns the first hit. A space from the decoder finishes a word at once.
    pub fn tick(&mut self, now_s: f64) -> Option<OwnCallHit> {
        self.clock_s = self.clock_s.max(now_s);
        let now_s = self.clock_s;
        // characters that arrived since the last tick are "seen" at this tick: a decoder (or a
        // source read in big blocks) may deliver them in bursts, and a gap between bursts is not
        // silence on the channel
        for s in self.channels.values_mut() {
            if s.touched {
                s.touched = false;
                s.arrived_s = now_s;
            }
        }
        let idle: Vec<u32> = self
            .channels
            .iter()
            .filter(|(_, s)| !s.word.is_empty() && now_s - s.arrived_s >= s.idle_s())
            .map(|(&id, _)| id)
            .collect();
        idle.into_iter().find_map(|id| self.finish(id))
    }

    /// The channel was closed: finishes its word and forgets the channel.
    pub fn channel_closed(&mut self, channel: u32) -> Option<OwnCallHit> {
        let hit = self.finish(channel);
        self.channels.remove(&channel);
        hit
    }

    /// An exact hit whose last character is the one just pushed.
    fn exact_ending_here(&self, channel: u32) -> Option<OwnCallHit> {
        let st = self.channels.get(&channel)?;
        let n = self.own.len();
        let w = &st.word;
        if w.len() < n {
            return None;
        }
        let tail = &w[w.len() - n..];
        let same = tail.iter().zip(&self.own).all(|(c, &t)| c.token == t);
        if !same || tail.iter().any(|c| c.conf < self.cfg.min_conf) {
            return None;
        }
        Some(OwnCallHit {
            kind: OwnCallKind::Exact,
            channel,
            t_start: tail[0].t,
            t_end: tail[n - 1].t,
            heard: text_of(w),
            cost: 0.0,
        })
    }

    /// Ends the current word of `channel` and looks for a near or partial hit in it.
    fn finish(&mut self, channel: u32) -> Option<OwnCallHit> {
        let st = self.channels.get_mut(&channel)?;
        let word = std::mem::take(&mut st.word);
        st.prev_stamp_s = None;
        if word.is_empty() {
            return None;
        }
        let hit = self.end_of_word(channel, &word)?;
        self.accept(channel, hit)
    }

    fn end_of_word(&self, channel: u32, word: &[WChar]) -> Option<OwnCallHit> {
        let tokens: Vec<u8> = word.iter().map(|c| c.token).collect();
        let heard = text_of(word);
        let (t_start, t_end) = (word[0].t, word[word.len() - 1].t);
        let hit = |kind, cost| OwnCallHit {
            kind,
            channel,
            t_start,
            t_end,
            heard: heard.clone(),
            cost,
        };
        let n = self.own.len();
        // an exact substring that the confidence rule rejected: near when exactly one
        // character is doubtful (a clean one was reported by `push` already)
        let window_hit = |target: &[u8]| {
            tokens.windows(target.len()).enumerate().any(|(i, w)| {
                w == target
                    && word[i..i + target.len()]
                        .iter()
                        .filter(|c| c.conf < self.cfg.min_conf)
                        .count()
                        == 1
            })
        };
        if tokens.contains(&QUESTION) {
            // partial: a fragment ending in `?`
            if tokens.last() == Some(&QUESTION) {
                let core = &tokens[..tokens.len() - 1];
                if !core.contains(&QUESTION) && self.is_fragment(core) {
                    return Some(hit(OwnCallKind::Partial, 0.0));
                }
            }
            return None;
        }
        let text = heard.as_str();
        if !callsign_shaped(text) && !window_hit(&self.own) {
            return None;
        }
        // exact in the word with every character confident was reported by `push`
        let clean = tokens.windows(n).enumerate().any(|(i, w)| {
            w == self.own.as_slice() && word[i..i + n].iter().all(|c| c.conf >= self.cfg.min_conf)
        });
        if clean {
            return None;
        }
        if window_hit(&self.own) {
            return Some(hit(OwnCallKind::Near, 0.0));
        }
        if let Some(core) = &self.core {
            if tokens.windows(core.len()).any(|w| w == core.as_slice()) {
                return Some(hit(OwnCallKind::Near, morse_distance(&tokens, &self.own)));
            }
        }
        let d = morse_distance(&tokens, &self.own);
        if d <= self.cfg.near_max
            && edit_distance(&tokens, &self.own) <= 2
            && !self.is_other_call(text)
        {
            return Some(hit(OwnCallKind::Near, d));
        }
        None
    }

    /// A fragment of the callsign for a partial hit: at least 2 characters at the start or the
    /// end, or at least 3 characters anywhere inside.
    fn is_fragment(&self, core: &[u8]) -> bool {
        let n = core.len();
        if n < 2 || n > self.own.len() {
            return false;
        }
        if self.own.starts_with(core) || self.own.ends_with(core) {
            return true;
        }
        n >= 3 && self.own.windows(n).any(|w| w == core)
    }

    fn is_other_call(&self, word: &str) -> bool {
        word != self.cfg.call && self.others.as_ref().is_some_and(|b| b.contains(word))
    }

    /// Applies the cooldown: a hit of the same or a weaker kind soon after the last one is dropped.
    fn accept(&mut self, channel: u32, hit: OwnCallHit) -> Option<OwnCallHit> {
        let st = self.channels.entry(channel).or_default();
        if let Some((kind, t)) = st.last_hit {
            if hit.kind <= kind && hit.t_end - t < self.cfg.cooldown_s {
                return None;
            }
        }
        st.last_hit = Some((hit.kind, hit.t_end));
        Some(hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    #[test]
    fn kind_names() {
        assert_eq!(OwnCallKind::Exact.as_str(), "exact");
        assert_eq!(OwnCallKind::Near.as_str(), "near");
        assert_eq!(OwnCallKind::Partial.as_str(), "partial");
    }

    const OWN: &str = "SP9XYZ";

    fn matcher(book: Option<&CallBook>) -> OwnCallMatcher {
        OwnCallMatcher::new(OwnCallConfig::with_call(OWN), book).unwrap()
    }

    /// Feeds `text` char by char (`conf` each) from time `t0` at 0.1 s per character; a
    /// trailing space ends the last word. Returns every hit.
    fn feed(m: &mut OwnCallMatcher, ch: u32, text: &str, conf: f32, t0: f64) -> Vec<OwnCallHit> {
        let mut out = Vec::new();
        let mut tokens = encode(text.trim_start()).unwrap();
        if text.ends_with(' ') {
            tokens.push(SPACE); // `encode` drops trailing spaces
        }
        for (i, tok) in tokens.into_iter().enumerate() {
            let c = DecodedChar::new(tok, t0 + 0.1 * i as f64, conf);
            out.extend(m.push(ch, &c));
        }
        out
    }

    fn kinds(h: &[OwnCallHit]) -> Vec<OwnCallKind> {
        h.iter().map(|x| x.kind).collect()
    }

    #[test]
    fn exact_fires_once_at_the_sixth_character() {
        let mut m = matcher(None);
        let hits = feed(&mut m, 0, "SP9XYZ", 0.9, 10.0);
        assert_eq!(kinds(&hits), vec![OwnCallKind::Exact]);
        let h = &hits[0];
        assert!((h.t_start - 10.0).abs() < 1e-9 && (h.t_end - 10.5).abs() < 1e-9);
        // the space after it does not repeat the hit
        let more = feed(&mut m, 0, " 5NN ", 0.9, 10.6);
        assert!(more.is_empty());
    }

    #[test]
    fn exact_inside_a_glued_word() {
        let mut m = matcher(None);
        let hits = feed(&mut m, 0, "SP9XYZ5NN", 0.9, 1.0);
        assert_eq!(kinds(&hits), vec![OwnCallKind::Exact]);
        assert_eq!(hits[0].heard, "SP9XYZ");
    }

    #[test]
    fn a_doubtful_character_makes_it_near_at_the_end_of_the_word() {
        let mut m = matcher(None);
        let mut hits = Vec::new();
        let mut tokens = encode("SP9XYZ").unwrap();
        tokens.push(SPACE);
        for (i, tok) in tokens.into_iter().enumerate() {
            let conf = if i == 3 { 0.3 } else { 0.9 };
            hits.extend(m.push(0, &DecodedChar::new(tok, 5.0 + 0.1 * i as f64, conf)));
        }
        assert_eq!(kinds(&hits), vec![OwnCallKind::Near]);
    }

    #[test]
    fn one_typical_mistake_is_near_unless_the_book_knows_the_word() {
        let mut m = matcher(None);
        let hits = feed(&mut m, 0, "SP9XYS ", 0.9, 1.0);
        assert_eq!(kinds(&hits), vec![OwnCallKind::Near]);
        assert!((hits[0].cost - 2.0).abs() < 1e-6);
        let book = CallBook::from_calls(["SP9XYS".to_string()]);
        let mut m = matcher(Some(&book));
        assert!(feed(&mut m, 0, "SP9XYS ", 0.9, 1.0).is_empty());
    }

    #[test]
    fn partial_fragments_ending_in_a_question_mark() {
        for w in ["SP9?", "XYZ?", "9XY?"] {
            let mut m = matcher(None);
            let hits = feed(&mut m, 0, &format!("{w} "), 0.9, 1.0);
            assert_eq!(kinds(&hits), vec![OwnCallKind::Partial], "{w}");
        }
        for w in ["S?", "SP8?", "YZ", "Q?"] {
            let mut m = matcher(None);
            assert!(
                feed(&mut m, 0, &format!("{w} "), 0.9, 1.0).is_empty(),
                "{w}"
            );
        }
    }

    #[test]
    fn another_callsign_far_away_is_nothing() {
        let mut m = matcher(None);
        assert!(feed(&mut m, 0, "DL1ABC ", 0.9, 1.0).is_empty());
        assert!(feed(&mut m, 0, "SP9ABC ", 0.9, 5.0).is_empty()); // three characters differ
    }

    #[test]
    fn the_cooldown_drops_equal_or_weaker_hits_but_not_stronger_ones() {
        let mut m = matcher(None);
        assert_eq!(feed(&mut m, 0, "SP9XYZ ", 0.9, 10.0).len(), 1);
        // a second exact one 1 s later: dropped
        assert!(feed(&mut m, 0, "SP9XYZ ", 0.9, 11.0).is_empty());
        // after the cooldown it counts again
        assert_eq!(feed(&mut m, 0, "SP9XYZ ", 0.9, 20.0).len(), 1);
        // a weaker kind right after a stronger one: dropped
        assert!(feed(&mut m, 0, "SP9XYS ", 0.9, 21.0).is_empty());
        // another channel has its own cooldown
        assert_eq!(feed(&mut m, 1, "SP9XYZ ", 0.9, 21.0).len(), 1);
        // a stronger kind passes: partial, then exact within the cooldown
        let mut m = matcher(None);
        assert_eq!(
            kinds(&feed(&mut m, 0, "SP9? ", 0.9, 1.0)),
            vec![OwnCallKind::Partial]
        );
        assert_eq!(
            kinds(&feed(&mut m, 0, "SP9XYZ ", 0.9, 2.0)),
            vec![OwnCallKind::Exact]
        );
    }

    #[test]
    fn tick_and_channel_close_finish_a_word() {
        let mut m = matcher(None);
        m.tick(1.0);
        assert!(feed(&mut m, 0, "SP9XYS", 0.9, 1.0).is_empty());
        assert!(m.tick(1.8).is_none(), "not idle for a second yet");
        let h = m.tick(3.0).unwrap();
        assert_eq!(h.kind, OwnCallKind::Near);
        let mut m = matcher(None);
        assert!(feed(&mut m, 0, "SP9XYS", 0.9, 1.0).is_empty());
        assert_eq!(m.channel_closed(0).unwrap().kind, OwnCallKind::Near);
        assert!(m.channel_closed(0).is_none());
    }

    #[test]
    fn decoder_latency_does_not_cut_a_word_in_the_middle() {
        // characters are stamped 0.6 s apart but arrive in bursts 0.5 s apart on the tick clock
        let mut m = matcher(None);
        let mut hits = Vec::new();
        for (i, tok) in encode("SP9XYZ").unwrap().into_iter().enumerate() {
            hits.extend(m.tick(10.0 + 0.5 * i as f64));
            hits.extend(m.push(0, &DecodedChar::new(tok, 5.0 + 0.6 * i as f64, 0.9)));
        }
        assert_eq!(kinds(&hits), vec![OwnCallKind::Exact]);
        // a word whose characters keep arriving is not finished by the clock
        let mut m = matcher(None);
        m.tick(1.0);
        assert!(feed(&mut m, 0, "SP9XY", 0.9, 0.0).is_empty());
        assert!(m.tick(1.9).is_none());
    }

    #[test]
    fn characters_delivered_in_big_bursts_do_not_cut_a_word() {
        // a source read in one-second blocks: three characters per burst, a status after each
        let mut m = matcher(None);
        let toks = encode("SP9XYZ").unwrap();
        let mut hits = Vec::new();
        for (burst, chunk) in toks.chunks(3).enumerate() {
            for (i, &tok) in chunk.iter().enumerate() {
                hits.extend(m.push(
                    0,
                    &DecodedChar::new(tok, 4.0 + burst as f64 + 0.3 * i as f64, 0.9),
                ));
            }
            hits.extend(m.tick(5.0 + burst as f64));
        }
        assert_eq!(kinds(&hits), vec![OwnCallKind::Exact]);
    }

    /// Characters of `text` arriving every `step_s` seconds from `t0`, a tick every 0.25 s of
    /// the arrival clock; the clock runs on to `until_s`. Returns every hit with the tick time.
    fn feed_slowly(
        m: &mut OwnCallMatcher,
        text: &str,
        t0: f64,
        step_s: f64,
        until_s: f64,
    ) -> Vec<(f64, OwnCallHit)> {
        let toks = encode(text).unwrap();
        let mut out = Vec::new();
        let mut next_char = 0usize;
        let mut now = t0;
        while now <= until_s {
            if next_char < toks.len() && now >= t0 + step_s * next_char as f64 - 1e-9 {
                let c = DecodedChar::new(toks[next_char], now - 0.5, 0.9);
                out.extend(m.push(0, &c).map(|h| (now, h)));
                next_char += 1;
            }
            out.extend(m.tick(now).map(|h| (now, h)));
            now += 0.25;
        }
        out
    }

    #[test]
    fn slow_keying_does_not_cut_the_callsign_in_the_middle() {
        // 20 WPM: a `9` arrives about 1.3 s after the previous character
        for step in [1.3, 1.75, 2.5] {
            let mut m = matcher(None);
            let hits = feed_slowly(&mut m, "SP9XYZ", 10.0, step, 10.0 + 6.0 * step + 12.0);
            let kinds: Vec<_> = hits.iter().map(|h| h.1.kind).collect();
            assert_eq!(kinds, vec![OwnCallKind::Exact], "step {step}");
            assert_eq!(hits[0].1.heard, "SP9XYZ");
        }
    }

    #[test]
    fn real_silence_after_slow_characters_still_ends_the_word() {
        // `SP9?` at one character per 1.3 s, then nothing: a Partial hit after the floor idle time
        // (a word that ends in `?` cannot improve)
        let mut m = matcher(None);
        let hits = feed_slowly(&mut m, "SP9?", 10.0, 1.3, 40.0);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].1.kind, OwnCallKind::Partial);
        let waited = hits[0].0 - (10.0 + 3.0 * 1.3);
        assert!(
            (WORD_IDLE_S..WORD_IDLE_S + 0.6).contains(&waited),
            "{waited}"
        );
        // a word that does not end in `?` waits for a few gaps of its channel, but ends
        let mut m = matcher(None);
        let hits = feed_slowly(&mut m, "SP9XYS", 10.0, 1.3, 60.0);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].1.kind, OwnCallKind::Near);
        let waited = hits[0].0 - (10.0 + 5.0 * 1.3);
        assert!(
            (IDLE_K * 1.3 - 0.3..IDLE_K * 1.3 + 0.6).contains(&waited),
            "{waited}"
        );
        // a fast channel keeps the floor
        let mut m = matcher(None);
        let hits = feed_slowly(&mut m, "SP9XYS", 10.0, 0.3, 30.0);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0 - (10.0 + 5.0 * 0.3) < WORD_IDLE_S + 0.6);
    }

    #[test]
    fn only_gaps_inside_a_word_count_as_keying_speed() {
        // a space ends a word at once whatever the speed, and the gap across the space is not
        // counted as a gap inside a word
        let mut m = matcher(None);
        feed_slowly(&mut m, "SP", 1.0, 0.3, 3.0);
        assert!(m.push(0, &DecodedChar::new(SPACE, 3.0, 0.9)).is_none());
        let st = &m.channels[&0];
        assert!(st.word.is_empty() && st.prev_stamp_s.is_none());
        assert!(st.gaps_s.len() <= 1);
        m.tick(60.0);
        assert!(m.channels[&0].gaps_s.len() <= 1, "a long silence is no gap");
    }

    #[test]
    fn a_prosign_ends_the_word() {
        let mut m = matcher(None);
        let hits = feed(&mut m, 0, "SP9XYS<AR>", 0.9, 1.0);
        assert_eq!(kinds(&hits), vec![OwnCallKind::Near]);
    }

    #[test]
    fn a_very_long_word_does_not_panic() {
        let mut m = matcher(None);
        let long = "A1".repeat(60);
        assert!(feed(&mut m, 0, &long, 0.9, 1.0).is_empty());
        assert!(m.tick(100.0).is_none());
        // the call still works after the overflow
        assert_eq!(feed(&mut m, 0, " SP9XYZ", 0.9, 120.0).len(), 1);
    }

    #[test]
    fn a_callsign_with_a_suffix_needs_all_of_it_for_exact() {
        let mut m = OwnCallMatcher::new(OwnCallConfig::with_call("sp9xyz/p"), None).unwrap();
        assert_eq!(m.call(), "SP9XYZ/P");
        assert_eq!(
            kinds(&feed(&mut m, 0, "SP9XYZ/P", 0.9, 1.0)),
            vec![OwnCallKind::Exact]
        );
        let mut m = OwnCallMatcher::new(OwnCallConfig::with_call("SP9XYZ/P"), None).unwrap();
        // the core without the suffix is only near
        assert_eq!(
            kinds(&feed(&mut m, 0, "SP9XYZ ", 0.9, 1.0)),
            vec![OwnCallKind::Near]
        );
    }

    #[test]
    fn invalid_calls_are_rejected() {
        for c in ["", "AB", "HELLO", "12345", "5NN", "SP9?"] {
            assert!(
                OwnCallMatcher::new(OwnCallConfig::with_call(c), None).is_err(),
                "{c}"
            );
        }
        assert!(OwnCallMatcher::new(OwnCallConfig::with_call(" dl1abc "), None).is_ok());
    }

    #[test]
    fn no_exact_hit_for_other_callsigns_of_the_master_scp() {
        let path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/scp/MASTER.SCP"
        ));
        let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
        let calls: Vec<String> = text
            .lines()
            .map(|l| l.trim().to_ascii_uppercase())
            .filter(|c| {
                !c.is_empty() && !c.starts_with('#') && !c.starts_with('!') && !c.contains(OWN)
            })
            .collect();
        assert!(calls.len() > 50);
        let mut rng = Rng::from_seed(15_007);
        let mut m = matcher(None);
        let mut exact = 0;
        for k in 0..1000 {
            let c = &calls[rng.int_range(0, calls.len() as i64 - 1) as usize];
            let hits = feed(&mut m, 0, &format!("{c} "), 0.9, 10.0 + 10.0 * f64::from(k));
            exact += hits.iter().filter(|h| h.kind == OwnCallKind::Exact).count();
        }
        assert_eq!(exact, 0);
    }
}
