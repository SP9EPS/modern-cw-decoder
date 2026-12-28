//! Where a transmission (an "over") and a paragraph of the text begin: the one place that owns the gap constants and the rule
//! that a pause or an RTTY line break starts a new one. The alarms, the DX watch, the notes and the exchange tracker all ask an
//! [`OverTracker`], the rows of the text in both editions (also those of Learn and of the letters on the waterfall) a [`RowTracker`],
//! which does not cut slow keying; none of them keeps a pause constant or a "last end" of its own.
//!
//! The tracker is fed the times of what arrives (a letter: `t_start == t_end`; a word: its first and last letter) and knows
//! nothing of channels: a user that wants one tracker per channel keeps a tracker per channel.

use crate::wf_letters::{length_dots, DotMeter, Stamp, DOT_LIMITS_S};
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;

/// A pause longer than this (stream seconds) between two letters or words starts a new paragraph of the text, a new transmission
/// of the card and of the alarms, and the same pause ends a line of the TNC output (`cw_engine::text_sink::LINE_BREAK_PAUSE_S`
/// is this value).
pub const PARAGRAPH_GAP_S: f64 = 3.0;

/// A pause longer than this (stream seconds) between two words begins another transmission for the sender rule: the length of
/// the decoder's transmissions that the engine's zone check runs on (94 blank frames at 62.5 frames per second, `cw-decode`
/// `context.rs`; a test there keeps them equal), so the card and the zone check end an over at the same pause (L8-a7). The
/// paragraph of the text still divides at [`PARAGRAPH_GAP_S`].
pub const OVER_GAP_S: f64 = 1.5;

/// Rows of slow keying ([`RowTracker`]): between two letters with no space between them the text goes on for so many dots of silence. The decoder
/// writes a space at the end of a transmission, so a long silence without one is the hand of the sender.
pub const ROW_INSIDE_DOTS: f64 = 18.0;

/// Rows of slow keying ([`RowTracker`]): the silence between the first two letters of a station, whose dot is not known yet. It is taken for the
/// longest one that is believed (5 WPM), and the pause for one that a hand has stretched to twice its length.
pub const ROW_FIRST_DOTS: f64 = 6.0;

/// What [`OverTracker::advance`] found at one letter or word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Boundary {
    /// The first letter or word of the tracker, a pause over [`PARAGRAPH_GAP_S`] or an RTTY line break came before it: it begins a
    /// paragraph.
    pub new_paragraph: bool,
    /// A pause over [`OVER_GAP_S`] or an RTTY line break came before it (never the first): it begins another transmission.
    pub new_over: bool,
    /// The transmission begins at an RTTY line break (not by a pause): the line of the words before it ended there (T38.6b).
    pub by_line_break: bool,
    /// The paragraph begins by the pause (or because it is the first): the stricter reading some users need, since a line break
    /// does not forget the words before it.
    pub by_pause: bool,
    /// The start of the paragraph this letter or word belongs to (its own time when it begins one).
    pub paragraph_start: f64,
}

/// The over and paragraph state of one stream of letters or words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverTracker {
    /// Start of the current paragraph and the end of the last letter or word.
    span: Option<(f64, f64)>,
    /// The time of an RTTY line break (carriage return or line feed after a letter) that nothing has followed yet.
    break_at: Option<f64>,
}

impl OverTracker {
    /// An empty tracker: its first letter or word begins a paragraph.
    pub fn new() -> Self {
        Self::default()
    }

    /// An RTTY line break at stream time `t`: the next letter or word (one that starts at or after `t`) begins a paragraph and a
    /// transmission. A break before anything came is ignored (there is nothing to end).
    pub fn line_break(&mut self, t: f64) {
        if self.span.is_some() {
            self.break_at = Some(t);
        }
    }

    /// A letter or word from `t_start` to `t_end`: the boundary found before it. Times of one tracker do not go back; a word that
    /// starts before the last end is simply inside the paragraph.
    pub fn advance(&mut self, t_start: f64, t_end: f64) -> Boundary {
        let broken = self.break_at.is_some_and(|tb| t_start >= tb);
        if broken {
            self.break_at = None;
        }
        let (first, pause, over) = match self.span {
            None => (true, true, false),
            Some((_, end)) => {
                let gap = t_start - end;
                (false, gap > PARAGRAPH_GAP_S, gap > OVER_GAP_S)
            }
        };
        let new_paragraph = first || pause || broken;
        let start = match self.span {
            Some((start, _)) if !new_paragraph => start,
            _ => t_start,
        };
        self.span = Some((start, t_end));
        Boundary {
            new_paragraph,
            new_over: !first && (over || broken),
            by_line_break: broken,
            by_pause: pause,
            paragraph_start: start,
        }
    }

    /// Whether a letter or word that starts at `t_start` would begin another transmission ([`Boundary::new_over`]). The tracker does not take it.
    pub fn begins_over(&self, t_start: f64) -> bool {
        self.clone().advance(t_start, t_start).new_over
    }

    /// The start of the current paragraph, if anything came.
    pub fn paragraph_start(&self) -> Option<f64> {
        self.span.map(|(start, _)| start)
    }

    /// The end of the last letter or word, if anything came.
    pub fn last_end(&self) -> Option<f64> {
        self.span.map(|(_, end)| end)
    }

    /// Forgets everything: the next letter or word begins a paragraph (a channel closed, the text was cleared).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Where the rows of the text begin, letter by letter, on one channel: the text of both editions, the Learn area and the words on the waterfall.
///
/// A pause over [`PARAGRAPH_GAP_S`] between the stamps of two letters begins a row, unless the keying is so slow that such a pause is an ordinary
/// one (T67.38r). Between two stamps there is a whole letter, at 8 WPM up to 2.9 s of it, so what counts is the silence without the letter, in dots
/// of the station: up to [`ROW_INSIDE_DOTS`]. This is asked only inside a word, where the decoder wrote no space. After a space the fixed pause
/// decides alone: a long first letter of a fast caller looks like a word gap of the slow station before it, so a longer limit there would put two
/// stations in one row. A row never begins where [`OverTracker`] has no paragraph. The overs of the cards, the alarms and the notes do not ask this
/// tracker: they keep their fixed seconds.
#[derive(Clone, Debug, Default)]
pub struct RowTracker {
    over: OverTracker,
    /// When the decoder stamps a letter; `None`: RTTY, whose rows know nothing of dots.
    stamp: Option<Stamp>,
    dots: DotMeter,
    /// The last letter and its stamp.
    last: Option<(u8, f64)>,
    /// A space came after it.
    spaced: bool,
    /// The dot by the last two letters of the word that is being sent.
    word_dot_s: Option<f64>,
}

impl RowTracker {
    /// A tracker of a decoder that stamps its letters so; `None` for RTTY.
    pub fn new(stamp: Option<Stamp>) -> Self {
        RowTracker {
            stamp,
            ..Self::default()
        }
    }

    /// The decoder stamps its letters so from now on (`None`: RTTY).
    pub fn set_stamp(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
    }

    /// Forgets everything: the next letter begins a row (a channel closed).
    pub fn reset(&mut self) {
        *self = Self::new(self.stamp);
    }

    /// Takes a decoded character and says whether it begins a row. A space never does; an RTTY line break makes the next letter begin one.
    pub fn on_char(&mut self, ch: &DecodedChar) -> bool {
        let t = ch.time_s;
        if ch.token == SPACE {
            if ch.line_break {
                self.over.line_break(t);
            }
            self.spaced = true;
            self.word_dot_s = None;
            return false;
        }
        let at = self.over.advance(t, t);
        let begins = at.new_paragraph && (at.by_line_break || !self.goes_on(ch.token, t));
        if begins {
            // the pause between two stations is no distance of two letters
            self.word_dot_s = None;
        } else if let (Some(stamp), Some(last), false) = (self.stamp, self.last, self.spaced) {
            let dot_s = self.dots.measure(last, ch.token, t, stamp);
            self.word_dot_s = dot_s.or(self.word_dot_s);
        }
        self.last = Some((ch.token, t));
        self.spaced = false;
        begins
    }

    /// Whether the letter `token` stamped at `t` still belongs to the row of the last one by the keying of the station.
    fn goes_on(&self, token: u8, t: f64) -> bool {
        let (Some(stamp), Some(last), false) = (self.stamp, self.last, self.spaced) else {
            return false;
        };
        let letter = length_dots(match stamp {
            Stamp::AfterEnd => token,
            Stamp::Start => last.0,
        });
        let dot_s = self.dots.dot_s();
        let most_s = if self.dots.is_empty() {
            // the first two letters: the slowest station that is believed
            (letter + ROW_FIRST_DOTS) * DOT_LIMITS_S.1
        } else {
            // a slow station after a fast one is known by the last two letters
            (letter + ROW_INSIDE_DOTS) * self.word_dot_s.map_or(dot_s, |w| w.max(dot_s))
        };
        t - last.1 <= most_s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_item_begins_a_paragraph_but_not_another_over() {
        let mut t = OverTracker::new();
        assert_eq!(t.paragraph_start(), None);
        assert_eq!(t.last_end(), None);
        let b = t.advance(5.0, 5.4);
        assert!(b.new_paragraph && b.by_pause && !b.new_over);
        assert_eq!(b.paragraph_start, 5.0);
        assert_eq!(t.last_end(), Some(5.4));
    }

    #[test]
    fn the_over_gap_is_1_5_seconds_and_the_paragraph_gap_3_seconds_both_strict() {
        let mut t = OverTracker::new();
        t.advance(0.0, 1.0);
        let b = t.advance(2.5, 3.0);
        assert!(
            !b.new_over && !b.new_paragraph,
            "exactly 1.5 s is the same over"
        );
        let b = t.advance(4.6, 5.0);
        assert!(
            b.new_over && !b.new_paragraph,
            "1.6 s: another over, the same paragraph"
        );
        assert_eq!(b.paragraph_start, 0.0);
        let b = t.advance(8.0, 8.5);
        assert!(!b.new_paragraph, "exactly 3 s is the same paragraph");
        let b = t.advance(11.6, 12.0);
        assert!(b.new_paragraph && b.new_over && b.by_pause);
        assert_eq!(b.paragraph_start, 11.6);
        assert_eq!(t.paragraph_start(), Some(11.6));
    }

    #[test]
    fn a_line_break_begins_a_paragraph_and_an_over_at_the_next_item() {
        let mut t = OverTracker::new();
        t.line_break(1.0);
        assert!(
            !t.advance(2.0, 2.5).new_over,
            "a break before anything is ignored"
        );
        t.advance(3.0, 3.5);
        t.line_break(3.6);
        let b = t.advance(3.9, 4.2);
        assert!(b.new_paragraph && b.new_over && !b.by_pause, "{b:?}");
        assert!(b.by_line_break, "{b:?}");
        assert_eq!(b.paragraph_start, 3.9);
        let c = t.advance(4.5, 4.8);
        assert!(!c.new_paragraph && !c.by_line_break, "the break is used up");
        assert!(
            !t.advance(8.0, 8.3).by_line_break,
            "a pause is not a line break"
        );
    }

    #[test]
    fn an_item_that_started_before_the_break_does_not_use_it() {
        let mut t = OverTracker::new();
        t.advance(1.0, 1.4);
        t.line_break(2.0);
        assert!(!t.advance(1.8, 2.2).new_paragraph);
        assert!(t.advance(2.1, 2.5).new_paragraph);
    }

    #[test]
    fn a_look_at_the_next_item_says_whether_it_begins_an_over_and_changes_nothing() {
        let mut t = OverTracker::new();
        assert!(!t.begins_over(1.0), "the first item begins no other over");
        t.advance(1.0, 2.0);
        let before = t.clone();
        assert!(!t.begins_over(3.5), "exactly 1.5 s is the same over");
        assert!(t.begins_over(3.6));
        t.line_break(2.1);
        assert!(t.begins_over(2.2), "a line break");
        assert!(!t.begins_over(2.0), "an item from before the break");
        assert!(t.advance(2.2, 2.4).new_over, "the break was not used up");
        assert_ne!(t, before);
    }

    #[test]
    fn reset_forgets_the_paragraph() {
        let mut t = OverTracker::new();
        t.advance(1.0, 2.0);
        t.line_break(2.1);
        t.reset();
        assert_eq!(t, OverTracker::new());
        assert!(t.advance(2.5, 3.0).new_paragraph);
    }

    /// The letters of `text` as a station sends them with dots of `dot_s` seconds after `t0`, with word gaps of `gap` dots: with the time of the
    /// decoder's stamp, and a space after each word.
    fn keyed(text: &str, t0: f64, dot_s: f64, gap: f64, stamp: Stamp) -> Vec<DecodedChar> {
        let mut out = Vec::new();
        let mut t = t0;
        for word in text.split(' ') {
            for token in cw_core::token::encode(word).unwrap() {
                let end = t + length_dots(token) * dot_s;
                let at = match stamp {
                    Stamp::AfterEnd => end + 3.0 * dot_s,
                    Stamp::Start => t,
                };
                out.push(DecodedChar::new(token, at, 1.0));
                t = end + 3.0 * dot_s;
            }
            let after = out.last().map_or(t, |c| c.time_s);
            out.push(DecodedChar::new(SPACE, after + 4.0 * dot_s, 1.0));
            t += (gap - 3.0) * dot_s;
        }
        out
    }

    /// The rows of the characters by `begins`.
    fn rows(chars: &[DecodedChar], mut begins: impl FnMut(&DecodedChar) -> bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in chars {
            if begins(c) {
                out.push(String::new());
            }
            if let Some(row) = out.last_mut() {
                row.push_str(cw_core::token::token_str(c.token).unwrap());
            }
        }
        out.iter().map(|r| r.trim().to_string()).collect()
    }

    fn new_rows(chars: &[DecodedChar], stamp: Option<Stamp>) -> Vec<String> {
        let mut t = RowTracker::new(stamp);
        rows(chars, |c| t.on_char(c))
    }

    /// The rows by the fixed seconds alone.
    fn old_rows(chars: &[DecodedChar]) -> Vec<String> {
        let mut t = OverTracker::new();
        rows(chars, |c| {
            if c.token == SPACE {
                if c.line_break {
                    t.line_break(c.time_s);
                }
                return false;
            }
            t.advance(c.time_s, c.time_s).new_paragraph
        })
    }

    const CALL: &str = "CQ CQ DE SP9ABC SP9ABC K";

    #[test]
    fn a_slow_callsign_stands_in_one_row() {
        // the example of the review: the fixed seconds alone cut the callsign before its digit
        let chars = keyed(CALL, 1.0, 1.2 / 8.0, 7.0, Stamp::AfterEnd);
        let old = old_rows(&chars);
        assert!(old.iter().any(|r| r.starts_with("9ABC")), "{old:?}");
        for stamp in [Stamp::AfterEnd, Stamp::Start] {
            for (wpm, gap) in [(6.0, 7.0), (8.0, 7.0), (8.0, 9.5), (12.0, 9.5)] {
                let chars = keyed(CALL, 1.0, 1.2 / wpm, gap, stamp);
                let new = new_rows(&chars, Some(stamp));
                // no word is cut (at 6 WPM and in a wide hand a row still begins between two words, as before)
                assert_eq!(new.join(" "), CALL, "{wpm} WPM, {stamp:?}");
                if wpm > 6.0 && gap < 8.0 {
                    assert_eq!(new, [CALL]);
                }
            }
        }
    }

    /// For every letter whether it begins a row: by the fixed seconds and by the rows, and whether a space stands before it.
    fn begins(chars: &[DecodedChar], stamp: Stamp) -> Vec<(bool, bool, bool)> {
        let (mut old, mut new) = (OverTracker::new(), RowTracker::new(Some(stamp)));
        let mut out = Vec::new();
        let mut spaced = false;
        for c in chars {
            let row = new.on_char(c);
            if c.token != SPACE {
                out.push((old.advance(c.time_s, c.time_s).new_paragraph, row, spaced));
            }
            spaced = c.token == SPACE;
        }
        out
    }

    #[test]
    fn between_two_words_the_rows_begin_where_the_fixed_seconds_say_whoever_sends() {
        // a caller of another speed after a slow station, with every first letter: the first one is a long one at 25 WPM, too, and looks like the
        // word gap of the slow station
        for stamp in [Stamp::AfterEnd, Stamp::Start] {
            for (slow, fast) in [
                (6.0, 25.0),
                (8.0, 25.0),
                (25.0, 6.0),
                (25.0, 8.0),
                (6.0, 6.0),
            ] {
                for first in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars() {
                    for pause in [2.0, 2.5, 3.0, 3.5, 4.0, 5.0] {
                        let mut chars = keyed(CALL, 1.0, 1.2 / slow, 7.0, stamp);
                        let end = chars[chars.len() - 1].time_s;
                        let answer = format!("{first}A1XYZ DE SP9ABC");
                        chars.extend(keyed(&answer, end + pause, 1.2 / fast, 7.0, stamp));
                        for (old, new, spaced) in begins(&chars, stamp) {
                            assert!(old || !new, "a row is never added");
                            assert!(!spaced || old == new, "{slow} -> {fast} {first} {pause}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn letters_of_noise_before_a_station_do_not_hold_its_row() {
        // two `E` of the noise 0.8 s apart would be a dot of 0.2 s
        let e = cw_core::token::encode("E").unwrap()[0];
        let mut chars = vec![
            DecodedChar::new(e, 10.0, 0.4),
            DecodedChar::new(e, 10.8, 0.4),
        ];
        chars.push(DecodedChar::new(SPACE, 11.5, 0.9));
        chars.extend(keyed(
            "CQ DE SP9ABC",
            14.2,
            1.2 / 25.0,
            7.0,
            Stamp::AfterEnd,
        ));
        assert_eq!(
            new_rows(&chars, Some(Stamp::AfterEnd)),
            ["EE", "CQ DE SP9ABC"]
        );
    }

    #[test]
    fn the_pause_before_a_row_does_not_become_a_dot() {
        // no space was written at the pause: `9` 4.3 s after the `K` would be a dot of 0.215 s
        let mut chars = keyed("CQ K", 1.0, 1.2 / 25.0, 7.0, Stamp::AfterEnd);
        chars.pop();
        let last = chars[chars.len() - 1].time_s;
        let of = |s: &str| cw_core::token::encode(s).unwrap()[0];
        chars.push(DecodedChar::new(of("9"), last + 4.3, 1.0));
        let mut t = RowTracker::new(Some(Stamp::AfterEnd));
        chars.iter().for_each(|c| {
            t.on_char(c);
        });
        assert!(t.word_dot_s.is_none() && t.dots.dot_s() < 0.06);
        assert!(
            t.on_char(&DecodedChar::new(of("A"), last + 7.5, 1.0)),
            "3.2 s at 25 WPM"
        );
    }

    #[test]
    fn a_pause_between_two_stations_still_begins_a_row_at_every_speed() {
        for stamp in [Stamp::AfterEnd, Stamp::Start] {
            for wpm in [6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0] {
                let dot_s = 1.2 / wpm;
                let mut chars = keyed(CALL, 1.0, dot_s, 7.0, stamp);
                // the end of the last letter: `K` is nine dots
                let last = chars[chars.len() - 2].time_s;
                let end = match stamp {
                    Stamp::AfterEnd => last - 3.0 * dot_s,
                    Stamp::Start => last + 9.0 * dot_s,
                };
                let answer = "SP9ABC DE DL1XYZ K";
                chars.extend(keyed(answer, end + 3.0, dot_s, 7.0, stamp));
                let new = new_rows(&chars, Some(stamp));
                assert_eq!(new.join(" "), format!("{CALL} {answer}"), "no word is cut");
                assert!(
                    new.contains(&answer.split(' ').next().unwrap().to_string())
                        || new.iter().any(|r| r.starts_with("SP9ABC DE")),
                    "{wpm} WPM, {stamp:?}: {new:?}"
                );
                if wpm > 6.0 {
                    assert_eq!(new, [CALL, answer], "{wpm} WPM, {stamp:?}");
                }
            }
        }
    }

    #[test]
    fn from_15_wpm_on_and_for_rtty_the_rows_begin_where_they_did() {
        // pauses of 0.5 to 7 s, also inside a word, where no space is written
        let mut rng = cw_core::rng::Rng::from_seed(6738);
        for k in 0..400 {
            let wpm = [15.0, 20.0, 30.0][k % 3];
            let mut chars = keyed(CALL, 1.0, 1.2 / wpm, 7.0, Stamp::AfterEnd);
            // one pause in each of the later words, before any of its letters: before the first word nothing is known of the speed
            for (first, letters) in [(3, 2), (6, 2), (9, 6), (16, 6), (23, 1)] {
                let at = first + (rng.f64() * letters as f64) as usize;
                let pause = 0.5 + 6.5 * rng.f64();
                chars[at..].iter_mut().for_each(|c| c.time_s += pause);
            }
            let old = old_rows(&chars);
            assert_eq!(new_rows(&chars, Some(Stamp::AfterEnd)), old, "{wpm} WPM");
            // RTTY: also slow, also with a line break
            chars.insert(9, DecodedChar::line_break(chars[8].time_s, 1.0));
            chars.iter_mut().for_each(|c| c.time_s *= 2.0);
            assert_eq!(new_rows(&chars, None), old_rows(&chars));
        }
    }

    #[test]
    fn a_slow_station_after_a_fast_one_is_known_from_its_second_letter() {
        let mut chars = keyed(
            "CQ CQ DE SP9ABC SP9ABC K",
            1.0,
            1.2 / 25.0,
            7.0,
            Stamp::AfterEnd,
        );
        let end = chars[chars.len() - 1].time_s;
        chars.extend(keyed(
            "SP9ABC DE VK1XYZ",
            end + 5.0,
            1.2 / 7.0,
            7.0,
            Stamp::AfterEnd,
        ));
        assert!(old_rows(&chars).len() > 2, "the fixed seconds cut `VK1XYZ`");
        let new = new_rows(&chars, Some(Stamp::AfterEnd));
        assert_eq!(new, ["CQ CQ DE SP9ABC SP9ABC K", "SP9ABC DE VK1XYZ"]);
    }

    #[test]
    fn a_line_break_and_a_reset_begin_a_row_at_slow_keying_too() {
        let chars = keyed("SP9ABC", 1.0, 1.2 / 8.0, 7.0, Stamp::AfterEnd);
        let mut t = RowTracker::new(None);
        t.set_stamp(Some(Stamp::AfterEnd));
        let begins: Vec<bool> = chars[..3].iter().map(|c| t.on_char(c)).collect();
        assert_eq!(begins, [true, false, false]);
        assert!(!t.on_char(&DecodedChar::line_break(chars[2].time_s, 1.0)));
        assert!(t.on_char(&chars[3]));
        assert!(!t.on_char(&chars[4]));
        t.reset();
        assert!(t.on_char(&chars[5]));
    }
}
