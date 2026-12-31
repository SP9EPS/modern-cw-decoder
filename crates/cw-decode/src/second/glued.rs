//! Words that were written without a space between them (SPEC §35, "Słowa sklejone"): many operators send a callsign and the report in one
//! go, "SP9ABC5NN14". Nobody finds the callsign in such a word, neither the eye nor a list of stations.

use super::breaks::BREAK;
use super::calls::{CallTree, LEAST_CUT, OUT};
use super::words::WordTree;
use super::{tidy, SecondChar};
use cw_core::token::{decode, SPACE};
use std::ops::Range;

/// The words that are sent next to a callsign.
const WORDS: [&str; 8] = ["CQ", "TEST", "TU", "DE", "QSL", "5NN", "ENN", "599"];
/// Those of them that are a report.
const REPORTS: [&str; 3] = ["5NN", "ENN", "599"];
/// Words that follow a callsign and are no end of one.
const BESIDE: [&str; 10] = [
    "CQ", "TEST", "TU", "DE", "QSL", "5NN", "ENN", "599", "R", "K",
];
/// A further word that is sent next to a callsign in a conversation ([`Talk`]).
const GREETING: &str = "73";
/// The words that a general call is sent with in a conversation, beside [`WORDS`] and [`GREETING`].
const DISTANT: &str = "DX";
/// The token of `?`.
pub(super) const QUESTION: u8 = 39;
/// The most signs of a number after a report.
const NUMBER: usize = 4;
/// A callsign with fewer signs is not put together from words, nor looked for after a wrong copy of itself: chance makes such ones.
const LEAST_CALL: usize = LEAST_CUT;
/// A callsign is put together from at most so many words.
const MOST_WORDS: usize = 4;

/// What is known about the spaces beside a callsign in a conversation (T67.59): the callsigns and the ordinary words.
#[derive(Clone, Copy)]
pub(super) struct Talk<'a> {
    pub calls: &'a CallTree,
    pub words: &'a WordTree,
    /// The conversation is in another language, whose words the list does not have.
    pub is_foreign: bool,
    /// The spaces of a callsign (T67.59).
    pub call_spaces: bool,
    /// A general call that was sent in one go (T67.61).
    pub general_calls: bool,
}

/// The pieces of the start of a word: as few as possible.
#[derive(Clone, Copy)]
struct Pieces {
    count: usize,
    /// There is no other way with as few of them.
    only: bool,
    /// One of them is a callsign.
    has_call: bool,
    /// Where the last one begins.
    from: usize,
}

/// Whether the end of a word is a report with a number, as it is sent in one go: "5NN14", "5NNA4".
fn is_report_with_number(piece: &str) -> bool {
    let Some(number) = REPORTS.iter().find_map(|r| piece.strip_prefix(r)) else {
        return false;
    };
    is_number(number)
}

/// The word of thanks that ends an over.
const THANKS: &str = "TU";

/// Where `TU` begins in a word (as tokens) that is made of a number and `TU` and of nothing else (T67.80); `None` in every other word. The number is one to four digits, a
/// report (`5NN`, `ENN`, `599`) or a report with its number. With letters it is none, because such a word may be a callsign (`9A4TU`).
pub(crate) fn before_thanks(word: &[u8]) -> Option<usize> {
    let text = decode(word);
    let number = text.strip_suffix(THANKS)?;
    let is_digits =
        (1..=NUMBER).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    // one sign for each token, so that the place in the text is the place in the tokens
    let is_known = is_digits || REPORTS.contains(&number) || is_report_with_number(number);
    (text.len() == word.len() && is_known).then_some(number.len())
}

/// Whether a word is a report, alone, with its number or behind what is sent before one: "579", "5NN14", "UR599".
pub(super) fn is_report(word: &str) -> bool {
    let before = ["UR", "RST"].iter().find_map(|w| word.strip_prefix(w));
    let word = before.unwrap_or(word);
    let is_short = |b: &[u8]| {
        let is_digit = |c: &u8| c.is_ascii_digit() || *c == b'N';
        b.len() == 3 && b"345E".contains(&b[0]) && b[1..].iter().all(is_digit)
    };
    is_short(word.as_bytes()) || is_report_with_number(word)
}

/// Whether a word is a number as it is sent after a report: "14", "A4", "9TT".
pub(super) fn is_number(number: &str) -> bool {
    // the letters stand for digits that take longer; a single E, U or O may be anything
    (1..=NUMBER).contains(&number.len())
        && !REPORTS.contains(&number)
        && number.bytes().all(|b| b"0123456789ATNEUO".contains(&b))
        && number.bytes().any(|b| b"0123456789ATN".contains(&b))
}

/// Where the pieces of a word begin, without the first one. Empty when it is no word of letters and digits that is made of callsigns of
/// the list, of the words that are sent next to one and of a report with a number at its end, when none of its pieces is a callsign, and
/// when there are several ways with the fewest pieces.
fn borders(calls: &CallTree, word: &[u8]) -> Vec<usize> {
    pieces(calls, word, None)
}

/// [`borders`]; in a conversation also with `73`, with a callsign right behind a copy of it that has one sign wrong, and of a word that is not over
/// (`false`): there the last piece is the start of a callsign behind a `DE`, or right behind a callsign a `DE` or the start of the same one.
fn pieces(calls: &CallTree, word: &[u8], talk: Option<(Talk, bool)>) -> Vec<usize> {
    // one letter or digit for each token
    let text = decode(word);
    let is_plain = text.len() == word.len() && text.bytes().all(|b| b.is_ascii_alphanumeric());
    if calls.is_empty() || !is_plain {
        return Vec::new();
    }
    let is_over = talk.is_none_or(|t| t.1);
    let copies = talk.map_or_else(Vec::new, |_| wrong_copies(calls, word));
    // the pieces up to each place that they can reach
    let mut few: Vec<Option<Pieces>> = vec![None; word.len() + 1];
    few[0] = Some(Pieces {
        count: 0,
        only: true,
        has_call: false,
        from: 0,
    });
    for from in 0..word.len() {
        let Some(before) = few[from] else {
            continue;
        };
        let mut node = 0;
        for end in from + 1..=word.len() {
            if node != OUT {
                node = calls.step(node, word[end - 1]);
            }
            let piece = &text[from..end];
            let is_call = node != OUT && calls.is_call(&word[from..end]);
            let is_last = end == word.len() && is_report_with_number(piece);
            let is_word = WORDS.contains(&piece)
                || talk.is_some() && piece == GREETING
                || copies.contains(&(from..end));
            let is_piece = match talk {
                Some((talk, false)) if end == word.len() => {
                    let last = &word[before.from..from];
                    let is_long = last.len() >= LEAST_CALL && calls.is_call(last);
                    text[before.from..from] == *"DE" && talk.may_begin(&word[before.from..])
                        || is_long
                            && (piece == "DE"
                                || piece.len() > 2 && last.starts_with(&word[from..end]))
                }
                _ => is_call || is_last || is_word,
            };
            if !is_piece {
                continue;
            }
            let more = Pieces {
                count: before.count + 1,
                has_call: before.has_call || is_call || !is_over && end == word.len(),
                from,
                ..before
            };
            few[end] = Some(match few[end] {
                Some(old) if old.count < more.count => old,
                Some(old) if old.count == more.count => Pieces { only: false, ..old },
                _ => more,
            });
        }
    }
    let mut out = Vec::new();
    let mut last = few[word.len()].filter(|p| p.only && p.has_call);
    while let Some(p) = last.filter(|p| p.from > 0) {
        out.push(p.from);
        last = few[p.from];
    }
    out.reverse();
    out
}

/// Where the pieces of a general call that was sent in one go begin, without the first one: `CQCQDE`. It is made wholly of the words that are sent next to a
/// callsign, one of them a `CQ`, and is no callsign of the list itself. Of a word that is not over (`false`) the last piece may be the start of such a
/// word, but no digit: that may be a callsign (`CQ7ABC`).
fn general_call(calls: &CallTree, word: &[u8], is_over: bool) -> Vec<usize> {
    let text = decode(word);
    let is_plain = text.len() == word.len() && text.bytes().all(|b| b.is_ascii_alphanumeric());
    let is_known = match is_over {
        true => calls.is_call(word),
        false => calls.has_start(word),
    };
    if !is_plain || is_known || !text.contains("CQ") {
        return Vec::new();
    }
    let words = || WORDS.into_iter().chain([GREETING, DISTANT]);
    // the fewest pieces up to each place, and where the last of them begins
    let mut few: Vec<Option<(usize, usize, bool)>> = vec![None; text.len() + 1];
    few[0] = Some((0, 0, false));
    for from in 0..text.len() {
        let Some((count, _, has_call)) = few[from] else {
            continue;
        };
        for end in from + 1..=text.len() {
            let piece = &text[from..end];
            let is_last = end == text.len();
            let is_start = || {
                piece.bytes().all(|b| b.is_ascii_alphabetic())
                    && words().any(|w| w.starts_with(piece))
            };
            let is_piece = words().any(|w| w == piece)
                || is_last && (is_report_with_number(piece) || !is_over && is_start());
            if is_piece && few[end].is_none_or(|old| count + 1 < old.0) {
                few[end] = Some((count + 1, from, has_call || piece == "CQ"));
            }
        }
    }
    let mut out = Vec::new();
    let mut last = few[text.len()].filter(|p| p.2);
    while let Some((_, from, _)) = last.filter(|p| p.1 > 0) {
        out.push(from);
        last = few[from];
    }
    out.reverse();
    out
}

/// [`borders`] for every part of a word between two breaks (`=`), as places in the word. A part that was cut stays as it is; `begins`, `ends` as
/// in [`divide`], for the word.
fn borders_between(calls: &CallTree, word: &[u8], [begins, ends]: [bool; 2]) -> Vec<usize> {
    let mut from = 0;
    let mut out = Vec::new();
    for part in word.split(|t| *t == BREAK) {
        let to = from + part.len();
        if (from > 0 || begins) && (to < word.len() || ends) {
            out.extend(borders(calls, part).into_iter().map(|at| from + at));
        }
        from = to + 1;
    }
    out
}

/// The places in a word that hold a copy of a callsign with one sign wrong, lost or added, right before that callsign.
fn wrong_copies(calls: &CallTree, word: &[u8]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for from in LEAST_CALL - 1..word.len() {
        let mut node = 0;
        for end in from + 1..=word.len() {
            node = calls.step(node, word[end - 1]);
            if node == OUT {
                break;
            }
            let call = &word[from..end];
            if call.len() < LEAST_CALL || !calls.is_call(call) {
                continue;
            }
            for n in call.len() - 1..=(call.len() + 1).min(from) {
                let copy = from - n..from;
                if is_near(&word[copy.clone()], call) && !out.contains(&copy) {
                    out.push(copy);
                }
            }
        }
    }
    out
}

/// Whether two words differ in one sign: another one, one more or one less.
pub(super) fn is_near(one: &[u8], other: &[u8]) -> bool {
    let (short, long) = match one.len() <= other.len() {
        true => (one, other),
        false => (other, one),
    };
    let same = short.iter().zip(long).take_while(|(a, b)| a == b).count();
    match long.len() - short.len() {
        0 => same < long.len() && short[same + 1..] == long[same + 1..],
        1 => short[same..] == long[same + 1..],
        _ => false,
    }
}

impl Talk<'_> {
    /// Whether `word`, a `DE` with more signs behind it, may be the start of `DE` and a callsign of the list, and not that of an ordinary word (`DEAR`). In another language
    /// it has the digit of the callsign, too: nobody knows its words (`DEKUJI`, `DEIN`).
    fn may_begin(&self, word: &[u8]) -> bool {
        !self.words.is_empty()
            && word.len() > 2
            && (!self.is_foreign || decode(word).bytes().any(|b| b.is_ascii_digit()))
            && self.calls.has_start(&word[2..])
            && !self.words.has_start(word)
    }

    /// [`borders`] in a conversation for every part of a word between two breaks or question marks. `begins`, `ends` as in [`borders_between`]; of the last word of a
    /// text that is not over the start of a callsign behind a `DE` is set apart, too, and what follows a callsign ([`pieces`]). A general call
    /// has its pieces without a callsign, too ([`general_call`]).
    pub fn borders(&self, word: &[u8], [begins, ends]: [bool; 2]) -> Vec<usize> {
        let mut from = 0;
        let mut out = Vec::new();
        for part in word.split(|t| *t == BREAK || *t == QUESTION) {
            let to = from + part.len();
            if from > 0 || begins {
                let is_over = to < word.len() || ends;
                let mut inside = match self.call_spaces {
                    true => pieces(self.calls, part, Some((*self, is_over))),
                    false => Vec::new(),
                };
                if inside.is_empty() && self.general_calls {
                    inside = general_call(self.calls, part, is_over);
                }
                let is_known =
                    !inside.is_empty() || self.call_spaces && is_over && self.calls.is_call(part);
                // the space beside a break is that of `breaks`
                if from > 0 && word[from - 1] == QUESTION && is_known {
                    out.push(from);
                }
                out.extend(inside.into_iter().map(|at| from + at));
            }
            from = to + 1;
        }
        out
    }

    /// Whether the word that `before` and `after` make together is divided between them; `is_over` = whether it ends with `after`.
    pub fn is_border(&self, before: &[u8], after: &[u8], is_over: bool) -> bool {
        self.borders(&[before, after].concat(), [true, is_over])
            .contains(&before.len())
    }

    /// The spaces of a text (tokens) that cut a callsign of the list, as places in it: two to four words that stand side by side, with five signs or more
    /// together. None of them is a callsign or a word that is sent next to one, and not all of them are ordinary words or numbers (`ON 6M AT`).
    /// `begins`, `ends` = whether the first word begins and the last one ends in the text; `is_gap` = whether a space may go.
    pub fn cuts(
        &self,
        text: &[u8],
        whole: [bool; 2],
        is_gap: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let is_piece = |word: &[u8]| !is_beside(word);
        let is_known = |word: &[u8]| self.words.contains(word) || tidy::is_number(word);
        let calls = self.calls;
        cuts(calls, is_known, text, whole, is_piece, is_gap, |_, _| true)
    }

    /// Where the words of decoded characters begin; `ends` = whether the last one is over. When it is not, only its characters before `later` count: the sound ends in
    /// the next one, and what was read of that is no letter.
    pub fn begins(&self, chars: &[SecondChar], later: Option<usize>, ends: bool) -> Vec<bool> {
        let mut out: Vec<bool> = chars.iter().map(|c| c.starts_word).collect();
        let mut from = 0;
        for word in chars.chunk_by(|_, c| !c.starts_word) {
            let to = from + word.len();
            let is_over = to < chars.len() || ends;
            let known = match later {
                Some(at) if !is_over && at > from => at - from,
                _ => word.len(),
            };
            let tokens: Vec<u8> = word[..known].iter().map(|c| c.token).collect();
            for at in self.borders(&tokens, [true, is_over]) {
                out[from + at] = true;
            }
            from = to;
        }
        out
    }

    /// The text (tokens) with its words divided; `None` when all of them stay as they are. `whole` as in [`divide`].
    pub fn divided(&self, whole: [bool; 2], text: &[u8]) -> Option<Vec<u8>> {
        divided_by(text, whole, |word, whole| self.borders(word, whole))
    }
}

/// Whether a word is one that is sent next to a callsign, in a conversation.
pub(super) fn is_beside(word: &[u8]) -> bool {
    let text = decode(word);
    BESIDE.contains(&text.as_str()) || text == GREETING
}

/// [`Talk::cuts`] for the callsigns that `is_meant` takes (the place of the first word and the tokens of the callsign), of the words that `is_piece` takes; not all of them
/// may be words by themselves (`is_known`).
pub(super) fn cuts(
    calls: &CallTree,
    is_known: impl Fn(&[u8]) -> bool,
    text: &[u8],
    [begins, ends]: [bool; 2],
    is_piece: impl Fn(&[u8]) -> bool,
    is_gap: impl Fn(usize) -> bool,
    is_meant: impl Fn(usize, &[u8]) -> bool,
) -> Vec<usize> {
    // the words as places in the text
    let (mut words, mut from) = (Vec::new(), 0);
    for word in text.split(|t| *t == SPACE) {
        words.push(from..from + word.len());
        from += word.len() + 1;
    }
    let is_whole = |k: usize| (k > 0 || begins) && (k + 1 < words.len() || ends);
    let may_join = |k: usize| {
        let word = &text[words[k].clone()];
        is_whole(k)
            && !word.is_empty()
            && decode(word).bytes().all(|b| b.is_ascii_alphanumeric())
            && !calls.is_call(word)
            && is_piece(word)
    };
    let is_cut = |k: usize, n: usize| {
        let call: Vec<u8> = (words[k..k + n].iter())
            .flat_map(|w| &text[w.clone()])
            .copied()
            .collect();
        call.len() >= LEAST_CALL
            && calls.is_call(&call)
            && (k..k + n).all(may_join)
            && words[k..k + n - 1].iter().all(|w| is_gap(w.end))
            && !words[k..k + n].iter().all(|w| is_known(&text[w.clone()]))
            && is_meant(words[k].start, &call)
    };
    let (mut out, mut k) = (Vec::new(), 0);
    while k < words.len() {
        let most = MOST_WORDS.min(words.len() - k);
        let n = (2..=most).rev().find(|n| is_cut(k, *n)).unwrap_or(1);
        out.extend(words[k..k + n - 1].iter().map(|w| w.end));
        k += n;
    }
    out
}

/// Whether the word that `before` and `after` make together is divided between them.
pub(super) fn is_border(calls: &CallTree, before: &[u8], after: &[u8]) -> bool {
    borders(calls, &[before, after].concat()).contains(&before.len())
}

/// Whether a callsign of the list lies across the end of `before`, a word with a silence behind it, and the start of `after`: alone, beside
/// the words that are sent next to one or another sign (`XYZ/P`, `XYZ?`, `=SP9`), or cut when `after` is not `whole`, because the word goes on.
/// A stroke belongs to the callsign beside it (`SP9XYZ`, `/P`).
pub(super) fn has_call_across(calls: &CallTree, before: &[u8], after: &[u8], whole: bool) -> bool {
    let is_stroke = |t: Option<&u8>| t.is_some_and(|t| decode(&[*t]) == "/");
    if is_stroke(before.last()) || is_stroke(after.first()) {
        return true;
    }
    let [near, next] = beside(before, after);
    let is_over = whole || next.len() < after.len();
    // a callsign of the list may have a stroke of its own
    lies_across(calls, before, after, whole)
        || !near.is_empty() && !next.is_empty() && lies_across(calls, near, next, is_over)
}

/// The letters and digits next to the silence between `before` and `after`, up to the first other sign on each side.
fn beside<'a>(before: &'a [u8], after: &'a [u8]) -> [&'a [u8]; 2] {
    let is_other = |t: &u8| !matches!(decode(&[*t]).as_bytes(), [b] if b.is_ascii_alphanumeric());
    let from = before.iter().rposition(is_other).map_or(0, |i| i + 1);
    let to = after.iter().position(is_other).unwrap_or(after.len());
    [&before[from..], &after[..to]]
}

/// The words on both sides of a silence that are whole by themselves, a callsign of the list or a report: the number of signs of each, `None`
/// for another word. `before` ends with the silence and its start is known; `whole` = whether `after` is over. Neither counts when both
/// together may be one word: the start of a callsign of the list, a report with its number, or a callsign that is not on the list
/// (`K1AB`, `C`), nor when they may be two other ones (`W1A`, `WK1ABC` with `W1AW` on the list).
pub(super) fn known_beside(
    calls: &CallTree,
    before: &[u8],
    after: &[u8],
    whole: bool,
) -> [Option<usize>; 2] {
    let near = beside(before, after);
    let word = near.concat();
    let [text, next] = [&word, near[1]].map(decode);
    let is_call = calls.is_call(near[0]);
    let is_known = |w: &[u8]| {
        let text = decode(w);
        calls.is_call(w) || REPORTS.contains(&text.as_str()) || is_report_with_number(&text)
    };
    // two other words, divided elsewhere
    let mut ends = near[0].len() + 1..word.len();
    let is_one = calls.has_start(&word)
        || ends.any(|n| calls.is_call(&word[..n]) && is_known(&word[n..]))
        || !has_number_beside(before, after)
            && (is_report_with_number(&text) && !WORDS.contains(&next.as_str())
                || text.bytes().all(|b| b.is_ascii_digit()))
        // the number may go on, with other words behind it
        || is_report_with_number(&decode(near[0]))
            && next.starts_with(|c: char| c.is_ascii_digit())
            && !calls.is_call(near[1])
        || is_call && !BESIDE.contains(&next.as_str()) && ends_as_a_callsign(&text, next.len());
    if is_one {
        return [None; 2];
    }
    let is_over = [true, whole || near[1].len() < after.len()];
    [0, 1].map(|i| (is_over[i] && is_known(near[i])).then_some(near[i].len()))
}

/// Whether a report ends beside the silence between `before` and `after`, and its number comes after it, perhaps with other words behind it.
pub(super) fn has_number_beside(before: &[u8], after: &[u8]) -> bool {
    let [report, next] = beside(before, after).map(decode);
    let is_number = next.starts_with(|c: char| c.is_ascii_digit())
        || !WORDS.contains(&next.as_str()) && is_report_with_number(&format!("{report}{next}"));
    REPORTS.contains(&report.as_str()) && is_number && !REPORTS.contains(&next.as_str())
}

/// Whether `text` ends with a digit and one to three letters, `n` of them or more, as an ordinary callsign.
fn ends_as_a_callsign(text: &str, n: usize) -> bool {
    let letters = text
        .bytes()
        .rev()
        .take_while(u8::is_ascii_alphabetic)
        .count();
    (n.max(1)..=3).contains(&letters)
}

/// [`has_call_across`] for one word without the signs around it.
fn lies_across(calls: &CallTree, before: &[u8], after: &[u8], whole: bool) -> bool {
    let word = [before, after].concat();
    let between = borders(calls, &word);
    if !between.is_empty() {
        // two whole words are divided right at the silence
        return !(whole && between.contains(&before.len()));
    }
    let is_there = |from: usize| {
        let rest = &word[from..];
        let ends = before.len() + 1 - from..rest.len();
        calls.is_call(rest)
            || !whole
                && (calls.has_start(rest) || ends.into_iter().any(|n| calls.is_call(&rest[..n])))
    };
    // where the callsign may begin: with the word, or after words that are sent next to one
    let text = decode(before);
    let is_plain = text.len() == before.len() && text.is_ascii();
    let mut begins = vec![false; before.len()];
    for k in 0..before.len() {
        begins[k] = k == 0
            || is_plain
                && WORDS
                    .iter()
                    .any(|w| text[..k].ends_with(w) && begins[k - w.len()]);
        if begins[k] && is_there(k) {
            return true;
        }
    }
    false
}

/// Whether the word `k` of `n` begins and ends in the text, when the first one `begins` and the last one `ends` in it.
fn is_whole(k: usize, n: usize, [begins, ends]: [bool; 2]) -> [bool; 2] {
    [k > 0 || begins, k + 1 < n || ends]
}

/// Divides the words of decoded characters. `whole` = whether the first word begins in them, and whether the last one ends in them: a word
/// that was cut stays as it is.
pub(super) fn divide(calls: &CallTree, whole: [bool; 2], chars: &mut [SecondChar]) {
    let n = chars.chunk_by(|_, c| !c.starts_word).count();
    for (k, word) in chars.chunk_by_mut(|_, c| !c.starts_word).enumerate() {
        let tokens: Vec<u8> = word.iter().map(|c| c.token).collect();
        for at in borders_between(calls, &tokens, is_whole(k, n, whole)) {
            word[at].starts_word = true;
        }
    }
}

/// [`divide`] for a text (tokens); `None` when all its words stay as they are.
pub(super) fn divided(calls: &CallTree, whole: [bool; 2], text: &[u8]) -> Option<Vec<u8>> {
    divided_by(text, whole, |word, whole| {
        borders_between(calls, word, whole)
    })
}

/// A text (tokens) with a space at the `borders` of every word, which get the word and whether it begins and ends in the text; `None` when there are none.
fn divided_by(
    text: &[u8],
    whole: [bool; 2],
    borders: impl Fn(&[u8], [bool; 2]) -> Vec<usize>,
) -> Option<Vec<u8>> {
    let words = || text.split(|t| *t == SPACE);
    let n = words().filter(|w| !w.is_empty()).count();
    let mut out = Vec::with_capacity(text.len() + n);
    let mut k = 0;
    for (i, word) in words().enumerate() {
        if i > 0 {
            out.push(SPACE);
        }
        if word.is_empty() {
            continue;
        }
        let mut from = 0;
        for at in borders(word, is_whole(k, n, whole)) {
            out.extend_from_slice(&word[from..at]);
            out.push(SPACE);
            from = at;
        }
        out.extend_from_slice(&word[from..]);
        k += 1;
    }
    (out.len() > text.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::super::code::tokens;
    use super::*;
    use cw_core::token::encode;

    #[test]
    fn tu_begins_behind_a_number_or_a_report_alone() {
        let at = |w: &str| before_thanks(&cw_core::token::encode(w).unwrap());
        for (word, k) in [
            ("14TU", 2),
            ("5TU", 1),
            ("0123TU", 4),
            ("599TU", 3),
            ("5NNTU", 3),
            ("5NN14TU", 5),
            ("ENNTU", 3),
            ("5NNA4TU", 5),
        ] {
            assert_eq!(at(word), Some(k), "{word}");
        }
        for word in [
            "9A4TU", "TU", "ATU", "K1TU", "14TUX", "14TU?", "12345TU", "4U1TU", "14", "14T",
            "TU14", "4TTU",
        ] {
            assert_eq!(at(word), None, "{word}");
        }
    }

    const LIST: [&str; 9] = [
        "SP9ABC", "SP9AB", "K1ABC", "W1AW", "W1A", "WK1ABC", "SP8K", "TU5AB", "599",
    ];

    /// The signs beside a callsign hide it from the silence as little as the words do.
    #[test]
    fn a_callsign_lies_across_a_silence_also_beside_another_sign() {
        let calls = CallTree::new(["SP9XYZ", "K1ABC", "KH6/AB1C"]);
        let across = |before: &str, after: &str, whole: bool| {
            let [before, after] = [before, after].map(|t| encode(t).unwrap());
            has_call_across(&calls, &before, &after, whole)
        };
        for (before, after) in [
            ("SP9", "XYZ"),
            ("SP9", "XYZ/P"),
            ("SP9", "XYZ?"),
            ("SP9", "XYZ=TNX"),
            ("SP9", "XYZ5NN/14"),
            ("TNX=SP9", "XYZ"),
            ("F/SP9", "XYZ/P"),
            ("=TESTSP9", "XYZ"),
            ("SP9XYZ", "/P"),
            ("SP9XYZ/", "P"),
            ("KH6/AB", "1C"),
            ("KH", "6/AB1C"),
        ] {
            assert!(across(before, after, true), "{before} {after}");
            assert!(across(before, after, false), "{before} {after}");
        }
        for (before, after) in [
            ("SP9", "KYZ/P"),
            ("SP9XYZ", "=TNX"),
            ("SP9XYZ?", "K1ABC"),
            ("SP9=", "XYZ"),
            ("SP9", "=XYZ"),
            ("K1ABC", "SP9XYZ"),
            ("TNX=K1ABC", "SP9XYZ/P"),
            ("5NN", "TU"),
        ] {
            assert!(!across(before, after, true), "{before} {after}");
        }
        // what goes on may become a callsign, but not over another sign
        assert!(across("SP9", "XY", false) && !across("SP9", "XY", true));
        assert!(across("TNX=SP9", "XY", false) && !across("SP9", "XY=", false));
    }

    #[test]
    fn a_known_word_beside_a_silence_is_whole_by_itself() {
        let calls = CallTree::new([
            "SP9XYZ", "K1ABC", "K1AB", "DL2XY", "W1A", "W1AW", "WK1ABC", "3Z1A",
        ]);
        let known = |before: &str, after: &str, whole: bool| {
            let [before, after] = [before, after].map(|t| encode(t).unwrap());
            known_beside(&calls, &before, &after, whole)
        };
        for (before, after, want) in [
            ("R", "SP9XYZ", [None, Some(6)]),
            ("SP9XYZ", "R", [Some(6), None]),
            ("SP9XYZ", "DL2XY", [Some(6), Some(5)]),
            ("TU", "5NN15", [None, Some(5)]),
            ("5NN", "TU", [Some(3), None]),
            ("ENN14", "TU", [Some(5), None]),
            ("599", "K1ABC", [Some(3), Some(5)]),
            // beside another sign
            ("TNX=SP9XYZ", "R", [Some(6), None]),
            ("R", "SP9XYZ/P", [None, Some(6)]),
            ("R", "SP9XYZ?", [None, Some(6)]),
            // no known word
            ("UR", "TU", [None, None]),
            ("SP9XY", "TU", [None, None]),
            // the number after a report
            ("5NN", "14", [Some(3), None]),
            ("5NN", "TT1", [Some(3), None]),
            ("599", "014", [Some(3), None]),
            // inside that number, a number, a callsign that is not on the list, and the start of one that is
            ("5NN1", "4", [None, None]),
            ("5NN1", "4K1ABC", [None, None]),
            ("5NN14", "3Z1A", [Some(5), Some(4)]),
            ("1", "599", [None, None]),
            ("DL2XY", "Z", [None, None]),
            ("W1A", "XY", [None, None]),
            ("K1AB", "C", [None, None]),
            ("W1A", "TU", [Some(3), None]),
            ("W1A", "K", [Some(3), None]),
            // two other words
            ("W1A", "WK1ABC", [None, None]),
            // four letters are no end of a callsign
            ("SP9XYZ", "A", [Some(6), None]),
        ] {
            assert_eq!(known(before, after, true), want, "{before} {after}");
        }
        // a word that goes on is not known yet, unless another sign ends it
        assert_eq!(known("R", "SP9XYZ", false), [None; 2]);
        assert_eq!(known("R", "SP9XYZ?", false), [None, Some(6)]);
        assert_eq!(known("SP9XYZ", "R", false), [Some(6), None]);
    }

    #[test]
    fn a_number_stands_beside_its_report() {
        for (before, after, want) in [
            ("5NN", "14", true),
            ("UR=599", "TT1?", true),
            ("5NN", "14K1ABC", true),
            ("5NN", "TU", false),
            ("5NN", "K1ABC", false),
            ("5NN", "599", false),
            ("5NN", "5NN", false),
            ("5NN1", "4", false),
            ("K1ABC", "14", false),
            ("5NN", "", false),
        ] {
            let [a, b] = [before, after].map(|t| encode(t).unwrap());
            assert_eq!(has_number_beside(&a, &b), want, "{before} {after}");
        }
    }

    /// What the rule makes of a text, by both ways.
    fn read(calls: &[&str], text: &str, whole: [bool; 2]) -> String {
        let calls = CallTree::new(calls.iter().copied());
        let row = encode(text).unwrap();
        let of_text = divided(&calls, whole, &row);
        assert!(of_text.as_ref() != Some(&row), "{text}");
        let mut chars = Vec::new();
        for (k, word) in text.split_whitespace().enumerate() {
            for (i, &token) in tokens(word).unwrap().iter().enumerate() {
                chars.push(SecondChar {
                    token,
                    starts_word: i == 0,
                    starts_transmission: k == 0 && i == 0,
                    start_s: chars.len() as f64,
                    ..SecondChar::default()
                });
            }
        }
        let before = chars.clone();
        divide(&calls, whole, &mut chars);
        for (a, b) in chars.iter().zip(&before) {
            let same = SecondChar {
                starts_word: b.starts_word,
                ..*a
            };
            assert!(same == *b && (a.starts_word || !b.starts_word), "{text}");
        }
        let out = decode(&of_text.unwrap_or(row));
        assert_eq!(super::super::tidy::text(&chars), out.trim(), "{text}");
        out
    }

    #[test]
    fn a_callsign_and_what_is_sent_next_to_it_are_words_of_their_own() {
        for (text, want) in [
            ("SP9ABC5NN", "SP9ABC 5NN"),
            ("K1ABC599", "K1ABC 599"),
            ("K1ABCENN", "K1ABC ENN"),
            // a number belongs to its report
            ("SP9ABC5NN14", "SP9ABC 5NN14"),
            ("SP8K5NNA4", "SP8K 5NNA4"),
            ("TUK1ABC5NN4", "TU K1ABC 5NN4"),
            ("K1ABCK1ABC", "K1ABC K1ABC"),
            ("K1ABC5NN5NN", "K1ABC 5NN 5NN"),
            ("CQTESTK1ABC", "CQ TEST K1ABC"),
            ("DESP9ABCTEST", "DE SP9ABC TEST"),
            ("K1ABCQSLTU", "K1ABC QSL TU"),
            // `=` ends a word
            ("K1ABC5NN=TNX", "K1ABC 5NN=TNX"),
            ("5NN=DESP9ABC=K1ABC5NN14", "5NN=DE SP9ABC=K1ABC 5NN14"),
            // SP9AB with something behind it, but C is nothing
            ("SP9ABCDE", "SP9ABC DE"),
            (
                "CQ K1ABC5NN SP9ABCTU 5NN5NN",
                "CQ K1ABC 5NN SP9ABC TU 5NN5NN",
            ),
        ] {
            assert_eq!(read(&LIST, text, [true, true]), want);
        }
    }

    #[test]
    fn a_word_that_is_not_made_of_such_pieces_stays() {
        for text in [
            "K1ABC",
            // no callsign in it
            "5NN14",
            "CQTEST",
            "TU5NN",
            // something is left over
            "K1ABCX",
            "XK1ABC5NN",
            "K1ABC5NNK",
            "SP7XYZ5NN",
            // a number stands behind a report, at the end, and is no other report
            "K1ABC14",
            "K1ABC5NN14SP9ABC",
            "5NN14K1ABC",
            "K1ABC5NN12345",
            // a dot or two after the report are no number
            "K1ABC5NNE",
            "K1ABC5NNEE",
            // a callsign of the list that looks like two pieces
            "TU5AB",
            // W1A WK1ABC or W1AW K1ABC
            "W1AWK1ABC",
            // other signs than letters and digits
            "K1ABC/P5NN",
            "K1ABC?5NN",
            "K1ABC=5NN",
            "",
        ] {
            assert_eq!(read(&LIST, text, [true, true]), text);
        }
        assert_eq!(read(&[], "K1ABC5NN", [true, true]), "K1ABC5NN");
    }

    #[test]
    fn a_word_that_was_cut_stays_and_so_do_the_spaces_of_the_text() {
        let text = " K1ABC5NN  K1ABC5NN K1ABC5NN ";
        let calls = CallTree::new(LIST);
        let row = |s: &str| -> Vec<u8> {
            let words = s.split(' ').map(|w| tokens(w).unwrap_or_default());
            words.collect::<Vec<_>>().join(&SPACE)
        };
        for (whole, want) in [
            ([true, true], " K1ABC 5NN  K1ABC 5NN K1ABC 5NN "),
            ([false, true], " K1ABC5NN  K1ABC 5NN K1ABC 5NN "),
            ([true, false], " K1ABC 5NN  K1ABC 5NN K1ABC5NN "),
            ([false, false], " K1ABC5NN  K1ABC 5NN K1ABC5NN "),
        ] {
            assert_eq!(divided(&calls, whole, &row(text)), Some(row(want)));
        }
        // one word: both its start and its end count
        for whole in [[true, false], [false, true], [false, false]] {
            assert_eq!(divided(&calls, whole, &row("K1ABC5NN")), None);
            assert_eq!(read(&LIST, "K1ABC5NN", whole), "K1ABC5NN");
        }
        for text in ["", " ", "  "] {
            assert_eq!(divided(&calls, [true, true], &row(text)), None);
        }
    }

    /// The callsigns and words of a conversation.
    fn talk_lists() -> (CallTree, WordTree) {
        let calls = CallTree::new(["SP9XYZ", "K1ABC", "K1AB", "W1AW", "UR5NN", "W5EL", "ON6MAT"]);
        let words = ["DEAR", "DESK", "DELTA", "ON", "AT", "THE", "SP"];
        let words = WordTree::new(words, &cw_lang::CharTable::every_letter(), 0.5);
        (calls, words)
    }

    /// The tokens of a text with the spaces at its ends.
    fn spaced(text: &str) -> Vec<u8> {
        let words = text.split(' ').map(|w| tokens(w).unwrap_or_default());
        words.collect::<Vec<_>>().join(&SPACE)
    }

    #[test]
    fn a_conversation_sets_more_callsigns_free() {
        let (calls, words) = talk_lists();
        let talk = Talk {
            calls: &calls,
            words: &words,
            is_foreign: false,
            call_spaces: true,
            general_calls: false,
        };
        // what today's rule makes of the text, and what a conversation makes of it, when the last word is over and when it is not
        for (text, today, over, open) in [
            // a greeting beside the callsign, and a question mark before it
            ("73DESP9XYZ", "73DESP9XYZ", "73 DE SP9XYZ", "73 DE SP9XYZ"),
            ("SP9XYZ73", "SP9XYZ73", "SP9XYZ 73", "SP9XYZ73"),
            (
                "BK?DESP9XYZ",
                "BK?DESP9XYZ",
                "BK? DE SP9XYZ",
                "BK? DE SP9XYZ",
            ),
            ("BK?SP9XYZ", "BK?SP9XYZ", "BK? SP9XYZ", "BK?SP9XYZ"),
            ("SP9XYZ?", "SP9XYZ?", "SP9XYZ?", "SP9XYZ?"),
            ("DESP9XYZ?", "DESP9XYZ?", "DE SP9XYZ?", "DE SP9XYZ?"),
            ("HW?BK", "HW?BK", "HW?BK", "HW?BK"),
            // the start of a callsign only where the text ends, and only behind a `DE`
            ("73DESP9X", "73DESP9X", "73DESP9X", "73 DE SP9X"),
            ("DEK", "DEK", "DEK", "DE K"),
            // behind a callsign also a `DE`, or the start of the same callsign
            ("SP9XYZDE", "SP9XYZ DE", "SP9XYZ DE", "SP9XYZ DE"),
            ("SP9XYZD", "SP9XYZD", "SP9XYZD", "SP9XYZD"),
            ("SP9XYZSP9", "SP9XYZSP9", "SP9XYZSP9", "SP9XYZ SP9"),
            ("SP9XYZSP", "SP9XYZSP", "SP9XYZSP", "SP9XYZSP"),
            ("W1AWDE", "W1AW DE", "W1AW DE", "W1AWDE"),
            ("DESP9X K", "DESP9X K", "DESP9X K", "DESP9X K"),
            ("73SP9X", "73SP9X", "73SP9X", "73SP9X"),
            ("TNXDESP9X", "TNXDESP9X", "TNXDESP9X", "TNXDESP9X"),
            ("DE", "DE", "DE", "DE"),
            // no callsign of the list, or an ordinary word
            ("DEQ1", "DEQ1", "DEQ1", "DEQ1"),
            ("DES", "DES", "DES", "DES"),
            // the same callsign twice, the first time with a sign that is wrong, lost or added
            (
                "SP9XYSSP9XYZ",
                "SP9XYSSP9XYZ",
                "SP9XYS SP9XYZ",
                "SP9XYSSP9XYZ",
            ),
            ("P9XYZSP9XYZ", "P9XYZSP9XYZ", "P9XYZ SP9XYZ", "P9XYZSP9XYZ"),
            (
                "SP9XYEZSP9XYZ",
                "SP9XYEZSP9XYZ",
                "SP9XYEZ SP9XYZ",
                "SP9XYEZSP9XYZ",
            ),
            (
                "DESP9XYSSP9XYZ",
                "DESP9XYSSP9XYZ",
                "DE SP9XYS SP9XYZ",
                "DESP9XYSSP9XYZ",
            ),
            // two signs wrong, and a callsign too short for it
            (
                "SP9XASSP9XYZ",
                "SP9XASSP9XYZ",
                "SP9XASSP9XYZ",
                "SP9XASSP9XYZ",
            ),
            ("W1AVW1AW", "W1AVW1AW", "W1AVW1AW", "W1AVW1AW"),
        ] {
            let divide = |ends: bool| {
                let old = divided(&calls, [true, ends], &spaced(text));
                let old = old.unwrap_or_else(|| spaced(text));
                (
                    decode(&old),
                    decode(&talk.divided([true, ends], &old).unwrap_or(old.clone())),
                )
            };
            assert_eq!(divide(true).1, over, "{text}");
            assert_eq!(divide(false).1, open, "{text}");
            assert_eq!(divide(true).0, today, "{text}");
        }
        // in another language the start of a callsign has its digit: nobody knows the words that begin with a `DE`
        let foreign = Talk {
            is_foreign: true,
            ..talk
        };
        for (text, english, other) in [
            ("DEK", "DE K", "DEK"),
            ("DESP", "DE SP", "DESP"),
            ("DEUR", "DE UR", "DEUR"),
            ("DESP9", "DE SP9", "DE SP9"),
            ("73DESP9X", "73 DE SP9X", "73 DE SP9X"),
        ] {
            let divide = |talk: Talk| {
                let old = spaced(text);
                decode(&talk.divided([true, false], &old).unwrap_or(old))
            };
            assert_eq!([divide(talk), divide(foreign)], [english, other], "{text}");
        }
        // a word whose start is not known stays, and without ordinary words nobody knows whether a word begins with a `DE`
        assert_eq!(talk.divided([false, true], &spaced("73DESP9XYZ")), None);
        let nothing = WordTree::default();
        let talk = Talk {
            words: &nothing,
            ..talk
        };
        assert_eq!(talk.divided([true, false], &spaced("DESP9X")), None);
        assert!(talk.is_border(&spaced("73"), &spaced("SP9XYZ"), true));
        assert!(!talk.is_border(&spaced("73SP"), &spaced("9XYZ"), true));
    }

    #[test]
    fn a_conversation_divides_a_general_call_that_was_sent_in_one_go() {
        let calls = CallTree::new(["SP9XYZ", "K1ABC", "CQ73ABC", "CQ5NN"]);
        let words = WordTree::default();
        // without the rule for the spaces of a callsign, and with it
        for call_spaces in [false, true] {
            let talk = Talk {
                calls: &calls,
                words: &words,
                is_foreign: false,
                call_spaces,
                general_calls: true,
            };
            // when the word is over, and when it is not
            for (text, over, open) in [
                ("CQCQCQ", "CQ CQ CQ", "CQ CQ CQ"),
                ("CQDE", "CQ DE", "CQ DE"),
                ("CQCQDE", "CQ CQ DE", "CQ CQ DE"),
                ("CQDX", "CQ DX", "CQ DX"),
                ("CQDXDE", "CQ DX DE", "CQ DX DE"),
                ("TESTCQ", "TEST CQ", "TEST CQ"),
                ("73CQ", "73 CQ", "73 CQ"),
                ("CQCQ=CQ", "CQ CQ=CQ", "CQ CQ=CQ"),
                ("K?CQCQ", "K? CQ CQ", "K? CQ CQ"),
                // the end of a part cuts a word
                ("CQCQC", "CQCQC", "CQ CQ C"),
                ("CQTES", "CQTES", "CQ TES"),
                // one word, no `CQ`, or something that is no such word
                ("CQ", "CQ", "CQ"),
                ("CQ?", "CQ?", "CQ?"),
                ("TUDE", "TUDE", "TUDE"),
                ("73DE", "73DE", "73DE"),
                ("CQCQK", "CQCQK", "CQCQK"),
                ("CQWW", "CQWW", "CQWW"),
                ("ACQ", "ACQ", "ACQ"),
                // a callsign of the list stays whole, and so does what may be the start of one
                ("CQ5NN", "CQ5NN", "CQ5NN"),
                ("CQ73", "CQ 73", "CQ73"),
                ("CQCQ7", "CQCQ7", "CQCQ7"),
            ] {
                let divide = |ends: bool| {
                    let old = spaced(text);
                    decode(&talk.divided([true, ends], &old).unwrap_or(old))
                };
                assert_eq!([divide(true), divide(false)], [over, open], "{text}");
            }
            // a word whose start is not known stays
            assert_eq!(talk.divided([false, true], &spaced("CQCQ")), None);
            assert!(talk.is_border(&spaced("CQ"), &spaced("CQDE"), true));
            // a callsign in one go with the call is the matter of the other rules
            let text = spaced("CQCQSP9XYZ");
            let free = talk.divided([true, true], &text).map(|t| decode(&t));
            assert_eq!(free.is_some(), call_spaces);
        }
    }

    #[test]
    fn a_callsign_that_spaces_have_cut_is_whole_again() {
        let (calls, words) = talk_lists();
        let talk = Talk {
            calls: &calls,
            words: &words,
            is_foreign: false,
            call_spaces: true,
            general_calls: false,
        };
        let join = |text: &str, whole: [bool; 2], is_gap: &dyn Fn(usize) -> bool| {
            let mut row = spaced(text);
            for at in talk.cuts(&row, whole, is_gap).into_iter().rev() {
                assert_eq!(row.remove(at), SPACE);
            }
            decode(&row)
        };
        for (text, want) in [
            ("DE SP 9XYZ K", "DE SP9XYZ K"),
            ("SP9X YZ", "SP9XYZ"),
            (" S P 9X YZ ", " SP9XYZ "),
            ("SP 9XYZ SP9 XYZ", "SP9XYZ SP9XYZ"),
            // five words
            ("S P 9 X YZ", "S P 9 X YZ"),
            // a word that is a callsign itself or is sent next to one, and a callsign of four signs
            ("K1AB C", "K1AB C"),
            ("UR 5NN", "UR 5NN"),
            ("K 1ABC", "K 1ABC"),
            ("W1 AW", "W1 AW"),
            // all of them are ordinary words or numbers
            ("ON 6M AT", "ON 6M AT"),
            // another sign beside it
            ("SP 9XYZ?", "SP 9XYZ?"),
            ("", ""),
        ] {
            assert_eq!(join(text, [true, true], &|_| true), want, "{text}");
        }
        let text = "SP 9XYZ SP9 XYZ";
        assert_eq!(join(text, [false, true], &|_| true), "SP 9XYZ SP9XYZ");
        assert_eq!(join(text, [true, false], &|_| true), "SP9XYZ SP9 XYZ");
        // the space of a silence stays
        assert_eq!(join(text, [true, true], &|at| at != 2), "SP 9XYZ SP9XYZ");
    }

    #[test]
    fn a_copy_differs_in_one_sign() {
        let near = |a: &str, b: &str| is_near(a.as_bytes(), b.as_bytes());
        assert!(near("ABC", "ABD") && near("ABC", "AC") && near("BC", "ABC") && near("AB", "ABC"));
        assert!(!near("ABC", "ABC") && !near("ABC", "ACB") && !near("ABC", "A") && !near("", ""));
    }

    #[test]
    fn a_long_word_is_divided_when_there_is_one_way_with_the_fewest_pieces() {
        let calls = CallTree::new(["A1A", "A1A1A", "1A1A1"]);
        let pieces = |n: usize| borders(&calls, &tokens(&"A1".repeat(n)).unwrap());
        let fives: Vec<usize> = (1..20).map(|k| 5 * k).collect();
        assert_eq!(pieces(50), fives);
        // one of three signs among them, in any of many places
        assert!(pieces(49).is_empty());
    }
}
