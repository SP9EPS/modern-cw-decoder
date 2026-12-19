//! How much the runner-up reading of a character is worth (T15.14): at several probability
//! thresholds, how often it would be shown, how often it is the right character when the
//! decoded one is wrong, and how often it would be shown for a character that was right.

use cw_core::decoder::DecodedChar;
use cw_core::token::{BLANK, SPACE};
use serde_json::json;

/// The reference character each hypothesis character is aligned to (`None`: an insertion), by
/// the minimum-edit alignment (insert, delete, substitute: cost 1); among those the one with the
/// most matches (the rule of `calibrate.py::align_correct`), so a swapped pair still credits one
/// of its two characters.
pub fn align_pairs(hyp: &[u8], reference: &[u8]) -> Vec<Option<usize>> {
    let (n, m) = (hyp.len(), reference.len());
    // (cost, -matches), compared as a pair
    let mut d = vec![vec![(0i64, 0i64); m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate().skip(1) {
        row[0] = (i as i64, 0);
    }
    for (j, cell) in d[0].iter_mut().enumerate().skip(1) {
        *cell = (j as i64, 0);
    }
    for i in 1..=n {
        for j in 1..=m {
            let same = hyp[i - 1] == reference[j - 1];
            let (cd, md) = d[i - 1][j - 1];
            let diag = (cd + i64::from(!same), md - i64::from(same));
            let up = (d[i - 1][j].0 + 1, d[i - 1][j].1);
            let left = (d[i][j - 1].0 + 1, d[i][j - 1].1);
            d[i][j] = diag.min(up).min(left);
        }
    }
    let mut pairs = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let same = hyp[i - 1] == reference[j - 1];
        let (cd, md) = d[i - 1][j - 1];
        if d[i][j] == (cd + i64::from(!same), md - i64::from(same)) {
            pairs[i - 1] = Some(j - 1);
            i -= 1;
            j -= 1;
        } else if d[i][j] == (d[i - 1][j].0 + 1, d[i - 1][j].1) {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    pairs
}

/// Thresholds of the runner-up's probability that are measured.
pub const THETAS: [f32; 3] = [0.15, 0.25, 0.35];
/// The runner-up is shown only for a character whose confidence is below this.
pub const MAX_CONF: f32 = 0.9;

/// Counts for one threshold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThetaCounts {
    /// Characters for which the runner-up would be shown.
    pub shown: u64,
    /// Wrong characters (substitutions) for which it would be shown.
    pub wrong_shown: u64,
    /// Of those, runner-ups that are the right character.
    pub wrong_hit: u64,
    /// Right characters for which it would be shown (false alarm).
    pub right_shown: u64,
}

/// Counts over many characters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AltCounts {
    /// Decoded characters, spaces left out.
    pub chars: u64,
    /// Characters aligned to a different reference character (substitutions).
    pub wrong: u64,
    /// Characters aligned to the same reference character.
    pub right: u64,
    /// Per threshold of [`THETAS`].
    pub per: [ThetaCounts; 3],
}

impl AltCounts {
    /// Adds another count.
    pub fn add(&mut self, o: &AltCounts) {
        self.chars += o.chars;
        self.wrong += o.wrong;
        self.right += o.right;
        for (a, b) in self.per.iter_mut().zip(&o.per) {
            a.shown += b.shown;
            a.wrong_shown += b.wrong_shown;
            a.wrong_hit += b.wrong_hit;
            a.right_shown += b.right_shown;
        }
    }
}

/// Counts the runner-ups of one clip: `chars` as decoded, `reference` the true tokens (spaces are
/// ignored on both sides; the alignment is the minimum-edit one of `calibrate`).
pub fn alt_counts(chars: &[DecodedChar], reference: &[u8]) -> AltCounts {
    let hyp: Vec<&DecodedChar> = chars.iter().filter(|c| c.token != SPACE).collect();
    let toks: Vec<u8> = hyp.iter().map(|c| c.token).collect();
    let reference: Vec<u8> = reference.iter().copied().filter(|&t| t != SPACE).collect();
    let pairs = align_pairs(&toks, &reference);
    let mut out = AltCounts {
        chars: hyp.len() as u64,
        ..AltCounts::default()
    };
    for (c, p) in hyp.iter().zip(pairs) {
        let (right, wrong_ref) = match p {
            Some(j) if reference[j] == c.token => (true, None),
            Some(j) => (false, Some(reference[j])),
            None => (false, None),
        };
        if right {
            out.right += 1;
        } else if wrong_ref.is_some() {
            out.wrong += 1;
        }
        for (k, &theta) in THETAS.iter().enumerate() {
            let show = c.alt_token != BLANK && c.alt_prob >= theta && c.confidence < MAX_CONF;
            if !show {
                continue;
            }
            let t = &mut out.per[k];
            t.shown += 1;
            if right {
                t.right_shown += 1;
            } else if let Some(r) = wrong_ref {
                t.wrong_shown += 1;
                t.wrong_hit += u64::from(c.alt_token == r);
            }
        }
    }
    out
}

fn ratio(n: u64, d: u64) -> f64 {
    n as f64 / d.max(1) as f64
}

/// The `alternatives` section of a bench result.
pub fn alt_json(c: &AltCounts, model: &str) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = THETAS
        .iter()
        .zip(&c.per)
        .map(|(theta, t)| {
            json!({
                "alt_prob_min": theta, "shown": t.shown, "shown_share": ratio(t.shown, c.chars),
                "wrong_shown": t.wrong_shown, "wrong_hit": t.wrong_hit,
                // how often a shown runner-up is the right character, among the wrong characters
                // it is shown for
                "accuracy_of_shown": ratio(t.wrong_hit, t.wrong_shown),
                // of all wrong characters: how many get the right runner-up shown
                "errors_fixed_share": ratio(t.wrong_hit, c.wrong),
                "right_shown": t.right_shown, "false_alarm_share": ratio(t.right_shown, c.right),
            })
        })
        .collect();
    json!({
        "model": model, "max_conf": MAX_CONF, "chars": c.chars, "wrong": c.wrong, "right": c.right,
        "thresholds": rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn ch(text: &str, conf: f32, alt: &str, alt_prob: f32) -> DecodedChar {
        let mut c = DecodedChar::new(encode(text).unwrap()[0], 0.0, conf);
        if !alt.is_empty() {
            c.alt_token = encode(alt).unwrap()[0];
            c.alt_prob = alt_prob;
        }
        c
    }

    fn toks(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    #[test]
    fn a_wrong_character_whose_runner_up_is_right_counts_as_a_hit() {
        // reference "B", decoded "8" with the runner-up "B"
        let c = alt_counts(&[ch("8", 0.6, "B", 0.3)], &toks("B"));
        assert_eq!((c.chars, c.wrong, c.right), (1, 1, 0));
        // 0.15 and 0.25 show it, 0.35 does not
        assert_eq!(c.per[0].wrong_shown, 1);
        assert_eq!(c.per[0].wrong_hit, 1);
        assert_eq!(c.per[1].wrong_hit, 1);
        assert_eq!(c.per[2].shown, 0);
    }

    #[test]
    fn a_right_character_with_a_shown_runner_up_is_a_false_alarm() {
        let c = alt_counts(&[ch("B", 0.6, "8", 0.3)], &toks("B"));
        assert_eq!((c.right, c.wrong), (1, 0));
        assert_eq!(c.per[1].right_shown, 1);
        assert_eq!(c.per[1].wrong_shown, 0);
    }

    #[test]
    fn confident_characters_and_missing_runner_ups_are_never_shown() {
        let c = alt_counts(
            &[ch("B", 0.95, "8", 0.4), ch("C", 0.5, "", 0.0)],
            &toks("BC"),
        );
        assert!(c.per.iter().all(|t| t.shown == 0));
        assert_eq!(c.chars, 2);
    }

    #[test]
    fn spaces_are_ignored_on_both_sides_and_insertions_are_not_substitutions() {
        let mut hyp = vec![ch("A", 0.6, "B", 0.2)];
        hyp.push(DecodedChar::new(SPACE, 0.0, 1.0));
        hyp.push(ch("E", 0.6, "T", 0.2)); // not in the reference: an insertion
        let c = alt_counts(&hyp, &toks("A"));
        assert_eq!((c.chars, c.right, c.wrong), (2, 1, 0));
        assert_eq!(c.per[0].shown, 2);
        assert_eq!(c.per[0].right_shown, 1);
        assert_eq!(
            c.per[0].wrong_shown, 0,
            "an insertion is neither right nor a substitution"
        );
    }

    #[test]
    fn counts_add_up_and_the_json_has_the_ratios() {
        let a = alt_counts(&[ch("8", 0.6, "B", 0.3)], &toks("B"));
        let b = alt_counts(
            &[ch("B", 0.6, "8", 0.3), ch("C", 0.99, "", 0.0)],
            &toks("BC"),
        );
        let mut s = AltCounts::default();
        s.add(&a);
        s.add(&b);
        assert_eq!((s.chars, s.wrong, s.right), (3, 1, 2));
        let j = alt_json(&s, "m");
        let t = &j["thresholds"][1];
        assert_eq!(t["shown"], 2);
        assert!((t["accuracy_of_shown"].as_f64().unwrap() - 1.0).abs() < 1e-12);
        assert!((t["false_alarm_share"].as_f64().unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(j["model"], "m");
    }
}
