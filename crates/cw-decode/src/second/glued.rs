//! Words that were written without a space between them (SPEC §35, "Słowa sklejone"): many operators send a callsign and the report in one
//! go, "SP9ABC5NN14". Nobody finds the callsign in such a word, neither the eye nor a list of stations.

use super::breaks::BREAK;
use super::calls::{CallTree, OUT};
use super::SecondChar;
use cw_core::token::{decode, SPACE};

/// The words that are sent next to a callsign.
const WORDS: [&str; 8] = ["CQ", "TEST", "TU", "DE", "QSL", "5NN", "ENN", "599"];
/// Those of them that are a report.
const REPORTS: [&str; 3] = ["5NN", "ENN", "599"];
/// Words that follow a callsign and are no end of one.
const BESIDE: [&str; 10] = [
    "CQ", "TEST", "TU", "DE", "QSL", "5NN", "ENN", "599", "R", "K",
];
/// The most signs of a number after a report.
const NUMBER: usize = 4;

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
    // one letter or digit for each token
    let text = decode(word);
    let is_plain = text.len() == word.len() && text.bytes().all(|b| b.is_ascii_alphanumeric());
    if calls.is_empty() || !is_plain {
        return Vec::new();
    }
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
            if !is_call && !is_last && !WORDS.contains(&piece) {
                continue;
            }
            let more = Pieces {
                count: before.count + 1,
                has_call: before.has_call || is_call,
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
        for at in borders_between(calls, word, is_whole(k, n, whole)) {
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
