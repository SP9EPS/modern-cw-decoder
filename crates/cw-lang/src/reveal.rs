//! The reveal logic of the learning mode (M49, "Learn on Air"): the text of a channel is shown to the
//! learner only after the decoder is `lag` characters or words further, so that the learner has had
//! the chance to copy it by ear first. The decoder is the answer key.
//!
//! The logic is one place for both editions: the window (`cw-app`) and the page (`cw-web`) feed a
//! [`LearnModel`] with the events of the engine and draw its [`LearnSnapshot`]. The mask is a look of
//! the screen only: nothing here changes, removes or replaces a decoded character, and the text that
//! goes to the TNC, the session file and the clipboard is the full text.
//!
//! Rules (all deterministic, no clock of its own):
//! - the lag is counted on the channel's own stream of characters (not on the whole window);
//! - in the unit "characters" a letter is revealed when `lag` letters have come after it; in the unit
//!   "words" a word is revealed when `lag` words have begun after it, so the word being sent is hidden
//!   (for `lag >= 1`); a lag of 0 hides nothing;
//! - the tail would never be revealed (the last `lag` units): it is revealed when the key of the
//!   channel has been silent for [`TAIL_SILENCE_S`], by [`LearnModel::show_all`] and by
//!   [`LearnModel::stop`]; a paragraph that has a successor is always whole;
//! - once revealed, text stays revealed: the revealed time only grows;
//! - the blind mode ([`RevealUnit::Blind`], T49.9) is the lag of infinity: nothing is revealed by the decoder getting further, by the
//!   silence of the key, by a closed channel or by a newer paragraph; only [`LearnModel::show_all`] ("R") and [`LearnModel::stop`] reveal
//!   the text, and a replay shows what the sound has reached (the learner has heard it again).

use crate::over::RowTracker;
use crate::wf_letters::Stamp;
use cw_core::decoder::DecodedChar;
use cw_core::token::{token_str, BLANK, SPACE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The longest lag in characters.
pub const MAX_LAG_CHARS: u8 = 20;
/// The longest lag in words.
pub const MAX_LAG_WORDS: u8 = 5;
/// The default lag (one word).
pub const DEFAULT_LAG: u8 = 1;
/// The silence of the key (seconds) after which the tail of a channel is revealed.
pub const TAIL_SILENCE_S: f64 = 3.0;
/// The paragraphs of a channel the model keeps (older ones are dropped).
const KEEP_PARAGRAPHS: usize = 6;
/// The text of at most this many closed channels is kept, the newest ones: a contest of two days opens thousands (T67.35).
const KEEP_CLOSED: usize = 64;
/// The paragraphs a snapshot holds (the newest ones).
pub const SHOWN_PARAGRAPHS: usize = 3;

/// What the lag counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RevealUnit {
    /// Letters (prosigns count as one).
    Chars,
    /// Words.
    #[default]
    Words,
    /// Blind (T49.9): the text stays hidden until "Show all" (`R`) or a replay; no tail reveal after silence.
    Blind,
}

impl RevealUnit {
    /// The largest delay a setting keeps while this unit is chosen: the blind mode has no delay but keeps the one of the last
    /// unit, so that going back to words or characters does not hide nothing.
    pub fn stored_max_lag(self) -> u8 {
        match self {
            RevealUnit::Blind => MAX_LAG_CHARS,
            u => u.max_lag(),
        }
    }

    /// The stored value: `chars` or `words`.
    pub fn as_str(self) -> &'static str {
        match self {
            RevealUnit::Chars => "chars",
            RevealUnit::Words => "words",
            RevealUnit::Blind => "blind",
        }
    }

    /// Parses a stored value; unknown text gives the default (words).
    pub fn parse(s: &str) -> RevealUnit {
        match s {
            "chars" => RevealUnit::Chars,
            "blind" => RevealUnit::Blind,
            _ => RevealUnit::Words,
        }
    }

    /// The largest lag of the unit (the blind mode has no lag: 0).
    pub fn max_lag(self) -> u8 {
        match self {
            RevealUnit::Chars => MAX_LAG_CHARS,
            RevealUnit::Words => MAX_LAG_WORDS,
            RevealUnit::Blind => 0,
        }
    }
}

/// The unit and the size of the lag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevealConfig {
    /// What the lag counts.
    pub unit: RevealUnit,
    /// The lag, `0..=unit.max_lag()` (0 hides nothing).
    pub lag: u8,
}

impl RevealConfig {
    /// A configuration with the lag limited to the range of the unit.
    pub fn new(unit: RevealUnit, lag: u8) -> Self {
        RevealConfig {
            unit,
            lag: lag.min(unit.max_lag()),
        }
    }
}

impl Default for RevealConfig {
    fn default() -> Self {
        RevealConfig::new(RevealUnit::Words, DEFAULT_LAG)
    }
}

/// How many of the leading items of a text are revealed. `is_space[i]` tells whether item `i` is a
/// space; the others are letters. With `tail_open` everything is revealed (also in the blind mode, where the caller says so only
/// for a replay). A lag of 0 hides nothing, except in the blind mode, which hides everything.
pub fn revealed_prefix(is_space: &[bool], cfg: RevealConfig, tail_open: bool) -> usize {
    let n = is_space.len();
    if tail_open {
        return n;
    }
    if cfg.unit == RevealUnit::Blind {
        return 0;
    }
    let lag = usize::from(cfg.lag.min(cfg.unit.max_lag()));
    if lag == 0 {
        return n;
    }
    match cfg.unit {
        RevealUnit::Blind => 0,
        RevealUnit::Chars => {
            let letters: Vec<usize> = (0..n).filter(|&i| !is_space[i]).collect();
            // the first hidden letter is the `lag`-th from the end
            match letters.len().checked_sub(lag) {
                Some(k) => letters.get(k).copied().unwrap_or(n),
                None => 0,
            }
        }
        RevealUnit::Words => {
            let mut starts = Vec::new();
            let mut in_word = false;
            for (i, &sp) in is_space.iter().enumerate() {
                if !sp && !in_word {
                    starts.push(i);
                }
                in_word = !sp;
            }
            match starts.len().checked_sub(lag) {
                Some(k) => starts.get(k).copied().unwrap_or(n),
                None => 0,
            }
        }
    }
}

/// One character of a row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LearnItem {
    /// The text of the token (a prosign as `<SK>`, a space as `" "`).
    pub text: String,
    /// Confidence of the decoder in the character.
    pub confidence: f32,
    /// The runner-up reading of the decoder and its probability.
    pub alt: Option<(String, f32)>,
    /// The learner may see it; otherwise the screen draws a mask in its place.
    pub revealed: bool,
}

/// One transmission (one row of the screen).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LearnRow {
    /// Stream time of the first letter.
    pub t_start: f64,
    /// The raw text of the decoder.
    pub raw: Vec<LearnItem>,
}

/// What the screen draws for one channel.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LearnSnapshot {
    /// Channel id.
    pub channel: u32,
    /// The newest transmissions, oldest first (at most [`SHOWN_PARAGRAPHS`]).
    pub rows: Vec<LearnRow>,
}

#[derive(Clone, Debug)]
struct RawChar {
    token: u8,
    time: f64,
    conf: f32,
    alt: Option<(u8, f32)>,
}

#[derive(Clone, Debug)]
struct Chan {
    rows: RowTracker,
    chars: Vec<RawChar>,
    /// Index in `chars` of the first letter of each paragraph.
    starts: Vec<usize>,
    /// Seconds of silence of the key, when the decoder reports it.
    silence: Option<f64>,
    /// The stream time of the last status.
    now: f64,
    /// Everything with a time up to this is revealed for good.
    released_t: f64,
    /// The channel was closed: nothing more comes.
    closed: bool,
}

impl Chan {
    fn new(stamp: Option<Stamp>) -> Self {
        Chan {
            rows: RowTracker::new(stamp),
            chars: Vec::new(),
            starts: Vec::new(),
            silence: None,
            now: f64::NEG_INFINITY,
            released_t: f64::NEG_INFINITY,
            closed: false,
        }
    }

    fn last_time(&self) -> f64 {
        self.chars.last().map_or(f64::NEG_INFINITY, |c| c.time)
    }

    /// The key has been silent long enough to reveal the tail: by the silence the decoder reports, else by the stream time
    /// since the last character.
    fn tail_open(&self) -> bool {
        match self.silence {
            Some(s) => s >= TAIL_SILENCE_S,
            None => self.now - self.last_time() >= TAIL_SILENCE_S,
        }
    }

    fn release_all(&mut self) {
        self.released_t = self.released_t.max(self.last_time());
    }

    fn trim(&mut self) {
        if self.starts.len() <= KEEP_PARAGRAPHS {
            return;
        }
        let cut = self.starts[self.starts.len() - KEEP_PARAGRAPHS];
        self.chars.drain(..cut);
        self.starts = self.starts[self.starts.len() - KEEP_PARAGRAPHS..]
            .iter()
            .map(|s| s - cut)
            .collect();
    }
}

fn text_of(token: u8) -> String {
    token_str(token).unwrap_or("?").to_string()
}

/// The learning view of all channels: feed it what the engine reports, draw [`LearnModel::snapshot`].
#[derive(Clone, Debug)]
pub struct LearnModel {
    cfg: RevealConfig,
    /// How the decoder of a new channel stamps its letters.
    stamp: Option<Stamp>,
    chans: BTreeMap<u32, Chan>,
}

impl Default for LearnModel {
    fn default() -> Self {
        LearnModel::new(RevealConfig::default())
    }
}

impl LearnModel {
    /// A model with no text.
    pub fn new(cfg: RevealConfig) -> Self {
        LearnModel {
            cfg,
            stamp: None,
            chans: BTreeMap::new(),
        }
    }

    /// How the decoder of the channels that open from now on stamps its letters (the rows of slow keying, [`RowTracker`]); `None`: RTTY.
    pub fn set_stamp(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
    }

    /// The current configuration.
    pub fn config(&self) -> RevealConfig {
        self.cfg
    }

    /// Changes the unit and the lag; what was revealed stays revealed only if it still fits the new lag or
    /// was released (a larger lag hides the newest text again, as the learner asked).
    pub fn set_config(&mut self, cfg: RevealConfig) {
        self.cfg = RevealConfig::new(cfg.unit, cfg.lag);
    }

    /// A decoded character of `channel`.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) {
        let c = self
            .chans
            .entry(channel)
            .or_insert_with(|| Chan::new(self.stamp));
        let is_space = ch.token == SPACE;
        let row = c.rows.on_char(ch);
        if is_space {
            // spaces before the first letter belong to nothing
            if c.starts.is_empty() {
                return;
            }
        } else if row {
            c.starts.push(c.chars.len());
        }
        c.chars.push(RawChar {
            token: ch.token,
            time: ch.time_s,
            conf: ch.confidence,
            alt: (ch.alt_token != BLANK && ch.alt_prob > 0.0)
                .then_some((ch.alt_token, ch.alt_prob)),
        });
        c.silence = Some(0.0);
        c.trim();
    }

    /// The status of a channel (`EngineEvent::Status`): the silence of its key, if the decoder has one, and the
    /// stream time. A silence of [`TAIL_SILENCE_S`] reveals the tail.
    pub fn on_status(&mut self, channel: u32, key_silence_s: Option<f64>, now_s: f64) {
        if let Some(c) = self.chans.get_mut(&channel) {
            c.silence = key_silence_s;
            c.now = now_s;
            if self.cfg.unit != RevealUnit::Blind && c.tail_open() {
                c.release_all();
            }
        }
    }

    /// A channel was closed: its text is revealed (nothing more will come); not in the blind mode, where only "R" reveals.
    pub fn on_closed(&mut self, channel: u32) {
        if let Some(c) = self.chans.get_mut(&channel) {
            c.closed = true;
        }
        self.forget_closed();
        if self.cfg.unit == RevealUnit::Blind {
            return;
        }
        if let Some(c) = self.chans.get_mut(&channel) {
            c.release_all();
        }
    }

    /// The closed channels that were heard longest ago go when there are more than [`KEEP_CLOSED`].
    fn forget_closed(&mut self) {
        let closed = self.chans.iter().filter(|(_, c)| c.closed);
        let mut closed: Vec<(f64, u32)> = closed.map(|(id, c)| (c.last_time(), *id)).collect();
        closed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let over = closed.len().saturating_sub(KEEP_CLOSED);
        for (_, id) in &closed[..over] {
            self.chans.remove(id);
        }
    }

    /// "Show all": everything decoded so far is revealed, in every channel.
    pub fn show_all(&mut self) {
        for c in self.chans.values_mut() {
            c.release_all();
        }
    }

    /// The decoder stopped: the same as [`LearnModel::show_all`].
    pub fn stop(&mut self) {
        self.show_all();
    }

    /// Forgets all text (a new session).
    pub fn clear(&mut self) {
        self.chans.clear();
    }

    /// The channel whose last character is the newest (the lowest id on a tie): the one a learner follows when
    /// none was chosen.
    pub fn latest_channel(&self) -> Option<u32> {
        let mut best: Option<(u32, f64)> = None;
        for (&id, c) in &self.chans {
            let t = c.last_time();
            if t.is_finite() && best.is_none_or(|(_, bt)| t > bt) {
                best = Some((id, t));
            }
        }
        best.map(|(id, _)| id)
    }

    /// The newest transmissions of `channel`, one row each, with the mask decided.
    pub fn snapshot(&self, channel: u32) -> LearnSnapshot {
        self.snapshot_at(channel, None)
    }

    /// The same as [`LearnModel::snapshot`] as the learner sees it while the sound is replayed (T49.4): with `Some(t)` only the
    /// characters with a stream time up to `t` exist yet, nothing counts as revealed for good (a replay hides the text again and
    /// reveals it at the pace of the sound), and the tail is open when the key was silent for [`TAIL_SILENCE_S`] before `t`.
    /// `None` is the live view.
    pub fn snapshot_at(&self, channel: u32, upto: Option<f64>) -> LearnSnapshot {
        let mut snap = LearnSnapshot {
            channel,
            rows: Vec::new(),
        };
        let Some(c) = self.chans.get(&channel) else {
            return snap;
        };
        // the characters that exist at the moment of the sound (all of them when live)
        let n = upto.map_or(c.chars.len(), |t| c.chars.partition_point(|x| x.time <= t));
        let starts: Vec<usize> = c.starts.iter().copied().take_while(|&s| s < n).collect();
        let np = starts.len();
        let from = np.saturating_sub(SHOWN_PARAGRAPHS);
        let blind = self.cfg.unit == RevealUnit::Blind;
        // blind: live nothing is open (no tail, no older paragraph); a replay shows what the sound has reached
        let tail_open = match upto {
            None => !blind && c.tail_open(),
            Some(t) => blind || (n > 0 && t - c.chars[n - 1].time >= TAIL_SILENCE_S),
        };
        let released_t = if upto.is_some() {
            f64::NEG_INFINITY
        } else {
            c.released_t
        };
        for p in from..np {
            let range = starts[p]..starts.get(p + 1).copied().unwrap_or(n);
            let closed = (p + 1 < np && !blind) || tail_open;
            let chars = &c.chars[range];
            let raw = self.row_items(
                chars.iter().map(|ch| {
                    (
                        ch.time,
                        LearnItem {
                            text: text_of(ch.token),
                            confidence: ch.conf,
                            alt: ch.alt.map(|(t, p)| (text_of(t), p)),
                            revealed: false,
                        },
                    )
                }),
                closed,
                released_t,
            );
            snap.rows.push(LearnRow {
                t_start: c.chars.get(starts[p]).map_or(0.0, |x| x.time),
                raw,
            });
        }
        snap
    }

    /// The stream time of the first letter of the newest word of `channel` that has begun by `upto` (`None`: now): where "from the last
    /// word" starts a replay (T49.4). `None` when the channel has no letter yet.
    pub fn last_word_start(&self, channel: u32, upto: Option<f64>) -> Option<f64> {
        let c = self.chans.get(&channel)?;
        let n = upto.map_or(c.chars.len(), |t| c.chars.partition_point(|x| x.time <= t));
        let mut start = None;
        let mut in_word = false;
        for ch in &c.chars[..n] {
            let space = ch.token == SPACE;
            if !space && !in_word {
                start = Some(ch.time);
            }
            in_word = !space;
        }
        start
    }

    /// Marks which of `items` (time, item) are revealed.
    fn row_items(
        &self,
        items: impl Iterator<Item = (f64, LearnItem)>,
        closed: bool,
        released_t: f64,
    ) -> Vec<LearnItem> {
        let mut items: Vec<(f64, LearnItem)> = items.collect();
        let spaces: Vec<bool> = items.iter().map(|(_, i)| i.text == " ").collect();
        let prefix = revealed_prefix(&spaces, self.cfg, closed);
        for (k, (t, item)) in items.iter_mut().enumerate() {
            item.revealed = k < prefix || *t <= released_t;
        }
        items.into_iter().map(|(_, i)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn flags(s: &str) -> Vec<bool> {
        s.chars().map(|c| c == ' ').collect()
    }

    fn cfg(unit: RevealUnit, lag: u8) -> RevealConfig {
        RevealConfig::new(unit, lag)
    }

    #[test]
    fn the_text_of_closed_channels_does_not_grow_for_ever_and_an_open_one_stays() {
        let mut m = LearnModel::default();
        let char_at = |t| DecodedChar::new(encode("E").unwrap()[0], t, 1.0);
        m.on_char(0, &char_at(1.0)); // never closed
        for id in 1..=(KEEP_CLOSED as u32 + 10) {
            m.on_char(id, &char_at(2.0 + f64::from(id)));
            m.on_closed(id);
        }
        assert_eq!(m.chans.len(), KEEP_CLOSED + 1);
        assert_eq!(m.snapshot(0).rows.len(), 1);
        assert!(m.snapshot(10).rows.is_empty(), "the oldest ones went");
        assert_eq!(m.snapshot(11).rows.len(), 1);
        assert_eq!(m.latest_channel(), Some(KEEP_CLOSED as u32 + 10));
    }

    #[test]
    fn characters_are_revealed_when_the_decoder_is_lag_letters_further() {
        let f = flags("AB CD");
        // 4 letters: the last 2 (C, D) are hidden, the prefix ends before C
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 2), false), 3);
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 1), false), 4);
        // the lag equal to or larger than the letters: nothing yet
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 4), false), 0);
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 9), false), 0);
        // 0 hides nothing, the open tail shows all, an empty text is empty
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 0), false), 5);
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Chars, 2), true), 5);
        assert_eq!(revealed_prefix(&[], cfg(RevealUnit::Chars, 2), false), 0);
    }

    #[test]
    fn a_word_is_hidden_while_it_is_sent_and_until_lag_words_followed() {
        let f = flags("CQ DE SP9");
        // one word of lag: the word being sent (SP9) is hidden, the finished ones are shown
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Words, 1), false), 6);
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Words, 2), false), 3);
        assert_eq!(revealed_prefix(&f, cfg(RevealUnit::Words, 3), false), 0);
        // a finished word with a space after it is still hidden until the next one begins
        assert_eq!(
            revealed_prefix(&flags("CQ "), cfg(RevealUnit::Words, 1), false),
            0
        );
        assert_eq!(
            revealed_prefix(&flags("CQ D"), cfg(RevealUnit::Words, 1), false),
            3
        );
        // the range of the unit
        assert_eq!(RevealConfig::new(RevealUnit::Words, 99).lag, MAX_LAG_WORDS);
        assert_eq!(RevealConfig::new(RevealUnit::Chars, 99).lag, MAX_LAG_CHARS);
        assert_eq!(RevealConfig::default(), cfg(RevealUnit::Words, 1));
    }

    fn feed(m: &mut LearnModel, ch: u32, text: &str, t0: f64) -> f64 {
        let mut t = t0;
        for c in text.chars() {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            m.on_char(ch, &DecodedChar::new(tok, t, 0.9));
            t += 0.2;
        }
        t
    }

    fn shown(items: &[LearnItem]) -> String {
        items
            .iter()
            .map(|i| if i.revealed { i.text.as_str() } else { "." })
            .collect()
    }

    #[test]
    fn a_slow_callsign_is_one_row_when_the_stamp_is_known() {
        // 8 WPM, a letter stamped at its end: in a hand's spacing of 4 dots: the digit comes 3.15 s after the `P`
        let send = |stamp: Option<Stamp>| {
            let mut m = LearnModel::new(cfg(RevealUnit::Words, 1));
            m.set_stamp(stamp);
            let mut t = 1.0;
            for token in encode("DE SP9ABC").unwrap() {
                let dots = if token == SPACE {
                    0.0
                } else {
                    crate::wf_letters::length_dots(token)
                };
                t += (dots + 4.0) * 0.15;
                m.on_char(0, &DecodedChar::new(token, t, 0.9));
            }
            m.snapshot(0).rows.len()
        };
        assert_eq!(send(Some(Stamp::AfterEnd)), 1);
        assert_eq!(send(None), 2, "RTTY keeps the fixed seconds");
    }

    #[test]
    fn the_tail_opens_after_silence_and_the_text_stays_revealed() {
        let mut m = LearnModel::new(cfg(RevealUnit::Words, 1));
        let t = feed(&mut m, 0, "CQ DE SP", 1.0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE ..");
        // a short silence changes nothing, 3 s of it reveals everything
        m.on_status(0, Some(2.9), t + 2.9);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE ..");
        m.on_status(0, Some(3.0), t + 3.0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE SP");
        // the same transmission goes on: the text revealed before stays so, the new letters follow the lag
        feed(&mut m, 0, "9 K", t);
        m.on_status(0, Some(0.2), t + 3.5);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE SP9 .");
    }

    #[test]
    fn show_all_stop_and_a_new_paragraph_reveal_the_older_text() {
        let mut m = LearnModel::new(cfg(RevealUnit::Chars, 3));
        feed(&mut m, 0, "ABCDEF", 1.0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "ABC...");
        m.show_all();
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "ABCDEF");
        // a new transmission after a pause: the old paragraph is whole, the new one counts from its own start
        feed(&mut m, 0, "GHIJ", 20.0);
        let s = m.snapshot(0);
        assert_eq!(s.rows.len(), 2);
        assert_eq!(shown(&s.rows[0].raw), "ABCDEF");
        assert_eq!(shown(&s.rows[1].raw), "G...");
        // stop = show all
        m.stop();
        assert_eq!(shown(&m.snapshot(0).rows[1].raw), "GHIJ");
    }

    #[test]
    fn the_counter_is_per_channel() {
        let mut m = LearnModel::new(cfg(RevealUnit::Chars, 2));
        feed(&mut m, 0, "ABCD", 1.0);
        feed(&mut m, 1, "XY", 1.0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "AB..");
        assert_eq!(shown(&m.snapshot(1).rows[0].raw), "..");
        assert!(m.snapshot(7).rows.is_empty());
        // the channel that spoke last is the one followed when none is chosen
        feed(&mut m, 1, "Z", 5.0);
        assert_eq!(m.latest_channel(), Some(1));
        assert_eq!(
            LearnModel::new(RevealConfig::default()).latest_channel(),
            None
        );
    }

    #[test]
    fn the_same_input_gives_the_same_snapshot() {
        let run = || {
            let mut m = LearnModel::new(cfg(RevealUnit::Words, 1));
            feed(&mut m, 2, "ONE TWO THREE", 0.0);
            m.on_status(2, Some(0.4), 3.0);
            format!("{:?}", m.snapshot(2))
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn a_replay_shows_the_text_at_the_pace_of_the_sound() {
        let mut m = LearnModel::new(cfg(RevealUnit::Words, 1));
        feed(&mut m, 0, "CQ DE SP9", 1.0);
        m.show_all();
        // live: everything revealed for good
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE SP9");
        // the sound is at 1.8 (C 1.0 Q 1.2 sp 1.4 D 1.6 E 1.8): the word being sent is hidden again
        assert_eq!(shown(&m.snapshot_at(0, Some(1.8)).rows[0].raw), "CQ ..");
        // before the first letter there is nothing
        assert!(m.snapshot_at(0, Some(0.5)).rows.is_empty());
        // the end of the text without silence behind it: the last word is still hidden
        assert_eq!(shown(&m.snapshot_at(0, Some(3.0)).rows[0].raw), "CQ DE ...");
        // 3 s of silence after the last letter opens the tail
        assert_eq!(shown(&m.snapshot_at(0, Some(6.0)).rows[0].raw), "CQ DE SP9");
        // None is the live view
        assert_eq!(m.snapshot_at(0, None), m.snapshot(0));
    }

    #[test]
    fn the_last_word_starts_at_its_first_letter() {
        let mut m = LearnModel::new(cfg(RevealUnit::Words, 1));
        assert_eq!(m.last_word_start(0, None), None);
        feed(&mut m, 0, "CQ DE SP9", 1.0);
        // C 1.0 Q 1.2 sp 1.4 D 1.6 E 1.8 sp 2.0 S 2.2 P 2.4 9 2.6
        let near = |a: Option<f64>, b: f64| a.is_some_and(|x| (x - b).abs() < 1e-9);
        assert!(near(m.last_word_start(0, None), 2.2));
        assert!(near(m.last_word_start(0, Some(1.9)), 1.6));
        assert_eq!(m.last_word_start(0, Some(0.5)), None);
    }

    #[test]
    fn blind_hides_everything_until_show_all_and_has_no_tail_reveal() {
        let f = flags("CQ DE SP9");
        let blind = cfg(RevealUnit::Blind, 3);
        assert_eq!(blind.lag, 0, "the blind mode has no lag");
        // nothing, however long the text; only an open tail (a replay) shows it
        assert_eq!(revealed_prefix(&f, blind, false), 0);
        assert_eq!(revealed_prefix(&[], blind, false), 0);
        assert_eq!(revealed_prefix(&f, blind, true), f.len());

        let mut m = LearnModel::new(blind);
        let t = feed(&mut m, 0, "CQ DE SP9", 1.0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), ".........");
        // silence of the key, a closed channel and a newer paragraph reveal nothing
        m.on_status(0, Some(30.0), t + 30.0);
        m.on_closed(0);
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), ".........");
        feed(&mut m, 0, "TU", 60.0);
        let s = m.snapshot(0);
        assert_eq!(s.rows.len(), 2);
        assert_eq!(shown(&s.rows[0].raw), ".........");
        assert_eq!(shown(&s.rows[1].raw), "..");
        // a replay shows what the sound has reached: the letters up to its time, none after
        assert_eq!(shown(&m.snapshot_at(0, Some(1.8)).rows[0].raw), "CQ DE");
        // "R" reveals what was decoded, the next text is hidden again
        m.show_all();
        assert_eq!(shown(&m.snapshot(0).rows[1].raw), "TU");
        feed(&mut m, 0, "K", 61.0);
        assert_eq!(shown(&m.snapshot(0).rows[1].raw), "TU.");
        // back to words or characters: the lag rules apply again (the released text stays revealed)
        m.set_config(cfg(RevealUnit::Words, 1));
        assert_eq!(m.config().lag, 1);
        assert_eq!(shown(&m.snapshot(0).rows[1].raw), "TU.");
        m.set_config(cfg(RevealUnit::Chars, 2));
        assert_eq!(shown(&m.snapshot(0).rows[0].raw), "CQ DE SP9");
        // and into the blind mode again: what was released before stays shown, the newest letter is hidden
        m.set_config(blind);
        assert_eq!(shown(&m.snapshot(0).rows[1].raw), "TU.");
    }

    #[test]
    fn unit_names_round_trip() {
        for u in [RevealUnit::Chars, RevealUnit::Words, RevealUnit::Blind] {
            assert_eq!(RevealUnit::parse(u.as_str()), u);
        }
        assert_eq!(RevealUnit::parse("??"), RevealUnit::Words);
    }
}
