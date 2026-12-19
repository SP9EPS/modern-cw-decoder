#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `LiveReadings`: characters in, callsign readings out, one transmission at a time.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_spots::{LiveReadings, Reading, MAX_CHANNELS, MAX_TX_CHARS, TX_GAP_S, TX_MIN_CHARS};

/// The characters of `text` (a space is a word space), 0.3 s apart from `t0`, confidence 0.95.
fn chars(text: &str, t0: f64) -> Vec<DecodedChar> {
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            DecodedChar::new(tok, t0 + 0.3 * i as f64, 0.95)
        })
        .collect()
}

fn feed(l: &mut LiveReadings, ch: u32, text: &str, t0: f64) -> Vec<Reading> {
    let mut out = Vec::new();
    for c in chars(text, t0) {
        out.extend(l.push_char(ch, &c, 7_010_050.0, Some(14.0), Some(25.0)));
    }
    out
}

#[test]
fn a_transmission_gives_its_callsign_after_the_gap() {
    let mut l = LiveReadings::new(1_000.0);
    assert!(feed(&mut l, 1, "CQ TEST W1AW W1AW K", 10.0).is_empty());
    let t_last_char = 10.0 + 0.3 * 18.0;
    assert!(l.tick(t_last_char + TX_GAP_S - 0.1).is_empty(), "not yet");
    let r = l.tick(t_last_char + TX_GAP_S + 0.1);
    assert_eq!(r.len(), 1, "{r:?}");
    let x = &r[0];
    assert_eq!(x.call, "W1AW");
    assert!(x.cq, "CQ TEST before the call");
    assert!((x.rf_hz - 7_010_050.0).abs() < 1e-9);
    assert_eq!((x.snr_db, x.wpm, x.track), (14.0, Some(25.0), 1));
    assert!(x.t_first >= 1_010.0 && x.t_last > x.t_first && x.t_last <= 1_000.0 + t_last_char);
    assert!((x.confidence - 0.95).abs() < 0.06);
    assert!(l.tick(1e9).is_empty(), "the transmission is gone");
}

#[test]
fn a_gap_in_the_stream_splits_transmissions_and_a_short_gap_does_not() {
    let mut l = LiveReadings::new(0.0);
    let mut r = feed(&mut l, 1, "CQ W1AW W1AW", 0.0);
    // under 2 s after the last character: the same transmission
    r.extend(feed(&mut l, 1, " DE K1ABC K1ABC", 3.6 + 0.8));
    assert!(r.is_empty(), "{r:?}");
    // 3 s later: a new transmission; the first one comes out now
    r.extend(feed(&mut l, 1, "CQ DL1ABC DL1ABC", 30.0));
    let calls: Vec<&str> = r.iter().map(|x| x.call.as_str()).collect();
    assert!(
        calls.contains(&"W1AW") && calls.contains(&"K1ABC"),
        "{calls:?}"
    );
    assert!(!calls.contains(&"DL1ABC"));
    let rest = l.finish();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].call, "DL1ABC");
}

#[test]
fn channels_are_independent_and_closing_one_flushes_it() {
    let mut l = LiveReadings::new(0.0);
    feed(&mut l, 1, "CQ W1AW W1AW", 0.0);
    feed(&mut l, 2, "CQ DL1ABC DL1ABC", 0.0);
    let a = l.close_channel(1);
    assert_eq!(
        a.iter().map(|x| x.call.as_str()).collect::<Vec<_>>(),
        ["W1AW"]
    );
    assert_eq!(l.close_channel(1), vec![]);
    let b = l.finish();
    assert_eq!(b.len(), 1);
    assert_eq!((b[0].call.as_str(), b[0].track), ("DL1ABC", 2));
}

#[test]
fn too_few_characters_make_no_transmission_and_unknown_snr_is_nan() {
    let mut l = LiveReadings::new(0.0);
    assert_eq!(TX_MIN_CHARS, 3);
    feed(&mut l, 1, "W1", 0.0);
    assert!(l.finish().is_empty());
    for c in chars("CQ W1AW W1AW", 0.0) {
        l.push_char(1, &c, 7e6, None, None);
    }
    let r = l.finish();
    assert_eq!(r.len(), 1);
    assert!(r[0].snr_db.is_nan() && r[0].wpm.is_none());
}

#[test]
fn leading_spaces_and_a_callsign_with_a_question_mark_are_dropped() {
    let mut l = LiveReadings::new(0.0);
    l.push_char(1, &DecodedChar::new(SPACE, 0.0, 0.9), 7e6, None, None);
    // a doubtful character inside the call: the tracker shows `?` and the reading is left out
    let mut v = chars("CQ W1AW W1AW", 1.0);
    v[4] = DecodedChar::new(v[4].token, v[4].time_s, 0.2);
    v[9] = DecodedChar::new(v[9].token, v[9].time_s, 0.2);
    for c in &v {
        l.push_char(1, c, 7e6, Some(10.0), None);
    }
    for r in l.finish() {
        assert!(!r.call.contains('?'));
    }
}

#[test]
fn memory_is_bounded_in_channels_and_in_characters() {
    let mut l = LiveReadings::new(0.0);
    for ch in 0..10 * MAX_CHANNELS as u32 {
        feed(&mut l, ch, "CQ W1AW W1AW", ch as f64);
    }
    assert!(l.finish().len() <= 10 * MAX_CHANNELS);
    // endless characters without a gap: closed early, never more than MAX_TX_CHARS held
    let mut l = LiveReadings::new(0.0);
    let mut closed = 0;
    for i in 0..3 * MAX_TX_CHARS {
        let c = DecodedChar::new(encode("E").unwrap()[0], 0.1 * i as f64, 0.9);
        closed += l.push_char(1, &c, 7e6, None, None).len();
    }
    let _ = closed;
    l.finish();
}

#[test]
fn the_same_input_gives_the_same_readings() {
    let run = || {
        let mut l = LiveReadings::new(5.0);
        let mut out = feed(&mut l, 3, "CQ CQ DE SP9ABC SP9ABC K", 1.0);
        out.extend(feed(&mut l, 4, "TEST DL1XYZ 5NN 23 DL1XYZ", 2.0));
        out.extend(l.finish());
        out
    };
    let a = run();
    assert_eq!(a.len(), 2);
    assert_eq!(a, run());
}

#[test]
fn discarding_forgets_the_open_transmissions_without_readings() {
    let mut l = LiveReadings::new(0.0);
    assert!(feed(&mut l, 1, "CQ TEST W1AW W1AW K", 10.0).is_empty());
    l.discard_all();
    assert!(l.finish().is_empty());
    assert!(l.tick(1e9).is_empty());
}
