#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T57.5 baseline (T63.2 stage 1), the text of a Radar row: the tail has no spaces and is not cut at the start of a new transmission
//! (`RadarBoard::on_char`: a space ends the word and is never put into `tail`; `tail` is a ring of the last 40 characters).
//! After the fix of T57.5 (threshold R2 of `docs/QUESTIONS.md`, entry "T63.2 etap 1: baza i progi"): the words are separated by one space and
//! the tail holds the current transmission only (a pause over `PARAGRAPH_GAP_S` starts a new one).

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_lang::radar::RadarBoard;

/// Feeds `text` as characters of channel 1 from `t0`; returns the time after the last character.
fn say(b: &mut RadarBoard, t0: f64, text: &str) -> f64 {
    let mut t = t0;
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        for tok in encode(word).unwrap() {
            b.on_char(1, &DecodedChar::new(tok, t, 0.9));
            t += 0.2;
        }
        b.on_char(1, &DecodedChar::new(SPACE, t, 1.0));
        t += 0.2;
    }
    t
}

#[test]
fn the_tail_has_one_space_between_words_and_holds_the_current_transmission_only() {
    let mut b = RadarBoard::new();
    b.on_opened(1, 600.0, 0.0);
    let t = say(&mut b, 1.0, "CQ TEST DL1ABC TEST");
    assert_eq!(b.rows(t, true)[0].tail, "CQ TEST DL1ABC TEST");
    // a new transmission after a pause of 6 s (more than the 3 s that end one): the tail starts again
    let t = say(&mut b, t + 6.0, "OK1ABC 5NN 14");
    let tail = b.rows(t, true)[0].tail.clone();
    assert_eq!(tail, "OK1ABC 5NN 14");
    assert!(!tail.contains("  "));
    // the same transmission goes on: the words are added
    let t = say(&mut b, t + 0.3, "TU");
    assert_eq!(b.rows(t, true)[0].tail, "OK1ABC 5NN 14 TU");
}

#[test]
fn a_long_tail_is_cut_at_forty_characters_without_a_leading_space() {
    let mut b = RadarBoard::new();
    b.on_opened(1, 600.0, 0.0);
    let t = say(
        &mut b,
        1.0,
        "CQ TEST DL1ABC TEST CQ TEST DL1ABC TEST CQ TEST DL1ABC TEST",
    );
    let tail = b.rows(t, true)[0].tail.clone();
    assert!(tail.chars().count() <= 40);
    assert!(!tail.starts_with(' ') && !tail.contains("  "));
    assert!(tail.ends_with("DL1ABC TEST"));
}
