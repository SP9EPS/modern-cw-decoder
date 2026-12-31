//! A wrong copy of a callsign that the station has given before (SPEC §35, "Zła kopia znaku w rozmowie"): the second one of `DE SP9XYZ SP9XYS`. A dot of a disturbance or a dash
//! that fades makes another letter, and the sound speaks clearly for that one; but who hears the callsign twice knows what was sent. A dash that runs into the next letter, or
//! a letter that falls into two, changes two or three letters at once although at most one dot or dash is wrong.

use super::breaks::BREAK;
use super::calls::{CallTree, DIGITS};
use super::glued::{is_near, is_number, is_report, QUESTION};
use super::tidy;
use super::words::WordTree;
use cw_core::morse::pattern;
use cw_core::token::{decode, SPACE};
use std::ops::Range;

/// A callsign with fewer signs is not looked for: chance makes such ones.
const LEAST_CALL: usize = 4;
/// So many of the last words that may be callsigns of other stations are remembered.
const SEEN_WORDS: usize = 32;

/// What tells a wrong copy from another word: the callsigns and the ordinary words.
#[derive(Clone, Copy)]
pub(super) struct Copies<'a> {
    pub calls: &'a CallTree,
    pub words: &'a WordTree,
}

/// Whether `word` is near the callsign `call`: one sign off ([`is_near`]), or near in its elements.
pub(super) fn is_a_copy(word: &[u8], call: &[u8]) -> bool {
    is_near(word, call) || is_near_in_elements(word, call)
}

/// The words of a conversation that have the form of a callsign and are none of the list, as they were read. One that comes twice is the callsign of another station.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Seen {
    /// The newest one at the end.
    words: Vec<Vec<u8>>,
    /// The last word of the text before may go on, and is not among them yet.
    pub is_open: bool,
    /// The last sign of the text before that is no space.
    last: Option<u8>,
    /// The last word of the text before as it was read, when it was put right; empty otherwise.
    pub as_read: Vec<u8>,
}

/// A text and what is known of its ends.
#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    /// The start of the first word, which stands in the text before; it cannot change any more.
    pub known: &'a [u8],
    /// The text (tokens).
    pub now: &'a [u8],
    /// Whether the first word begins in one of the two, and whether the last one is over.
    pub begins: bool,
    pub ends: bool,
    /// Another text follows: a silence, the network or the reading may have ended the last word too early, and its last letters come with that one.
    pub goes_on: bool,
}

/// A change of one token of a text, or of the rest of a word, with its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    /// It becomes another one.
    Other(usize, u8),
    /// A new one comes before it.
    More(usize, u8),
    /// It goes.
    Less(usize),
    /// The tokens `at` become `new`, each with the time of the token `from[i]` of the old text.
    Word {
        at: Range<usize>,
        new: Vec<u8>,
        from: Vec<usize>,
    },
}

/// A word that may be a callsign of no list.
struct Word {
    /// Its place in the line, without what follows a stroke.
    at: Range<usize>,
    /// A stroke follows it: `/P`.
    has_ending: bool,
}

impl Edit {
    /// Its place.
    pub fn at(&self) -> usize {
        match self {
            Edit::Other(at, _) | Edit::More(at, _) | Edit::Less(at) => *at,
            Edit::Word { at, .. } => at.start,
        }
    }

    /// Makes the change. Another token has the time of the one before the change, a new one that of the token before it; those of a word say whose time they have.
    /// `times` = those of `tokens`, or none.
    pub fn make(&self, tokens: &mut Vec<u8>, times: &mut Vec<f64>) {
        let has_times = times.len() == tokens.len();
        match *self {
            Edit::Other(at, token) => tokens[at] = token,
            Edit::More(at, token) => {
                if let Some(s) = times.get(at.saturating_sub(1)).copied() {
                    times.insert(at, s);
                }
                tokens.insert(at, token);
            }
            Edit::Less(at) => {
                tokens.remove(at);
                if has_times {
                    times.remove(at);
                }
            }
            Edit::Word {
                ref at,
                ref new,
                ref from,
            } => {
                if has_times {
                    let new: Vec<f64> = from.iter().map(|&i| times[i]).collect();
                    times.splice(at.clone(), new);
                }
                tokens.splice(at.clone(), new.iter().copied());
            }
        }
    }

    /// The change of a word that begins at `from` in a line, as one of the text that begins at `known` in it.
    fn moved(self, from: usize, known: usize) -> Edit {
        let to = |at: usize| from + at - known;
        match self {
            Edit::Other(at, token) => Edit::Other(to(at), token),
            Edit::More(at, token) => Edit::More(to(at), token),
            Edit::Less(at) => Edit::Less(to(at)),
            Edit::Word { at, new, from: of } => Edit::Word {
                at: to(at.start)..to(at.end),
                new,
                from: of.into_iter().map(to).collect(),
            },
        }
    }
}

impl Seen {
    fn has(&self, word: &[u8]) -> bool {
        self.words.iter().any(|w| w == word)
    }

    fn add(&mut self, word: &[u8]) {
        self.words.retain(|w| w != word);
        self.words.push(word.to_vec());
        self.words
            .drain(..self.words.len().saturating_sub(SEEN_WORDS));
    }
}

/// Whether a token ends a word.
fn is_end(t: &u8) -> bool {
    [SPACE, BREAK, QUESTION].contains(t)
}

/// The change that makes `word` the callsign `call`, one sign off it; `None` when it would touch the first `known` tokens of the word. A sign too many at one end gets a
/// space, unless a stroke follows it.
fn edit(word: &[u8], call: &[u8], known: usize, has_ending: bool) -> Option<Edit> {
    let n = call.len();
    if word.len() == n + 1 {
        if !has_ending && word[..n] == *call && n >= known {
            return Some(Edit::More(n, SPACE));
        }
        if word[1..] == *call && known <= 1 {
            return Some(Edit::More(1, SPACE));
        }
    }
    if !call.starts_with(&word[..known]) {
        return None;
    }
    let same = word.iter().zip(call).take_while(|(a, b)| a == b).count();
    match (word.len(), call.get(same)) {
        (len, Some(t)) if len == n => Some(Edit::Other(same, *t)),
        (len, Some(t)) if len < n => Some(Edit::More(same, *t)),
        _ => Some(Edit::Less(same)),
    }
}

/// The dots and dashes of tokens in one row, without the gaps between the letters; `None` when a token has none.
fn elements(tokens: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for t in tokens {
        out.extend_from_slice(pattern(*t)?.as_bytes());
    }
    Some(out)
}

/// Whether `word` is near the callsign `call` in its elements: their dots and dashes, the gaps between the letters left out, differ by at most one element (another one,
/// one lost, one more), and their numbers of letters by at most two.
fn is_near_in_elements(word: &[u8], call: &[u8]) -> bool {
    word.len().abs_diff(call.len()) <= 2
        && matches!((elements(word), elements(call)), (Some(a), Some(b)) if a == b || is_near(&a, &b))
}

/// The change that makes `word` the callsign `call`, near it in its elements; `None` when the first `known` tokens of the word are not those of the callsign, or nothing
/// would follow them in one of the two. A new letter has the time of the old one in which its last dot or dash lies.
fn whole(word: &[u8], call: &[u8], known: usize) -> Option<Edit> {
    if !call.starts_with(&word[..known]) {
        return None;
    }
    let (rest, new) = (&word[known..], &call[known..]);
    if rest.is_empty() || new.is_empty() || rest == new {
        return None;
    }
    let (old, meant) = (elements(rest)?, elements(new)?);
    // from the first element that differs on, a lost or added one moves the places
    let same = old.iter().zip(&meant).take_while(|(a, b)| a == b).count();
    // the token of `rest` in which each of its elements lies
    let lies: Vec<usize> = (rest.iter().enumerate())
        .flat_map(|(i, t)| std::iter::repeat_n(i, pattern(*t).map_or(0, str::len)))
        .collect();
    let mut end = 0;
    let from = new
        .iter()
        .map(|t| {
            end += pattern(*t).map_or(0, str::len);
            let last = end - 1;
            let moved = if last < same {
                last
            } else {
                (last + old.len()).saturating_sub(meant.len())
            };
            known + lies[moved.min(lies.len() - 1)]
        })
        .collect();
    Some(Edit::Word {
        at: known..word.len(),
        new: new.to_vec(),
        from,
    })
}

impl Copies<'_> {
    /// Whether a word has the form of a callsign and is none of the list: letters and digits, no ordinary word, no number and no report.
    fn is_stranger(&self, word: &[u8]) -> bool {
        let text = decode(word);
        let digits = word.iter().filter(|t| DIGITS.contains(t)).count();
        text.len() == word.len()
            && text.bytes().all(|b| b.is_ascii_alphanumeric())
            && word.len() + 1 >= LEAST_CALL
            && (1..word.len()).contains(&digits)
            && !self.calls.is_call(word)
            && !self.words.contains(word)
            && !tidy::is_number(word)
            && !is_number(&text)
            && !is_report(&text)
    }

    /// The words of a line that are whole and may be callsigns of no list. A `=`, a `?` and a space end a word.
    fn strangers(&self, text: &[u8], line: &Line) -> Vec<Word> {
        let (mut out, mut from) = (Vec::new(), 0);
        for word in text.split(is_end) {
            let to = from + word.len();
            let is_stroke = |t: &u8| decode(&[*t]) == "/";
            let stroke = word.iter().position(is_stroke);
            let n = stroke.unwrap_or(word.len());
            let ending = decode(&word[n..]);
            let is_whole = (from > 0 || line.begins)
                && (to < text.len() || line.ends || stroke.is_some())
                // it was seen with the text before
                && from + n >= line.known.len();
            if is_whole
                && ending
                    .bytes()
                    .all(|b| b == b'/' || b.is_ascii_alphanumeric())
                && !self.calls.is_call(word)
                && self.is_stranger(&word[..n])
            {
                out.push(Word {
                    at: from..from + n,
                    has_ending: stroke.is_some(),
                });
            }
            from = to + 1;
        }
        out
    }

    /// The last word of the text before, `word`, does not go on: it counts when it has not yet.
    pub fn close(&self, seen: &mut Seen, word: Option<&[u8]>) {
        let line = Line {
            known: &[],
            now: word.unwrap_or_default(),
            begins: true,
            ends: true,
            goes_on: false,
        };
        if std::mem::take(&mut seen.is_open) {
            if let Some(w) = self.strangers(line.now, &line).last() {
                seen.add(&line.now[w.at.clone()]);
            }
        }
    }

    /// The changes of the text of a line, in its order, that put right the wrong copies of callsigns; at most one for each word: of one sign, or of the rest of a word that is
    /// only near a callsign in its elements. `given(n)` = the callsigns (their nodes) that
    /// were given before the token `n` of the text, the newest one at the end. A word that came before in the same form stays. `seen` gets the words of the line.
    pub fn edits(
        &self,
        line: &Line,
        seen: &mut Seen,
        given: impl Fn(usize) -> Vec<u32>,
    ) -> Vec<Edit> {
        let known = line.known.len();
        let text = [line.known, line.now].concat();
        let last = text.rsplit(is_end).next().unwrap_or_default();
        // when it is the start of a given callsign, the next text tells
        let is_start = |k: u32| {
            let call = self.calls.word_of(k);
            call.len() > last.len() && call.starts_with(last)
        };
        let may_go_on = line.ends && line.goes_on && !last.is_empty();
        let line = &Line {
            ends: line.ends && !(may_go_on && given(line.now.len()).into_iter().any(is_start)),
            ..*line
        };
        let words = self.strangers(&text, line);
        let is_once = |w: &Word| {
            let word = &text[w.at.clone()];
            let same = words.iter().filter(|w| text[w.at.clone()] == *word);
            same.count() == 1 && !seen.has(word)
        };
        let last = |text: &[u8]| text.iter().rfind(|t| **t != SPACE).copied();
        let before = |at: usize| last(&text[..at]).or(seen.last);
        let right = |w: &Word| {
            let word = &text[w.at.clone()];
            // the newest one first
            let calls: Vec<Vec<u8>> = given(w.at.start.saturating_sub(known))
                .into_iter()
                .rev()
                .map(|k| self.calls.word_of(k))
                .filter(|c| c.len() >= LEAST_CALL)
                .collect();
            let fixed = known.saturating_sub(w.at.start);
            let Some(call) = calls.iter().find(|c| is_near(word, c)) else {
                let call = calls.iter().find(|c| is_near_in_elements(word, c))?;
                return whole(word, call, fixed).map(|e| e.moved(w.at.start, known));
            };
            let edit = edit(word, call, fixed, w.has_ending)?;
            // a letter that a space has cut off is not lost
            let beside = match edit {
                Edit::More(0, _) => before(w.at.start),
                Edit::More(at, _) if at == word.len() => {
                    text[w.at.end..].iter().find(|t| **t != SPACE).copied()
                }
                _ => None,
            };
            let is_there = matches!(edit, Edit::More(_, t) if beside == Some(t));
            (!is_there).then(|| edit.moved(w.at.start, known))
        };
        let out = (words.iter().filter(|w| is_once(w)))
            .filter_map(right)
            .collect();
        for w in &words {
            seen.add(&text[w.at.clone()]);
        }
        seen.is_open = !line.ends;
        seen.last = last(&text).or(seen.last);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;
    use cw_lang::CharTable;

    const CALLS: [&str; 7] = [
        "SP9XYZ", "SP9XYW", "SP9XYZ/M", "K1AB", "W1A", "SP9XYMN", "SP9XYGE",
    ];

    fn lists() -> (CallTree, WordTree) {
        let words = WordTree::new(["SP9XYT", "THE"], &CharTable::every_letter(), 0.5);
        (CallTree::new(CALLS), words)
    }

    fn row(text: &str) -> Vec<u8> {
        let token = |c: char| match c {
            ' ' => SPACE,
            c => encode(&c.to_string()).unwrap()[0],
        };
        text.chars().map(token).collect()
    }

    /// The text `now` behind `known`, put right with the callsigns `given`, the newest one at the end.
    fn right_with(seen: &mut Seen, given: &[&str], line: [&str; 2], ends: bool) -> String {
        right_before(seen, given, line, [ends, false])
    }

    /// The same; `goes_on` = whether the transmission does.
    fn right_before(
        seen: &mut Seen,
        given: &[&str],
        line: [&str; 2],
        [ends, goes_on]: [bool; 2],
    ) -> String {
        let (calls, words) = lists();
        let copies = Copies {
            calls: &calls,
            words: &words,
        };
        let nodes: Vec<u32> = (given.iter())
            .map(|c| calls.node_of(&row(c)).unwrap())
            .collect();
        let [known, now] = line.map(row);
        let line = Line {
            known: &known,
            now: &now,
            begins: true,
            ends,
            goes_on,
        };
        let mut out = now.clone();
        let mut times: Vec<f64> = (0..now.len()).map(|i| i as f64).collect();
        let edits = copies.edits(&line, seen, |_| nodes.clone());
        for e in edits.iter().rev() {
            e.make(&mut out, &mut times);
        }
        // without times nothing breaks
        let (mut bare, mut none) = (now.clone(), Vec::new());
        for e in edits.iter().rev() {
            e.make(&mut bare, &mut none);
        }
        assert_eq!((bare, none.len()), (out.clone(), 0));
        assert_eq!(out.len(), times.len());
        assert!(times.is_sorted());
        decode(&out)
    }

    fn right(given: &[&str], now: &str) -> String {
        right_with(&mut Seen::default(), given, ["", now], true)
    }

    #[test]
    fn a_word_one_sign_off_a_given_callsign_becomes_it() {
        for (now, new) in [
            // another sign, one lost, one more
            ("DE SP9XYS K", "DE SP9XYZ K"),
            ("DE SP8XYZ K", "DE SP9XYZ K"),
            ("DE P9XYZ K", "DE SP9XYZ K"),
            ("DE SP9XZ K", "DE SP9XYZ K"),
            ("DE SP9XY K", "DE SP9XYZ K"),
            ("DE SP9XEYZ K", "DE SP9XYZ K"),
            // one more at an end stays, behind a space
            ("DE SP9XYZK", "DE SP9XYZ K"),
            ("RSP9XYZ K", "R SP9XYZ K"),
            // a portable ending
            ("DE SP9XY5/P K", "DE SP9XYZ/P K"),
            ("DE SP9XYZK/P K", "DE SP9XYZ/P K"),
            ("DE RSP9XYZ/P K", "DE R SP9XYZ/P K"),
            // `=` and `?` end a word
            ("SP9XYS=TNX", "SP9XYZ=TNX"),
            ("BK?SP9XYS?", "BK?SP9XYZ?"),
            // two signs off, two more, other signs, no digit
            ("DE SP9XAS K", "DE SP9XAS K"),
            ("DE SP9XYZKN", "DE SP9XYZKN"),
            ("DE SP9XY, K", "DE SP9XY, K"),
            ("DE SPNXYZ K", "DE SPNXYZ K"),
        ] {
            assert_eq!(right(&["SP9XYZ"], now), new);
            assert_eq!(right(&[], now), now);
        }
    }

    #[test]
    fn what_is_known_as_another_word_stays() {
        // a callsign of the list, also with its stroke, and an ordinary word
        for now in ["DE SP9XYW K", "DE SP9XYZ/M K", "DE SP9XYT K"] {
            assert_eq!(right(&["SP9XYZ"], now), now);
        }
        // a callsign of three signs is too short, one of four is not
        assert_eq!(right(&["W1A"], "W1B W1AB"), "W1B W1AB");
        assert_eq!(right(&["K1AB"], "K1AC"), "K1AB");
        let (calls, words) = lists();
        let copies = Copies {
            calls: &calls,
            words: &words,
        };
        for word in [
            "5NN", "599", "ENN", "57N", "5NN14", "UR599", "UR5NN", "RST579", "100W", "20M",
            "50KHZ", "1TT", "9A4N", "7030", "73", "THE", "K1", "W1A", "SP9XYZ",
        ] {
            assert!(!copies.is_stranger(&row(word)), "{word}");
        }
        for word in ["SP9XYS", "K1C", "3Z2ABC", "SP9XY5"] {
            assert!(copies.is_stranger(&row(word)), "{word}");
        }
    }

    #[test]
    fn the_newest_of_two_given_callsigns_wins() {
        assert_eq!(right(&["SP9XYW", "SP9XYZ"], "SP9XYS"), "SP9XYZ");
        assert_eq!(right(&["SP9XYZ", "SP9XYW"], "SP9XYS"), "SP9XYW");
    }

    #[test]
    fn only_what_is_not_in_the_text_before_changes() {
        let read = |known: &str, now: &str| {
            right_with(&mut Seen::default(), &["SP9XYZ"], [known, now], true)
        };
        for (known, now, new) in [
            ("SP9", "XYS K", "XYZ K"),
            ("SP9X", "Z K", "YZ K"),
            ("SP9X", "EYZ K", "YZ K"),
            ("SP9XYZ", "K", " K"),
            ("R", "SP9XYZ K", " SP9XYZ K"),
            ("SP9XY", " K", "Z K"),
            ("TNX=SP9", "XYS K", "XYZ K"),
            // the known start is not that of the callsign
            ("SP8", "XYZ K", "XYZ K"),
            ("P9", "XYZ K", "XYZ K"),
            ("RSP9", "XYZ K", "XYZ K"),
            ("SP9XYS", " K", " K"),
            ("SP9XYZK", " K", " K"),
            ("SP9XYS=", "TNX", "TNX"),
        ] {
            assert_eq!(read(known, now), new, "{known}|{now}");
        }
    }

    #[test]
    fn a_word_that_is_cut_stays() {
        let mut seen = Seen::default();
        assert_eq!(
            right_with(&mut seen, &["SP9XYZ"], ["", "K DE SP9XYS"], false),
            "K DE SP9XYS"
        );
        assert!(seen.is_open && seen.words.is_empty());
        // nobody knows how the first word begins
        let (calls, words) = lists();
        let copies = Copies {
            calls: &calls,
            words: &words,
        };
        let line = Line {
            known: &[],
            now: &row("P9XYZ P9XYZ"),
            begins: false,
            ends: true,
            goes_on: false,
        };
        let node = calls.node_of(&row("SP9XYZ")).unwrap();
        let edits = copies.edits(&line, &mut seen, |_| vec![node]);
        assert_eq!(edits, [Edit::More(6, row("S")[0])]);
    }

    #[test]
    fn the_start_of_a_given_callsign_waits_for_the_next_text() {
        let mut seen = Seen::default();
        let mut read = |line: [&str; 2]| right_before(&mut seen, &["SP9XYZ"], line, [true, true]);
        // the network has ended the word too early, or it has lost its last letter
        assert_eq!(read(["", "DE SP9XY"]), "DE SP9XY");
        assert_eq!(read(["SP9XY", "Z K"]), "Z K");
        assert_eq!(read(["", "DE SP9XY"]), "DE SP9XY");
        assert_eq!(read(["SP9XY", " K"]), "Z K");
        assert_eq!(read(["", "DE SP9XYS"]), "DE SP9XYZ");
    }

    #[test]
    fn a_letter_that_a_space_has_cut_off_is_not_lost() {
        for now in ["DE S P9XYZ K", "DE SP9XY Z K"] {
            assert_eq!(right(&["SP9XYZ"], now), now);
        }
        // also when it stands in the text before
        let mut seen = Seen::default();
        let mut read = |now: &str| right_with(&mut seen, &["SP9XYZ"], ["", now], true);
        assert_eq!(read("DE S "), "DE S ");
        assert_eq!(read("P9XYZ K"), "P9XYZ K");
        assert_eq!(read("P8XYZ SP9XY K"), "P8XYZ SP9XYZ K");
    }

    #[test]
    fn a_word_that_comes_twice_is_another_station() {
        // in one text both stay, also with an ending
        for now in ["SP9XYS SP9XYS", "SP9XYS DE SP9XYS/P"] {
            assert_eq!(right(&["SP9XYZ"], now), now);
        }
        assert_eq!(right(&["SP9XYZ"], "SP9XYS SP9XYG"), "SP9XYZ SP9XYZ");
        // over two texts, and from then on
        let mut seen = Seen::default();
        let mut read = |now: &str| right_with(&mut seen, &["SP9XYZ"], ["", now], true);
        assert_eq!(read("DE SP9XYS K"), "DE SP9XYZ K");
        assert_eq!(read("DE SP9XYG K"), "DE SP9XYZ K");
        for _ in 0..3 {
            assert_eq!(read("DE SP9XYS K"), "DE SP9XYS K");
        }
        // the oldest words are forgotten
        for i in 0..SEEN_WORDS {
            let word = format!("A{}B{}", i / 10, i % 10);
            read(&word);
        }
        assert_eq!(read("DE SP9XYS K"), "DE SP9XYZ K");
    }

    #[test]
    fn the_last_word_of_the_text_before_counts_once_it_is_over() {
        let (calls, words) = lists();
        let copies = Copies {
            calls: &calls,
            words: &words,
        };
        let word = row("SP9XYS");
        let mut seen = Seen {
            is_open: true,
            ..Seen::default()
        };
        copies.close(&mut seen, Some(&word));
        assert!(seen.has(&word) && !seen.is_open);
        let mut seen = Seen::default();
        copies.close(&mut seen, Some(&word));
        assert!(seen.words.is_empty());
    }

    #[test]
    fn near_in_elements() {
        let near = |a: &str, b: &str| is_near_in_elements(&row(a), &row(b));
        // only a gap: "--.." sent as "--" and ".."
        assert!(near("SP9XYMI", "SP9XYZ"));
        // one dot lost, one dash more, a dot that became a dash
        assert!(near("SP9XYTI", "SP9XYZ"));
        assert!(near("SP9XYMIT", "SP9XYZ"));
        assert!(near("SP9XYMA", "SP9XYZ"));
        // two elements off
        assert!(!near("SP9XYMM", "SP9XYZ"));
        assert!(!near("SP9XYT", "SP9XYZ"));
        // the same elements in two letters more, and in three
        assert!(near("SP9XYTTI", "SP9XYZ"));
        assert!(!near("SP9XYTTEE", "SP9XYZ"));
        // a token without dots and dashes makes no pair
        assert!(!is_near_in_elements(&[SPACE], &[SPACE]));
        assert!(!near("SP9XY Z", "SP9XYZ"));
    }

    #[test]
    fn a_word_near_a_given_callsign_in_its_elements_becomes_it() {
        for (now, new) in [
            // only the gaps, one element lost, one more, another one
            ("DE SP9XYMI K", "DE SP9XYZ K"),
            ("DE SP9XYTI K", "DE SP9XYZ K"),
            ("DE SP9XYMIT K", "DE SP9XYZ K"),
            ("DE SP9XYMA K", "DE SP9XYZ K"),
            // a letter that has fallen into two: "-..-" as "-.." and "-"
            ("DE SP9DTYZ K", "DE SP9XYZ K"),
            // a portable ending stays
            ("DE SP9XYMI/P K", "DE SP9XYZ/P K"),
            // two elements off
            ("DE SP9XYMM K", "DE SP9XYMM K"),
        ] {
            assert_eq!(right(&["SP9XYZ"], now), new, "{now}");
            assert_eq!(right(&[], now), now);
        }
        // what is no stranger, and what comes twice, stays
        for now in [
            "DE SP9XYW K",
            "DE SP9XYT K",
            "THE 5NN 100W",
            "599 UR5NN",
            "DE SPXYMI K",
            "SP9XYMI DE SP9XYMI",
        ] {
            assert_eq!(right(&["SP9XYZ"], now), now);
        }
        let mut seen = Seen::default();
        let mut read = |now: &str| right_with(&mut seen, &["SP9XYZ"], ["", now], true);
        assert_eq!(read("DE SP9XYMI K"), "DE SP9XYZ K");
        assert_eq!(read("DE SP9XYMI K"), "DE SP9XYMI K");
        // a word that is one letter off an older callsign and near a newer one: one letter off wins
        assert!(is_near_in_elements(&row("SP9XYMI"), &row("SP9XYZ")));
        assert_eq!(right(&["SP9XYMN", "SP9XYZ"], "SP9XYMI"), "SP9XYMN");
        // two near in their elements: the newer one
        assert_eq!(right(&["SP9XYGE", "SP9XYZ"], "SP9XYMI"), "SP9XYZ");
    }

    #[test]
    fn near_in_elements_over_a_border() {
        let read = |known: &str, now: &str| {
            right_with(&mut Seen::default(), &["SP9XYZ"], [known, now], true)
        };
        for (known, now, new) in [
            ("SP9", "XYMI K", "XYZ K"),
            ("SP9XY", "MI K", "Z K"),
            ("R SP9", "XYMI", "XYZ"),
            // the known start is not that of the callsign
            ("SP9XYM", "I K", "I K"),
            // nothing new
            ("SP9XYMI", " K", " K"),
        ] {
            assert_eq!(read(known, now), new, "{known}|{now}");
        }
    }

    #[test]
    fn the_new_letters_of_a_word_have_the_times_of_the_old_ones() {
        let made = |word: &str, call: &str, known: usize| {
            let mut tokens = row(word);
            let mut times: Vec<f64> = (0..tokens.len()).map(|i| i as f64).collect();
            whole(&tokens, &row(call), known)
                .unwrap()
                .make(&mut tokens, &mut times);
            assert_eq!(times.len(), tokens.len());
            assert!(times.is_sorted());
            (decode(&tokens), times)
        };
        let t = |n: &[u8]| n.iter().map(|&i| f64::from(i)).collect::<Vec<_>>();
        // a shorter callsign: the last dot of "Z" lies in "I"
        assert_eq!(
            made("SP9XYMI", "SP9XYZ", 3),
            ("SP9XYZ".into(), t(&[0, 1, 2, 3, 4, 6]))
        );
        // a longer one: "M" and "I" both lie in "Z"
        assert_eq!(
            made("SP9XYZ", "SP9XYMI", 3),
            ("SP9XYMI".into(), t(&[0, 1, 2, 3, 4, 5, 5]))
        );
        // one element lost ("-.." and "--.."), and one more
        assert_eq!(
            made("SP9XYD", "SP9XYZ", 5),
            ("SP9XYZ".into(), t(&[0, 1, 2, 3, 4, 5]))
        );
        assert_eq!(
            made("SP9XYMIT", "SP9XYZ", 5),
            ("SP9XYZ".into(), t(&[0, 1, 2, 3, 4, 6]))
        );
        // nothing to replace, or nothing to put there
        for (word, call, known) in [
            ("SP9XY", "SP9XY", 5),
            ("SP9XYE", "SP9XY", 5),
            ("SP9XY", "SP9XYE", 5),
            ("SP9XYZ", "SP9XYZ", 3),
            ("SP9XYMI", "SP9XYZ", 6),
        ] {
            assert_eq!(whole(&row(word), &row(call), known), None, "{word} {call}");
        }
    }

    #[test]
    fn a_new_token_has_the_time_of_the_one_before_it() {
        let make = |edit: Edit, text: &str| {
            let (mut tokens, mut times) = (row(text), vec![1.0, 2.0, 3.0]);
            edit.make(&mut tokens, &mut times);
            (decode(&tokens), times)
        };
        let t = row("T")[0];
        assert_eq!(
            make(Edit::Other(1, t), "ABC"),
            ("ATC".into(), vec![1.0, 2.0, 3.0])
        );
        assert_eq!(
            make(Edit::More(2, t), "ABC"),
            ("ABTC".into(), vec![1.0, 2.0, 2.0, 3.0])
        );
        assert_eq!(
            make(Edit::More(0, t), "ABC"),
            ("TABC".into(), vec![1.0, 1.0, 2.0, 3.0])
        );
        assert_eq!(make(Edit::Less(0), "ABC"), ("BC".into(), vec![2.0, 3.0]));
        // without times
        let (mut tokens, mut times) = (row("ABC"), Vec::new());
        Edit::Less(1).make(&mut tokens, &mut times);
        assert_eq!((decode(&tokens).as_str(), times.len()), ("AC", 0));
        assert_eq!(Edit::More(2, t).at(), 2);
    }
}
