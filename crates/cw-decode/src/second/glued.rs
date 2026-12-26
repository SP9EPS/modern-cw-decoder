//! Words that were written without a space between them (SPEC §35, "Słowa sklejone"): many operators send a callsign and the report in one
//! go, "SP9ABC5NN14". Nobody finds the callsign in such a word, neither the eye nor a list of stations.

use super::calls::{CallTree, OUT};
use super::SecondChar;
use cw_core::token::{decode, SPACE};

/// The words that are sent next to a callsign.
const WORDS: [&str; 8] = ["CQ", "TEST", "TU", "DE", "QSL", "5NN", "ENN", "599"];
/// Those of them that are a report.
const REPORTS: [&str; 3] = ["5NN", "ENN", "599"];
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

/// Whether the word that `before` and `after` make together is divided between them.
pub(super) fn is_border(calls: &CallTree, before: &[u8], after: &[u8]) -> bool {
    borders(calls, &[before, after].concat()).contains(&before.len())
}

/// Whether a word is whole: the word `k` of `n`, when the first one `begins` and the last one `ends` in the text.
fn is_whole(k: usize, n: usize, [begins, ends]: [bool; 2]) -> bool {
    (k > 0 || begins) && (k + 1 < n || ends)
}

/// Divides the words of decoded characters. `whole` = whether the first word begins in them, and whether the last one ends in them: a word
/// that was cut stays as it is.
pub(super) fn divide(calls: &CallTree, whole: [bool; 2], chars: &mut [SecondChar]) {
    let n = chars.chunk_by(|_, c| !c.starts_word).count();
    for (k, word) in chars.chunk_by_mut(|_, c| !c.starts_word).enumerate() {
        if !is_whole(k, n, whole) {
            continue;
        }
        let tokens: Vec<u8> = word.iter().map(|c| c.token).collect();
        for at in borders(calls, &tokens) {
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
        if is_whole(k, n, whole) {
            for at in borders(calls, word) {
                out.extend_from_slice(&word[from..at]);
                out.push(SPACE);
                from = at;
            }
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
