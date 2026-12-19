//! "Where it comes from" in the Learn area (M49, T49.13): for a callsign of the text the learner has already copied, the country, the CQ zone and the split
//! into prefix and suffix (`cty.dat`). A callsign gets this only when the text is sure (no character drawn as `?`) and the same callsign was read at least twice
//! ([`MIN_SEEN`]): a single reading of a callsign is the first place a decoder is wrong.
//!
//! The optional hint ([`Policy::hint`]) names the country of a callsign that is still hidden by the mask, so that the learner knows which country to listen for
//! before the letters appear. It shows the country only, never a letter; it is off by default because it tells a little about hidden text.

use crate::cty::CtyTable;
use crate::glossary::term_of;
use crate::reveal::{LearnItem, LearnRow};
use serde::Serialize;

/// A callsign must have been read this many times in the rows shown before the learner is told where it is from.
pub const MIN_SEEN: usize = 2;
/// The most callsigns that get a line under one row.
pub const MAX_PER_ROW: usize = 2;

/// How the caller treats a doubtful character and the hint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// Characters with a confidence below this are drawn as `?` by the caller (`None`: never), so a callsign that has one is not sure.
    pub unreadable_below: Option<f32>,
    /// Name the country of a callsign that is still hidden (a closed word only).
    pub hint: bool,
}

/// Where one callsign of a row is from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Origin {
    /// Index of the first item of the callsign in the row.
    pub from: usize,
    /// Index after the last item.
    pub to: usize,
    /// The callsign (empty for a hint: the letters are still hidden).
    pub call: String,
    /// The country of `cty.dat` (English name of the file).
    pub country: String,
    /// The CQ zone of the callsign.
    pub cq_zone: u8,
    /// The prefix, through the digit of the call area (`SP9`).
    pub prefix: String,
    /// The suffix after the digit (`ABC`).
    pub suffix: String,
    /// This is the hint: the callsign is hidden, only the country is to be shown.
    pub hint: bool,
}

/// The prefix and the suffix of a callsign: the prefix runs through the last digit, the suffix is 1 to 4 letters after it. `None` when the text does not
/// have the shape of a callsign (a prefix of at least two characters with a letter, a suffix), has a `/` (portable) or is a term such as `5NN`.
pub fn split_call(word: &str) -> Option<(&str, &str)> {
    if word.contains('/')
        || !word
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        || term_of(word).is_some()
    {
        return None;
    }
    let d = word.rfind(|c: char| c.is_ascii_digit())?;
    let (prefix, suffix) = word.split_at(d + 1);
    let ok = prefix.len() >= 2
        && prefix.chars().any(|c| c.is_ascii_uppercase())
        && (1..=4).contains(&suffix.len())
        && suffix.chars().all(|c| c.is_ascii_uppercase());
    ok.then_some((prefix, suffix))
}

struct Word {
    row: usize,
    from: usize,
    to: usize,
    text: String,
    all_revealed: bool,
    sure: bool,
    closed: bool,
}

fn words(rows: &[LearnRow], policy: Policy) -> Vec<Word> {
    let mut out = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let items: &[LearnItem] = &row.raw;
        let mut i = 0;
        while i < items.len() {
            if items[i].text == " " {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < items.len() && items[j].text != " " {
                j += 1;
            }
            let part = &items[i..j];
            out.push(Word {
                row: r,
                from: i,
                to: j,
                text: part.iter().map(|it| it.text.as_str()).collect(),
                all_revealed: part.iter().all(|it| it.revealed),
                sure: part
                    .iter()
                    .all(|it| policy.unreadable_below.is_none_or(|u| it.confidence >= u)),
                closed: j < items.len(),
            });
            i = j;
        }
    }
    out
}

/// The callsigns of `rows` that have a line under them, one list per row (the same length as `rows`): a callsign with a country in `cty`, no doubtful
/// character and at least [`MIN_SEEN`] readings among the rows (hidden readings count only with the hint on). A callsign that is fully revealed has the
/// whole line; one that is not, only with the hint and only when its word is closed, has the country alone (`hint: true`, no letters).
pub fn origins(rows: &[LearnRow], cty: &CtyTable, policy: Policy) -> Vec<Vec<Origin>> {
    let ws = words(rows, policy);
    let mut out: Vec<Vec<Origin>> = vec![Vec::new(); rows.len()];
    for w in &ws {
        let Some((prefix, suffix)) = split_call(&w.text) else {
            continue;
        };
        if !w.sure || (!w.all_revealed && !(policy.hint && w.closed)) {
            continue;
        }
        let seen = ws
            .iter()
            .filter(|x| x.text == w.text && x.sure && (x.all_revealed || policy.hint))
            .count();
        if seen < MIN_SEEN {
            continue;
        }
        let Some(m) = cty.lookup(&w.text) else {
            continue;
        };
        let row = &mut out[w.row];
        // one line per callsign and row: the first reading
        if row.len() >= MAX_PER_ROW || row.iter().any(|o| o.call == w.text && !o.hint) {
            continue;
        }
        let hint = !w.all_revealed;
        if hint && row.iter().any(|o| o.hint && o.country == m.entity.name) {
            continue;
        }
        row.push(Origin {
            from: w.from,
            to: w.to,
            call: if hint { String::new() } else { w.text.clone() },
            country: m.entity.name.clone(),
            cq_zone: m.cq_zone,
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
            hint,
        });
    }
    // "Where from" names the sender first (T56.6): the callsign after `DE` goes before the one that is called (`DL1ABC DE G3XYZ`)
    for (r, list) in out.iter_mut().enumerate() {
        let senders: Vec<usize> = ws
            .windows(2)
            .filter(|p| p[0].row == r && p[1].row == r && p[0].text == "DE")
            .map(|p| p[1].from)
            .collect();
        list.sort_by_key(|o| !senders.contains(&o.from));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTY: &str = "Poland:                   15:  28:  EU:   52.28:   -18.67:    -1.0:  SP:\r\n    3Z,HF,SN,SO,SP,SQ,SR;\r\nFed. Rep. of Germany:     14:  28:  EU:   51.00:   -10.00:    -1.0:  DL:\r\n    DA,DB,DC,DD,DE,DF,DG,DH,DI,DJ,DK,DL,DM,DN,DO,DP,DQ,DR;\r\nNigeria:                  35:  46:  AF:    9.00:    -8.00:    -1.0:  5N:\r\n    5N,5O;\r\n";

    #[test]
    fn the_sender_after_de_comes_before_the_station_called() {
        let cty = CtyTable::parse(CTY).unwrap();
        let rows = vec![
            row("SP9XYZ DE DL1ABC K", 99, 1.0),
            row("SP9XYZ DE DL1ABC", 99, 1.0),
        ];
        let o = origins(
            &rows,
            &cty,
            Policy {
                unreadable_below: None,
                hint: false,
            },
        );
        assert_eq!(
            o[0].iter().map(|x| x.call.as_str()).collect::<Vec<_>>(),
            ["DL1ABC", "SP9XYZ"]
        );
    }

    fn row(text: &str, revealed_upto: usize, conf: f32) -> LearnRow {
        LearnRow {
            t_start: 0.0,
            raw: text
                .chars()
                .enumerate()
                .map(|(i, c)| LearnItem {
                    text: c.to_string(),
                    confidence: conf,
                    alt: None,
                    revealed: i < revealed_upto,
                })
                .collect(),
        }
    }

    fn policy(hint: bool) -> Policy {
        Policy {
            unreadable_below: Some(0.3),
            hint,
        }
    }

    #[test]
    fn a_callsign_splits_into_prefix_and_suffix_and_a_report_is_none() {
        assert_eq!(split_call("SP9ABC"), Some(("SP9", "ABC")));
        assert_eq!(split_call("9A1AA"), Some(("9A1", "AA")));
        assert_eq!(split_call("K1A"), Some(("K1", "A")));
        assert_eq!(split_call("5NN"), None, "a term, not a callsign");
        assert_eq!(split_call("599"), None);
        assert_eq!(split_call("SP9ABC/P"), None, "portable: no country is said");
        assert_eq!(split_call("TEST"), None);
        assert_eq!(split_call("RST599"), None);
    }

    #[test]
    fn a_revealed_callsign_seen_twice_has_country_zone_prefix_and_suffix() {
        let cty = CtyTable::parse(CTY).unwrap();
        let t = "CQ DE SP9ABC SP9ABC K";
        let rows = [row(t, t.len(), 0.9)];
        let o = origins(&rows, &cty, policy(false));
        assert_eq!(o[0].len(), 1, "one line for the callsign, not two");
        let x = &o[0][0];
        assert_eq!((x.call.as_str(), x.country.as_str()), ("SP9ABC", "Poland"));
        assert_eq!(
            (x.cq_zone, x.prefix.as_str(), x.suffix.as_str()),
            (15, "SP9", "ABC")
        );
        assert!(!x.hint);
        assert_eq!((x.from, x.to), (6, 12), "the first reading");
    }

    #[test]
    fn one_reading_a_doubtful_letter_and_an_unknown_country_give_nothing() {
        let cty = CtyTable::parse(CTY).unwrap();
        // seen once
        let t = "CQ DE SP9ABC K";
        assert!(origins(&[row(t, t.len(), 0.9)], &cty, policy(false))[0].is_empty());
        // seen twice, but one letter is drawn as ?
        let t = "SP9ABC SP9ABC";
        let mut r = row(t, t.len(), 0.9);
        r.raw[3].confidence = 0.1;
        let o = origins(&[r], &cty, policy(false));
        // the second reading is sure, the first is not: one sure reading is not enough
        assert!(o[0].is_empty(), "{o:?}");
        // a callsign the file does not know
        let t = "QQ9ABC QQ9ABC";
        assert!(origins(&[row(t, t.len(), 0.9)], &cty, policy(false))[0].is_empty());
        // the report 5NN is not Nigeria
        let t = "5NN 5NN 5NN";
        assert!(origins(&[row(t, t.len(), 0.9)], &cty, policy(true))[0].is_empty());
    }

    #[test]
    fn readings_in_other_rows_count_and_a_hidden_callsign_gets_the_country_only_with_the_hint() {
        let cty = CtyTable::parse(CTY).unwrap();
        let a = "CQ DE DL1XYZ K";
        let b = "DL1XYZ DE SP9ABC SP9ABC";
        let rows = [row(a, a.len(), 0.9), row(b, 0, 0.9)];
        // without the hint the hidden row has nothing, and the revealed reading is alone
        let o = origins(&rows, &cty, policy(false));
        assert!(o[0].is_empty() && o[1].is_empty(), "{o:?}");
        // with the hint the hidden readings count and the country is named without the letters
        let o = origins(&rows, &cty, policy(true));
        // DL1XYZ is read twice (once revealed, once hidden): the revealed reading has its line
        assert_eq!(o[0].len(), 1);
        assert_eq!(o[0][0].call, "DL1XYZ");
        let h = &o[1];
        assert_eq!(h.len(), 2);
        assert!(h.iter().all(|x| x.hint && x.call.is_empty()));
        // the sender (after `DE`, SP9ABC) first, the station called after it (T56.6)
        assert_eq!(h[0].country, "Poland");
        assert_eq!(h[1].country, "Fed. Rep. of Germany");
    }

    #[test]
    fn a_word_that_is_still_being_sent_is_not_a_hint() {
        let cty = CtyTable::parse(CTY).unwrap();
        // the same callsign twice, the second still open at the end of the row
        let t = "SP9ABC SP9ABC";
        let rows = [row(t, 0, 0.9)];
        let o = origins(&rows, &cty, policy(true));
        assert_eq!(o[0].len(), 1, "only the closed word has the hint");
        assert_eq!(o[0][0].from, 0);
    }
}
