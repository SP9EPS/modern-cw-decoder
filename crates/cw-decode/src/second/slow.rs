//! A callsign that a slow hand cuts by long gaps (SPEC §35, "Znak rozcięty przez wolną stację"): `SP 9XYZ`, also over the border of two texts and over a silence that has
//! ended a transmission; and a callsign with a stroke that was written apart ("Znak z ukośnikiem"): `SP9XYZ /P`. Only spaces change, never a letter.

use super::calls::{CallTree, LEAST_CUT};
use super::words::WordTree;
use super::{glued, tidy};
use cw_core::token::{decode, SPACE};

/// The longest time between two letters of such a callsign, as the network writes them (s).
pub(super) const LONGEST_GAP_S: f64 = 2.0;
/// Words that end an over and are no piece of a callsign, beside those of [`glued::is_beside`].
const ENDINGS: [&str; 2] = ["KN", "BK"];
/// What may stand behind the stroke of a callsign (T67.81): portable, mobile, maritime and aeronautical mobile, low power, alternative place. Beside these one digit, the call area.
const STROKE_ENDINGS: [&str; 6] = ["P", "M", "MM", "AM", "QRP", "A"];
/// The most signs of a prefix before the stroke (`DL/`, `4X4/`).
const LONGEST_PREFIX: usize = 4;

/// What tells a piece of a callsign from another word: the callsigns and the ordinary words.
#[derive(Clone, Copy)]
pub(super) struct Slow<'a> {
    pub calls: &'a CallTree,
    pub words: &'a WordTree,
}

/// The last word of a text, whose space the text has left out: the next text writes it, or joins its first word to this one.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Open {
    /// The word from its start on, and when its tokens were written (s).
    pub word: Vec<u8>,
    pub times: Vec<f64>,
}

/// What a text tells about the word at its borders, for those that hear of the end of every transmission.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Border {
    /// A silence has ended the text, but its last word may go on until this time (s, the time of the channel).
    pub open_s: Option<f64>,
    /// Its first word belongs to the last one of the text before, over the silence between them.
    pub joined: bool,
    /// The text ends here and not with the stretch (s): its last word waits for the next one (T67.79).
    pub left_s: Option<f64>,
}

/// A line of text around the start of a stretch.
pub(super) struct Line<'a> {
    /// The tokens, with a space where the line may be cut, and when each was written (s).
    pub tokens: &'a [u8],
    pub times: &'a [f64],
    /// Whether the first word begins in it, and whether the last one ends in it.
    pub whole: [bool; 2],
}

impl Slow<'_> {
    /// Whether a word may be a piece of a callsign.
    fn is_piece(word: &[u8]) -> bool {
        !glued::is_beside(word) && !ENDINGS.contains(&decode(word).as_str())
    }

    /// Whether it is an ordinary word or a number, here also a digit alone.
    fn is_known(&self, word: &[u8]) -> bool {
        let is_digit = decode(word).bytes().all(|b| b.is_ascii_digit());
        is_digit || self.words.contains(word) || tidy::is_number(word)
    }

    /// Whether a callsign often comes after this word: `DE`, or another callsign.
    pub fn calls_follow(&self, word: &[u8]) -> bool {
        decode(word) == "DE" || self.calls.is_call(word)
    }

    /// The spaces of a line that cut a callsign, as places in it. The callsign is heard in the year of the list, or `is_given` before the word that begins at a place.
    pub fn cuts(&self, line: &Line, is_given: impl Fn(usize, u32) -> bool) -> Vec<usize> {
        if line.times.len() != line.tokens.len() {
            return Vec::new();
        }
        let is_gap = |at: usize| {
            let before = at.checked_sub(1).and_then(|k| line.times.get(k));
            let after = line.times.get(at + 1);
            (before.zip(after)).is_some_and(|(a, b)| b - a <= LONGEST_GAP_S)
        };
        let is_meant = |at: usize, call: &[u8]| {
            self.calls.is_active(call)
                || (self.calls.node_of(call)).is_some_and(|k| is_given(at, k))
        };
        let (calls, text) = (self.calls, line.tokens);
        glued::cuts(
            calls,
            |word| self.is_known(word),
            text,
            line.whole,
            Self::is_piece,
            is_gap,
            is_meant,
        )
    }

    /// Whether `before` and `after` together are a callsign with a stroke: one of the list with an ending, or a prefix with a callsign of the list.
    fn is_stroked(&self, before: &[u8], after: &[u8]) -> bool {
        let text = decode(after);
        let is_ending = STROKE_ENDINGS.contains(&text.as_str())
            || text.len() == 1 && text.bytes().all(|b| b.is_ascii_digit());
        if self.calls.is_call(before) && is_ending {
            return true;
        }
        let prefix = decode(before);
        prefix.len() == before.len()
            && (1..=LONGEST_PREFIX).contains(&before.len())
            && prefix.bytes().all(|b| b.is_ascii_alphanumeric())
            && prefix.bytes().any(|b| b.is_ascii_alphabetic())
            && !self.calls.is_call(before)
            && !self.is_known(before)
            && Self::is_piece(before)
            && self.calls.is_call(after)
    }

    /// The spaces of a line beside a stroke that cut a callsign (`SP9XYZ /P`, `DL/ SP9XYZ`, `SP9XYZ / P`), as places in it, in their order. The words on both sides are
    /// whole and at most [`LONGEST_GAP_S`] lie between their letters. Without the times nothing is joined.
    pub fn strokes(&self, line: &Line) -> Vec<usize> {
        if line.times.len() != line.tokens.len() {
            return Vec::new();
        }
        let [begins, ends] = line.whole;
        let is_stroke = |t: &u8| decode(&[*t]) == "/";
        let words: Vec<&[u8]> = line.tokens.split(|t| *t == SPACE).collect();
        // where the space behind each word stands
        let spaces: Vec<usize> = words
            .iter()
            .scan(0, |from, w| {
                *from += w.len() + 1;
                Some(*from - 1)
            })
            .collect();
        let count = words.len();
        let is_gap = |at: usize| line.times[at + 1] - line.times[at - 1] <= LONGEST_GAP_S;
        let is_joined = |words: &[&[u8]], k: usize, n: usize| {
            if k + n > count || (k == 0 && !begins) || (k + n == count && !ends) {
                return false;
            }
            let own = &words[k..k + n];
            let is_beside = match own {
                [a, b] => a.last().is_some_and(is_stroke) || b.first().is_some_and(is_stroke),
                [_, middle, _] => middle.len() == 1 && is_stroke(&middle[0]),
                _ => false,
            };
            if !is_beside || own.iter().any(|w| w.is_empty()) {
                return false;
            }
            let joined = own.concat();
            let mut parts = joined.split(is_stroke);
            let (Some(before), Some(after), None) = (parts.next(), parts.next(), parts.next())
            else {
                return false;
            };
            spaces[k..k + n - 1].iter().all(|at| is_gap(*at)) && self.is_stroked(before, after)
        };
        let (mut out, mut k) = (Vec::new(), 0);
        while k < count {
            // the longer way first
            let n = [3, 2].into_iter().find(|n| is_joined(&words, k, *n));
            let n = n.unwrap_or(1);
            out.extend_from_slice(&spaces[k..k + n - 1]);
            k += n;
        }
        out
    }

    /// Whether `word`, whole so far, may be the first piece of a callsign that goes on, with the letter `next` where it is known. `given` = the callsigns that the
    /// conversation has given. An ordinary word, a number and letters without a digit (`I`, `5`, the `T` of `T O`) go on only to one of these, or where a callsign is likely
    /// (`is_likely`, as after [`Slow::calls_follow`]): their space would come and go on the screen in every other sentence.
    pub fn may_go_on(&self, word: &[u8], next: Option<u8>, given: &[u32], is_likely: bool) -> bool {
        let is_plain = decode(word).bytes().all(|b| b.is_ascii_alphanumeric());
        if word.is_empty() || !is_plain || !Self::is_piece(word) || self.calls.is_call(word) {
            return false;
        }
        let start: Vec<u8> = word.iter().copied().chain(next).collect();
        let is_start = |call: &[u8]| {
            call.len() >= LEAST_CUT && call.len() > word.len() && call.starts_with(&start)
        };
        let is_active = self.calls.leads_to_active(&start)
            || start.len() >= LEAST_CUT && next.is_some() && self.calls.is_active(&start);
        let has_digit = decode(word).bytes().any(|b| b.is_ascii_digit());
        is_active && (is_likely || has_digit && !self.is_known(word))
            || given.iter().any(|k| is_start(&self.calls.word_of(*k)))
    }
}

/// Whether a text has a letter.
pub(super) fn has_letter(text: &[u8]) -> bool {
    text.iter().any(|t| *t != SPACE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    const CALLS: [&str; 6] = ["SP9XYZ", "SP9X", "K1ABC", "TU5QRS", "DE4ON", "HA5LA"];

    fn trees(active: &[&str]) -> (CallTree, WordTree) {
        let table = cw_lang::CharTable::every_letter();
        let calls =
            CallTree::new(CALLS.into_iter().chain(["5B4XY"])).with_active(active.iter().copied());
        (calls, WordTree::new(["ON", "HA", "LA", "THE"], &table, 0.5))
    }

    /// `text` with its cuts taken away; each token comes `step_s` after the one before.
    fn joined(active: &[&str], text: &str, step_s: f64, whole: [bool; 2]) -> String {
        let (calls, words) = trees(active);
        let mut tokens = encode(text).unwrap();
        let times: Vec<f64> = (0..tokens.len()).map(|k| k as f64 * step_s).collect();
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        let line = Line {
            tokens: &tokens,
            times: &times,
            whole,
        };
        for at in slow.cuts(&line, |_, _| false).into_iter().rev() {
            tokens.remove(at);
        }
        decode(&tokens)
    }

    #[test]
    fn only_pieces_of_a_callsign_on_the_air_become_one() {
        let on = |text| joined(&CALLS, text, 0.9, [true, true]);
        assert_eq!(on("DE SP 9XYZ K"), "DE SP9XYZ K");
        assert_eq!(on("S P 9X YZ"), "SP9XYZ");
        assert_eq!(on("K1 ABC SP9 XYZ"), "K1ABC SP9XYZ");
        // four signs, five pieces, a word beside a callsign, a callsign as a piece, ordinary words and numbers alone, a stroke
        for text in [
            "SP 9X",
            "S P 9 X YZ",
            "TU 5QRS",
            "DE 4ON",
            "SP9X YZ",
            "HA 5 LA",
            "K1 ABC/P",
        ] {
            assert_eq!(on(text), text);
        }
        assert_eq!(joined(&["K1ABC"], "SP9 XYZ", 0.9, [true; 2]), "SP9 XYZ");
        // two seconds at most, over a space
        assert_eq!(joined(&CALLS, "SP9 XYZ", 1.0, [true; 2]), "SP9XYZ");
        assert_eq!(joined(&CALLS, "SP9 XYZ", 1.01, [true; 2]), "SP9 XYZ");
        // the first word began before the line, or the last one goes on
        for whole in [[false, true], [true, false]] {
            assert_eq!(joined(&CALLS, "SP9 XYZ", 0.9, whole), "SP9 XYZ");
        }
        // without the times nobody knows how long the gaps are
        let (calls, words) = trees(&CALLS);
        let tokens = encode("SP9 XYZ").unwrap();
        let line = Line {
            tokens: &tokens,
            times: &[],
            whole: [true; 2],
        };
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        assert!(slow.cuts(&line, |_, _| true).is_empty());
    }

    #[test]
    fn a_word_may_go_on_when_a_callsign_begins_with_it() {
        let (calls, words) = trees(&["K1ABC", "DE4ON"]);
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        let given = [calls.node_of(&encode("SP9XYZ").unwrap()).unwrap()];
        let goes_on = |word: &str, next: Option<char>, given: &[u32]| {
            let next = next.map(|c| encode(&c.to_string()).unwrap()[0]);
            slow.may_go_on(&encode(word).unwrap(), next, given, false)
        };
        assert!(goes_on("K1", None, &[]) && goes_on("K1", Some('A'), &[]));
        assert!(!goes_on("K1", Some('X'), &[]));
        assert!(goes_on("K1AB", Some('C'), &[]) && !goes_on("K1ABC", None, &[]));
        // one that the conversation has given
        assert!(!goes_on("SP9", None, &[]) && goes_on("SP9", None, &given));
        assert!(goes_on("SP9XY", Some('Z'), &given) && !goes_on("SP9XY", Some('S'), &given));
        // an ordinary word and a number only where a callsign is likely, or to one that was given
        let (calls, words) = trees(&["HA5LA", "5B4XY"]);
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        let given_ha = [calls.node_of(&encode("HA5LA").unwrap()).unwrap()];
        for (word, next) in [("HA", "5"), ("5", "B"), ("H", "A")] {
            let (word, next) = (encode(word).unwrap(), encode(next).unwrap()[0]);
            assert!(!slow.may_go_on(&word, Some(next), &[], false));
            assert!(slow.may_go_on(&word, Some(next), &[], true));
        }
        assert!(slow.may_go_on(&encode("HA").unwrap(), None, &given_ha, false));
        let follow = |word: &str| slow.calls_follow(&encode(word).unwrap());
        assert!(follow("DE") && follow("K1ABC") && !follow("THE") && !follow(""));
        // a callsign itself, and words that are no piece
        assert!(!goes_on("SP9X", None, &given));
        assert!(!goes_on("DE", None, &[]) && !goes_on("", None, &given));
    }

    /// `text` with the spaces that [`Slow::strokes`] takes away; each token comes `step_s` after the one before.
    fn stroked(text: &str, step_s: f64, whole: [bool; 2]) -> String {
        let (calls, words) = trees(&CALLS);
        let mut tokens = encode(text).unwrap();
        let times: Vec<f64> = (0..tokens.len()).map(|k| k as f64 * step_s).collect();
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        let line = Line {
            tokens: &tokens,
            times: &times,
            whole,
        };
        for at in slow.strokes(&line).into_iter().rev() {
            tokens.remove(at);
        }
        decode(&tokens)
    }

    #[test]
    fn a_callsign_with_a_stroke_that_was_written_apart_becomes_one() {
        let on = |text| stroked(text, 0.9, [true; 2]);
        for (apart, whole) in [
            ("SP9XYZ /P", "SP9XYZ/P"),
            ("SP9XYZ/ P", "SP9XYZ/P"),
            ("SP9XYZ / P", "SP9XYZ/P"),
            ("SP9XYZ /3", "SP9XYZ/3"),
            ("SP9XYZ /MM", "SP9XYZ/MM"),
            ("SP9XYZ /QRP", "SP9XYZ/QRP"),
            ("SP9XYZ /AM", "SP9XYZ/AM"),
            ("SP9XYZ /A", "SP9XYZ/A"),
            ("SP9XYZ /M", "SP9XYZ/M"),
            ("DL /SP9XYZ", "DL/SP9XYZ"),
            ("F/ SP9XYZ", "F/SP9XYZ"),
            ("DL / SP9XYZ", "DL/SP9XYZ"),
            ("A5B4 /K1ABC", "A5B4/K1ABC"),
            // beside other words, and twice
            ("DE SP9XYZ /P K", "DE SP9XYZ/P K"),
            ("DL /SP9XYZ /P", "DL/SP9XYZ /P"),
            ("K1ABC /P SP9XYZ / M", "K1ABC/P SP9XYZ/M"),
        ] {
            assert_eq!(on(apart), whole, "{apart}");
        }
    }

    #[test]
    fn other_words_beside_a_stroke_stay_apart() {
        for text in [
            // an ordinary word, a word beside a callsign, a number, a callsign, too long, no letter
            "THE /SP9XYZ",
            "DE /SP9XYZ",
            "KN /SP9XYZ",
            "73 /SP9XYZ",
            "5 /SP9XYZ",
            "K1ABC /SP9XYZ",
            // a callsign short enough to be a prefix
            "SP9X /SP9XYZ",
            "ABCDE /SP9XYZ",
            "599 /SP9XYZ",
            // no ending
            "SP9XYZ /X",
            "SP9XYZ /12",
            "SP9XYZ /PP",
            // not on the list
            "SP9XYQ /P",
            "DL /SP9XYQ",
            // a second stroke, and no stroke at all
            "SP9XYZ/P /P",
            "SP9XYZ/ /P",
            "DL/ SP9XYZ/P",
            "SP9XYZ P",
            "SP9XYZ /",
            "/ SP9XYZ",
        ] {
            assert_eq!(stroked(text, 0.9, [true; 2]), text);
        }
    }

    #[test]
    fn a_stroke_joins_only_words_that_are_whole_and_near() {
        // two seconds at most from letter to letter, over each space
        for text in ["SP9XYZ /P", "SP9XYZ / P"] {
            assert_eq!(stroked(text, 1.0, [true; 2]), "SP9XYZ/P");
            assert_eq!(stroked(text, 1.01, [true; 2]), text);
        }
        // the first word began before the line, or the last one goes on
        for (text, whole) in [
            ("SP9XYZ /P", [false, true]),
            ("SP9XYZ /P", [true, false]),
            ("SP9XYZ / P", [true, false]),
            ("DL /SP9XYZ", [false, true]),
        ] {
            assert_eq!(stroked(text, 0.9, whole), text);
        }
        // a word at an end of the line that is not the word at it
        assert_eq!(stroked("K SP9XYZ /P K", 0.9, [false; 2]), "K SP9XYZ/P K");
        // without the times nobody knows how long the gaps are
        let (calls, words) = trees(&CALLS);
        let tokens = encode("SP9XYZ /P").unwrap();
        let line = Line {
            tokens: &tokens,
            times: &[],
            whole: [true; 2],
        };
        let slow = Slow {
            calls: &calls,
            words: &words,
        };
        assert!(slow.strokes(&line).is_empty());
    }

    #[test]
    fn a_text_of_spaces_has_no_letter() {
        assert!(!has_letter(&[]) && !has_letter(&[SPACE, SPACE]));
        assert!(has_letter(&encode("E E").unwrap()));
    }
}
