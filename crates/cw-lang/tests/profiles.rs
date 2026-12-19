#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Acceptance tests of the profiles (M10, T10.2/T10.3) through the real beam search, with made-up
//! log-probabilities: a character the model is unsure of, and the question what the context makes
//! of it.

use cw_core::consts::VOCAB;
use cw_core::token::{decode, encode, SPACE};
use cw_lang::beam::{beam_search, NullScorer, Scorer};
use cw_lang::{ContextProfile, ExchangeFormat};

fn t(s: &str) -> u8 {
    encode(s).unwrap()[0]
}

/// One frame of log-probabilities: the listed tokens, the rest to blank.
fn row(p: &[(u8, f64)]) -> Vec<f32> {
    let mut r = vec![-30.0f32; VOCAB];
    let rest: f64 = 1.0 - p.iter().map(|x| x.1).sum::<f64>();
    r[0] = rest.max(1e-6).ln() as f32;
    for &(tok, v) in p {
        r[usize::from(tok)] = v.ln() as f32;
    }
    r
}

/// A text where every slot is `[(token, probability)]`: two frames of it, then a blank frame.
fn frames(slots: &[Vec<(u8, f64)>]) -> Vec<f32> {
    let mut out = Vec::new();
    for s in slots {
        out.extend(row(s));
        out.extend(row(s));
        out.extend(row(&[]));
    }
    out.extend(row(&[]));
    out
}

/// Like `frames` with one frame per character: the acoustic cost of a wrong reading is then
/// exactly `ln(p_right / p_wrong)` per character, which is what the 2.8-nat arithmetic of the
/// DX threshold test relies on.
fn frames1(slots: &[Vec<(u8, f64)>]) -> Vec<f32> {
    let mut out = Vec::new();
    for s in slots {
        out.extend(row(s));
        out.extend(row(&[]));
    }
    out.extend(row(&[]));
    out
}

fn best1(slots: &[Vec<(u8, f64)>], scorer: &dyn Scorer) -> String {
    let h = beam_search(&frames1(slots), 16, 3, scorer);
    decode(&h[0].tokens).trim().to_string()
}

fn sure(s: &str) -> Vec<Vec<(u8, f64)>> {
    s.chars()
        .map(|c| {
            if c == ' ' {
                vec![(SPACE, 0.98)]
            } else {
                vec![(t(&c.to_string()), 0.98)]
            }
        })
        .collect()
}

/// `s` with the character at `at` replaced by a choice of two.
fn unsure(s: &str, at: usize, a: (&str, f64), b: (&str, f64)) -> Vec<Vec<(u8, f64)>> {
    let mut v = sure(s);
    v[at] = vec![(t(a.0), a.1 * 0.98), (t(b.0), b.1 * 0.98)];
    v
}

fn best(slots: &[Vec<(u8, f64)>], scorer: &dyn Scorer) -> String {
    let h = beam_search(&frames(slots), 16, 3, scorer);
    decode(&h[0].tokens).trim().to_string()
}

fn profile_best(p: &ContextProfile, slots: &[Vec<(u8, f64)>]) -> String {
    let parts = p.extra_scorers();
    struct Sum(Vec<Box<dyn Scorer>>);
    impl Scorer for Sum {
        fn extend(&self, prefix: &[u8], next: u8) -> f32 {
            self.0.iter().map(|s| s.extend(prefix, next)).sum()
        }
        fn finish(&self, prefix: &[u8]) -> f32 {
            self.0.iter().map(|s| s.finish(prefix)).sum()
        }
    }
    best(slots, &Sum(parts))
}

fn zone() -> ContextProfile {
    ContextProfile::Contest {
        exchange: ExchangeFormat::RstZone,
    }
}

#[test]
fn zone_field_unsure_between_15_and_1h_is_read_as_15_only_with_the_contest_profile() {
    // "5NN 1?" where the second character is H (55%) or 5 (45%)
    let slots = unsure("TU 5NN 1H", 8, ("H", 0.55), ("5", 0.45));
    assert_eq!(best(&slots, &NullScorer), "TU 5NN 1H");
    assert_eq!(profile_best(&ContextProfile::General, &slots), "TU 5NN 1H");
    assert_eq!(profile_best(&zone(), &slots), "TU 5NN 15");
}

#[test]
fn typical_acoustic_confusions_in_the_field_are_settled_by_the_format() {
    // 5 / H, 5 / S (not cut numbers), and a 4 / S in "4S" vs "45"
    for (text, at, wrong, right, want) in [
        ("5NN 1H", 5usize, "H", "5", "5NN 15"),
        ("5NN 1S", 5, "S", "5", "5NN 15"),
        ("5NN 2S", 5, "S", "5", "5NN 25"),
    ] {
        let slots = unsure(text, at, (wrong, 0.55), (right, 0.45));
        assert_eq!(profile_best(&zone(), &slots), want, "{text}");
    }
    // serial numbers: 001 / 00S -> the digit
    let slots = unsure("5NN 00S", 6, ("S", 0.55), ("5", 0.45));
    let serial = ContextProfile::Contest {
        exchange: ExchangeFormat::RstSerial,
    };
    assert_eq!(profile_best(&serial, &slots), "5NN 005");
}

#[test]
fn a_sure_h_is_not_overridden_by_the_format() {
    let slots = unsure("TU 5NN 1H", 8, ("H", 0.99), ("5", 0.01));
    assert_eq!(profile_best(&zone(), &slots), "TU 5NN 1H");
}

#[test]
fn a_field_that_does_not_fit_gets_no_help_and_no_penalty() {
    // zone 41 and 00 are not zones: nothing is rewarded, the reading stays what the model heard
    for text in ["TU 5NN 41", "TU 5NN 00"] {
        let slots = sure(text);
        assert_eq!(profile_best(&zone(), &slots), text);
        assert_eq!(profile_best(&ContextProfile::General, &slots), text);
    }
    // a wrong profile does not change plain text
    let plain = sure("FB OM TNX FER CALL");
    assert_eq!(profile_best(&zone(), &plain), "FB OM TNX FER CALL");
}

fn dx(call: &str) -> ContextProfile {
    ContextProfile::Dx {
        dx_call: Some(call.to_string()),
    }
}

#[test]
fn the_expedition_callsign_wins_an_uncertain_character_but_not_a_sure_other_call() {
    // 3Y?J with 0 (45%) or T (55%): the profile reads 3Y0J, the plain decoder 3YTJ
    let slots = unsure("CQ 3YTJ", 5, ("T", 0.55), ("0", 0.45));
    assert_eq!(best(&slots, &NullScorer), "CQ 3YTJ");
    assert_eq!(profile_best(&dx("3Y0J"), &slots), "CQ 3Y0J");
    assert_eq!(profile_best(&ContextProfile::General, &slots), "CQ 3YTJ");
    // another callsign sent clearly is not turned into the expedition's
    let other = sure("CQ 3Y9J");
    assert_eq!(profile_best(&dx("3Y0J"), &other), "CQ 3Y9J");
    // without a callsign the profile still works (phrases only) and changes nothing here
    let nocall = ContextProfile::Dx { dx_call: None };
    assert_eq!(profile_best(&nocall, &slots), "CQ 3YTJ");
}

/// Two characters away from the expedition's callsign at 80% each (the threshold test of T10.3):
/// the acoustic cost of the change is 2 x ln 4 = 2.77 nat, below the 3.0 the revision guard
/// allows, so only the bonus keeps the text as heard. One frame per character: the cost is then
/// really 2.77 (two frames would make it twice as large and the test would prove nothing).
fn two_chars_away() -> Vec<Vec<(u8, f64)>> {
    let mut two = sure("CQ 3YTK");
    two[5] = vec![(t("T"), 0.8 * 0.98), (t("0"), 0.2 * 0.98)];
    two[6] = vec![(t("K"), 0.8 * 0.98), (t("J"), 0.2 * 0.98)];
    two
}

fn sum_of(parts: Vec<Box<dyn Scorer>>) -> impl Scorer {
    struct Sum(Vec<Box<dyn Scorer>>);
    impl Scorer for Sum {
        fn extend(&self, prefix: &[u8], next: u8) -> f32 {
            self.0.iter().map(|s| s.extend(prefix, next)).sum()
        }
        fn finish(&self, prefix: &[u8]) -> f32 {
            self.0.iter().map(|s| s.finish(prefix)).sum()
        }
    }
    Sum(parts)
}

#[test]
fn a_callsign_two_characters_away_is_not_swapped_and_the_bonus_is_what_prevents_it() {
    let two = two_chars_away();
    // the profile as shipped (bonus 2.5): the text stays as heard
    assert_eq!(best1(&two, &sum_of(dx("3Y0J").extra_scorers())), "CQ 3YTK");
    // control: with the first idea of 4.0 the same reading IS swapped, so this test would fail
    // if the bonus grew back
    let mut big = cw_lang::DxScorer::new(Some("3Y0J".into()));
    big.call_bonus = 4.0;
    assert_eq!(best1(&two, &big), "CQ 3Y0J");
}

#[test]
fn the_expedition_call_in_the_callsign_book_does_not_stack_two_bonuses() {
    use cw_lang::{CallBook, CallScorer};
    let two = two_chars_away();
    let book = CallBook::from_calls(["3Y0J".to_string()]);
    // what the engine builds for a Dx profile whose call is also in the book: the book without it
    let engine_like = sum_of({
        let mut v: Vec<Box<dyn Scorer>> = vec![Box::new(CallScorer {
            book: book.without("3Y0J"),
            bonus: 4.0,
        })];
        v.extend(dx("3Y0J").extra_scorers());
        v
    });
    assert_eq!(best1(&two, &engine_like), "CQ 3YTK");
    // control: both bonuses on the same word (2.5 + 4.0 = 6.5) would swap it
    let stacked = sum_of({
        let mut v: Vec<Box<dyn Scorer>> = vec![Box::new(CallScorer { book, bonus: 4.0 })];
        v.extend(dx("3Y0J").extra_scorers());
        v
    });
    assert_eq!(best1(&two, &stacked), "CQ 3Y0J");
}

#[test]
fn up_and_its_number_are_read_when_the_digit_is_unsure() {
    // "UP 5" where the digit could be H (55%): the profile prefers the number
    let slots = unsure("UP H", 3, ("H", 0.55), ("5", 0.45));
    assert_eq!(best(&slots, &NullScorer), "UP H");
    assert_eq!(profile_best(&dx("3Y0J"), &slots), "UP 5");
}
