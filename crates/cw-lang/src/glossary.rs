//! The glossary of the Learn area (M49, T49.7): the abbreviations of CW and amateur radio the learner may point at in the text that is already
//! revealed (Q codes, prosigns, reports, usual phrases). This module knows which words of a row have an explanation ([`spans`]) and reads
//! an explanation from a language's table ([`describe`]); the descriptions themselves are the `glossary` text of each language (the program's
//! `strings/<lang>.rs`, the page's `strings.js`), one line `TERM|text` per [`TERMS`] entry, so they are translated like every other text.
//!
//! Nothing here reveals a letter: only a piece of text of which every character is revealed can have a term, and a piece that has a doubtful
//! character shown as `?` (the caller's choice, see [`Policy`]) has none.

use crate::reveal::LearnItem;
use serde::Serialize;

/// The terms that have an explanation, upper case; a prosign is written without the angle brackets (`AR` for `<AR>`). The `glossary` text of every
/// language has exactly one line for each (the tests of `cw-app` and of the page check it).
pub const TERMS: &[&str] = &[
    // prosigns and procedure signs
    "AR", "SK", "BT", "KN", "CT", "AS", "BK", // Q codes
    "QRG", "QRL", "QRM", "QRN", "QRO", "QRP", "QRQ", "QRS", "QRT", "QRV", "QRX", "QRZ", "QSB",
    "QSK", "QSL", "QSO", "QSY", "QTH", // calls and usual phrases
    "CQ", "DE", "K", "R", "TU", "TNX", "TKS", "FB", "OM", "YL", "XYL", "HI", "HR", "UR", "ES",
    "WX", "PWR", "RIG", "ANT", "AGN", "PSE", "RPT", "CFM", "NR", "SRI", "OP", "CUL", "GM", "GA",
    "GE", "GN", "GL", "DX", "TEST", "HW", // reports and closing numbers
    "RST", "5NN", "599", "73", "88",
];

/// How the caller treats a doubtful character: the learner sees `?` in its place, so a piece that has one gets no explanation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// Characters with a confidence below this are drawn as `?` (`None`: never).
    pub unreadable_below: Option<f32>,
}

/// A piece of a row that has an explanation: the items `from..to` (indices in the row) are the term `term`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TermSpan {
    /// Index of the first item.
    pub from: usize,
    /// Index after the last item.
    pub to: usize,
    /// The term, one of [`TERMS`].
    pub term: &'static str,
}

fn is_space(it: &LearnItem) -> bool {
    it.text == " "
}

fn is_prosign(it: &LearnItem) -> bool {
    it.text.len() > 1 && it.text.starts_with('<') && it.text.ends_with('>')
}

/// A report in the shape of RST (readability 3 to 5, strength 1 to 9 or `N`, tone 9 or `N`), as sent in a contact: `579`, `5N9`, `449`.
fn looks_like_report(word: &str) -> bool {
    let b = word.as_bytes();
    b.len() == 3
        && (b'3'..=b'5').contains(&b[0])
        && (b[1] == b'N' || (b'1'..=b'9').contains(&b[1]))
        && (b[2] == b'N' || b[2] == b'9')
}

/// The term a piece of text is, if any: an entry of [`TERMS`] as it is, or any report in the shape of RST.
pub fn term_of(word: &str) -> Option<&'static str> {
    if let Some(t) = TERMS.iter().find(|t| **t == word) {
        return Some(t);
    }
    looks_like_report(word).then_some("RST")
}

/// The pieces of `items` (one row) that have an explanation. A piece is a run of items between spaces (a prosign item is a piece of its own, a
/// question mark, full stop, comma or `=` at the end is not part of the word). It counts only when every item of it is revealed and none is
/// drawn as `?` under `policy`.
pub fn spans(items: &[LearnItem], policy: Policy) -> Vec<TermSpan> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        if is_space(&items[i]) {
            i += 1;
            continue;
        }
        // the run up to the next space
        let mut j = i;
        while j < items.len() && !is_space(&items[j]) {
            j += 1;
        }
        // cut it at the prosigns
        let mut a = i;
        for k in i..=j {
            let at_prosign = k < j && is_prosign(&items[k]);
            if k == j || at_prosign {
                if k > a {
                    piece(items, a, k, policy, &mut out);
                }
                if at_prosign {
                    piece(items, k, k + 1, policy, &mut out);
                    a = k + 1;
                }
            }
        }
        i = j;
    }
    out
}

fn piece(items: &[LearnItem], from: usize, mut to: usize, policy: Policy, out: &mut Vec<TermSpan>) {
    // trailing punctuation of the sentence is not part of the word
    while to > from && matches!(items[to - 1].text.as_str(), "?" | "." | "," | "=") {
        to -= 1;
    }
    if to == from {
        return;
    }
    let shown = &items[from..to];
    let unreadable = |it: &LearnItem| policy.unreadable_below.is_some_and(|m| it.confidence < m);
    if shown.iter().any(|it| !it.revealed || unreadable(it)) {
        return;
    }
    let word: String = if shown.len() == 1 && is_prosign(&shown[0]) {
        shown[0]
            .text
            .trim_matches(|c| c == '<' || c == '>')
            .to_string()
    } else if shown.iter().any(is_prosign) {
        return;
    } else {
        shown.iter().map(|it| it.text.as_str()).collect()
    };
    if let Some(term) = term_of(&word) {
        out.push(TermSpan { from, to, term });
    }
}

/// The explanation of `term` in `table` (the `glossary` text of a language: lines `TERM|text`), or `None` when the table has no line for it.
pub fn describe<'a>(table: &'a str, term: &str) -> Option<&'a str> {
    table.lines().find_map(|l| {
        let (t, text) = l.split_once('|')?;
        (t.trim() == term).then_some(text.trim())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Policy = Policy {
        unreadable_below: Some(0.3),
    };

    fn row(text: &str, shown: usize) -> Vec<LearnItem> {
        // `<..>` is one item, as the decoder gives a prosign
        let mut out = Vec::new();
        let mut it = text.chars().peekable();
        while let Some(c) = it.next() {
            let t = if c == '<' {
                let mut s = String::from("<");
                for d in it.by_ref() {
                    s.push(d);
                    if d == '>' {
                        break;
                    }
                }
                s
            } else {
                c.to_string()
            };
            out.push(LearnItem {
                text: t,
                confidence: 0.9,
                alt: None,
                revealed: out.len() < shown,
            });
        }
        out
    }

    fn terms(text: &str, shown: usize) -> Vec<(usize, usize, &'static str)> {
        spans(&row(text, shown), P)
            .into_iter()
            .map(|s| (s.from, s.to, s.term))
            .collect()
    }

    #[test]
    fn q_codes_phrases_prosigns_and_reports_are_found_in_a_revealed_row() {
        assert_eq!(
            terms("CQ DE SP9ABC QTH KRAKOW 5NN TNX 73 <SK>", 100),
            vec![
                (0, 2, "CQ"),
                (3, 5, "DE"),
                (13, 16, "QTH"),
                (24, 27, "5NN"),
                (28, 31, "TNX"),
                (32, 34, "73"),
                (35, 36, "SK"),
            ]
        );
        // a callsign, a name and an unknown word get nothing; a report in the shape of RST is an RST
        assert_eq!(terms("SP9ABC JAN HELLO", 100), vec![]);
        assert_eq!(
            terms("579 5N9 123 599", 100)
                .iter()
                .map(|t| t.2)
                .collect::<Vec<_>>(),
            vec!["RST", "RST", "599"]
        );
        // the question mark of a sentence is not part of the word; a word of one letter counts
        assert_eq!(terms("QRZ? K", 100), vec![(0, 3, "QRZ"), (5, 6, "K")]);
        // a prosign inside a word is cut out; a prosign that is not a term (<ERR>) has no explanation
        assert_eq!(terms("73<AR> <ERR>", 100), vec![(0, 2, "73"), (2, 3, "AR")]);
    }

    #[test]
    fn nothing_is_explained_before_it_is_revealed() {
        // "QTH" is hidden but for its first two letters: no term, and the word before it is complete
        assert_eq!(terms("CQ QTH", 5), vec![(0, 2, "CQ")]);
        assert_eq!(terms("CQ QTH", 6), vec![(0, 2, "CQ"), (3, 6, "QTH")]);
        assert!(terms("QTH", 0).is_empty());
    }

    #[test]
    fn a_word_with_a_character_drawn_as_a_question_mark_has_no_term() {
        let mut items = row("QTH", 3);
        items[1].confidence = 0.1;
        assert!(spans(&items, P).is_empty());
        // with the marking off the doubtful letter is shown as it is
        assert_eq!(
            spans(
                &items,
                Policy {
                    unreadable_below: None
                }
            )
            .len(),
            1
        );
    }

    #[test]
    fn the_description_is_the_line_of_the_term() {
        let table = "AR|end of message\nQTH|location\n5NN|report 599";
        assert_eq!(describe(table, "QTH"), Some("location"));
        assert_eq!(describe(table, "5NN"), Some("report 599"));
        assert_eq!(describe(table, "QRZ"), None);
    }

    #[test]
    fn the_terms_are_unique_upper_case_and_free_of_the_separator() {
        let mut seen = std::collections::BTreeSet::new();
        for t in TERMS {
            assert!(seen.insert(*t), "{t} twice");
            assert!(
                !t.contains('|')
                    && t.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            );
            assert_eq!(term_of(t), Some(*t), "{t} must be found as itself");
        }
    }
}
