//! How long the key was at rest between two words of a channel (T67.46d, SPEC §18 "Znak przeczytany dwa razy"): not the distance between the stamps of two
//! letters, which holds a whole letter too, but the silence itself. The cards ask whether it was clearly longer than the space between two words of one hand.

use crate::wf_letters::{late_s, length_dots, DotMeter, Stamp, STAMP_LAG_DOTS};
use cw_core::token::SPACE;

/// A silence of at least so many dots is no space between two words of one hand: twice the space of seven dots [P].
pub(crate) const TURN_DOTS: f64 = 14.0;

/// And it has at least so many seconds, for the fast stations [P].
pub(crate) const TURN_S: f64 = 0.6;

/// A word as it was keyed.
#[derive(Clone, Copy, Debug)]
struct Keyed {
    first: (u8, f64),
    last: (u8, f64),
    /// The length of a dot by the distances of its letters; `None`: it has one letter, or they say nothing.
    dot_s: Option<f64>,
    /// When the space after it was written.
    space_s: Option<f64>,
}

/// The last two words of one channel.
#[derive(Clone, Debug, Default)]
pub(crate) struct RestMeter {
    before: Option<Keyed>,
    word: Option<Keyed>,
    /// The word goes on with the next letter.
    open: bool,
    dots: DotMeter,
}

impl RestMeter {
    /// A character of the channel, whose decoder stamps its letters so.
    pub(crate) fn push(&mut self, token: u8, t: f64, stamp: Stamp) {
        if token == SPACE {
            if let Some(w) = self.word.as_mut().filter(|_| self.open) {
                w.space_s = Some(t);
            }
            self.open = false;
            return;
        }
        match self.word.as_mut().filter(|_| self.open) {
            Some(w) => {
                self.dots.measure(w.last, token, t, stamp);
                w.last = (token, t);
                w.dot_s = (!self.dots.is_empty()).then(|| self.dots.dot_s());
            }
            None => {
                self.before = self.word.take();
                self.dots = DotMeter::default();
                self.word = Some(Keyed {
                    first: (token, t),
                    last: (token, t),
                    dot_s: None,
                    space_s: None,
                });
                self.open = true;
            }
        }
    }

    /// Whether the next letter goes on with the word of the last one.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// The word ended without a space.
    pub(crate) fn end_word(&mut self) {
        self.open = false;
    }

    /// Whether the key was at rest before the word whose first letter was stamped at `t_start` for clearly longer than between two words of one hand. It is
    /// to be asked when the word is over: its letters say how long the first one was. Of two speeds the slower one counts.
    pub(crate) fn turn_before(&self, t_start: f64, stamp: Stamp) -> bool {
        let (Some(a), Some(b)) = (&self.before, &self.word) else {
            return false;
        };
        let (Some(dot_a), Some(dot_b)) = (a.dot_s.or(b.dot_s), b.dot_s.or(a.dot_s)) else {
            return false;
        };
        if (b.first.1 - t_start).abs() > 1e-6 {
            return false;
        }
        let (end, start) = match stamp {
            Stamp::AfterEnd => {
                let late = a.space_s.map_or(0.0, |s| late_s(a.last.1, s, dot_a));
                let lag = |dot_s: f64| STAMP_LAG_DOTS * dot_s;
                (
                    a.last.1 - late - lag(dot_a),
                    b.first.1 - lag(dot_b) - length_dots(b.first.0) * dot_b,
                )
            }
            Stamp::Start => (a.last.1 + length_dots(a.last.0) * dot_a, b.first.1),
        };
        start - end >= (TURN_DOTS * dot_a.max(dot_b)).max(TURN_S)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    /// Whether there is a turn before the second word, sent `rest_s` after the end of the first one; each word has its own dot.
    fn turn(words: [(&str, f64); 2], rest_s: f64, stamp: Stamp) -> bool {
        let mut m = RestMeter::default();
        let mut t = 1.0;
        let mut begins = 0.0;
        for (word, dot_s) in words {
            let mut end = t;
            for (i, token) in encode(word).unwrap().into_iter().enumerate() {
                end = t + length_dots(token) * dot_s;
                let at = match stamp {
                    Stamp::AfterEnd => end + STAMP_LAG_DOTS * dot_s,
                    Stamp::Start => t,
                };
                if i == 0 {
                    begins = at;
                }
                m.push(token, at, stamp);
                t = end + 3.0 * dot_s;
            }
            if word == words[0].0 && begins < 2.0 {
                m.push(SPACE, end + 8.0 * dot_s, stamp);
                t = end + rest_s;
            }
        }
        m.turn_before(begins, stamp)
    }

    #[test]
    fn a_rest_longer_than_two_word_spaces_and_six_tenths_is_a_turn() {
        for stamp in [Stamp::AfterEnd, Stamp::Start] {
            for wpm in [18.0_f64, 25.0, 30.0, 40.0] {
                let dot = 1.2 / wpm;
                // (letters of any length at both sides of the rest)
                for words in [["K1ABD", "K1ABD"], ["DL1ABE", "E1AA"], ["EA1T", "0J1E"]] {
                    let words = words.map(|w| (w, dot));
                    let least = (14.0 * dot).max(0.6);
                    assert!(turn(words, least + 0.02, stamp), "{wpm} {words:?}");
                    assert!(!turn(words, least - 0.02, stamp), "{wpm} {words:?}");
                    assert!(!turn(words, 7.0 * dot, stamp), "a space between words");
                }
            }
        }
    }

    #[test]
    fn of_two_speeds_the_slower_one_counts() {
        for words in [
            [("K1ABD", 0.04), ("K1ABD", 0.06)],
            [("K1ABD", 0.06), ("K1ABD", 0.04)],
        ] {
            assert!(!turn(words, 0.80, Stamp::AfterEnd));
            assert!(turn(words, 0.88, Stamp::AfterEnd));
        }
    }

    #[test]
    fn a_letter_that_was_stamped_late_does_not_shorten_the_rest() {
        let mut m = RestMeter::default();
        for (token, t) in encode("TT").unwrap().into_iter().zip([1.0, 1.24]) {
            m.push(token, t, Stamp::AfterEnd);
        }
        // the last letter is stamped 3 dots late, the space after it is not
        m.push(encode("T").unwrap()[0], 1.48 + 0.12, Stamp::AfterEnd);
        m.push(SPACE, 1.48 + 0.2, Stamp::AfterEnd);
        let start = 1.48 + 0.65 + 0.12;
        for (k, token) in encode("TTT").unwrap().into_iter().enumerate() {
            m.push(token, start + 0.24 * k as f64, Stamp::AfterEnd);
        }
        assert!(m.turn_before(start, Stamp::AfterEnd));
    }

    #[test]
    fn nothing_is_known_of_the_first_word_and_of_letters_without_a_speed() {
        let mut m = RestMeter::default();
        let k = encode("K").unwrap()[0];
        m.push(k, 1.0, Stamp::AfterEnd);
        assert!(!m.turn_before(1.0, Stamp::AfterEnd));
        m.end_word();
        m.push(k, 9.0, Stamp::AfterEnd);
        assert!(!m.turn_before(9.0, Stamp::AfterEnd));
        // another word than the one it asks for
        m.push(k, 9.4, Stamp::AfterEnd);
        assert!(m.turn_before(9.0, Stamp::AfterEnd));
        assert!(!m.turn_before(8.0, Stamp::AfterEnd));
    }
}
