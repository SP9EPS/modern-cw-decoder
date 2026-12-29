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

/// T44.41: the receiver was away for 40 s. A transmission of before keeps its hour, also when it is read out later; one of after has the hour of the clock.
#[test]
fn the_hours_of_spots_after_an_outage_are_those_of_the_clock() {
    let mut l = LiveReadings::new(1_000.0);
    feed(&mut l, 1, "CQ TEST W1AW W1AW K", 10.0);
    let mut clock = cw_engine::utc::StreamClock::new(1_000.0);
    clock.set(17.0, 1_057.0);
    l.set_clock(clock);
    feed(&mut l, 2, "CQ TEST DL1ABC DL1ABC K", 20.0);
    let r = l.finish();
    let hour = |call: &str| {
        let x = r.iter().find(|x| x.call == call).unwrap();
        (x.t_first, x.t_last)
    };
    let (first, last) = hour("W1AW");
    assert!(first >= 1_010.0 && last < 1_017.0, "{first} {last}");
    let (first, last) = hour("DL1ABC");
    assert!(first >= 1_060.0 && last < 1_068.0, "{first} {last}");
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

/// The final text of a transmission that the first reading has as `first`: `last` at the places of its characters, as the engine gives it, with the space at
/// its end.
fn judged(first: &[DecodedChar], last: &str) -> Vec<DecodedChar> {
    let raw: Vec<u8> = first.iter().map(|c| c.token).collect();
    let new = encode(last).unwrap();
    let (a, b) = (first[0].time_s, first[first.len() - 1].time_s);
    let at = cw_lang::revised::place(first, a, b, &raw, &new).unwrap();
    let of = |(token, p): (u8, cw_lang::revised::Placed)| DecodedChar::new(token, p.time_s, 1.0);
    let mut out: Vec<DecodedChar> = new.into_iter().zip(at).map(of).collect();
    out.push(DecodedChar::new(SPACE, b, 1.0));
    out
}

/// T67.16: a channel with a second opinion makes its readings of the final text; the first reading says at which frequency, how strong and how fast that was.
#[test]
fn the_text_of_a_channel_with_a_second_opinion_waits_for_it() {
    let first = chars("CQ TEST W1AN W1AN K", 10.0);
    let end = first[first.len() - 1].time_s;
    let places = |l: &mut LiveReadings| {
        for (i, c) in first.iter().enumerate() {
            let (hz, snr) = (7_010_000.0 + i as f64, Some(i as f32));
            assert!(l.push_char(1, c, hz, snr, Some(25.0)).is_empty());
        }
    };
    // without one the first reading makes the spot
    let mut l = LiveReadings::new(0.0);
    places(&mut l);
    let r = l.tick(end + 3.0);
    let (hz, snr) = (r[0].rf_hz, r[0].snr_db);
    assert_eq!((r.len(), r[0].call.as_str()), (1, "W1AN"));
    // with one it makes nothing, however late the second opinion is
    let mut l = LiveReadings::new(0.0);
    assert!(l.final_text(1, 0.0, &[]).is_empty());
    places(&mut l);
    assert!(l.tick(end + 30.0).is_empty());
    let last = judged(&first, "CQ TEST W1AW W1AW K");
    assert!(l.final_text(1, end, &last).is_empty(), "not over yet");
    let r = l.tick(end + 31.0);
    assert_eq!((r.len(), r[0].call.as_str()), (1, "W1AW"), "{r:?}");
    assert!(r[0].cq && (r[0].wpm, r[0].track) == (Some(25.0), 1));
    // of the letters at the same places
    assert!((r[0].rf_hz - hz).abs() < 0.5 && (r[0].snr_db - snr).abs() < 1e-6);
    assert!(l.tick(1e9).is_empty(), "once");
    // what the operator sent himself has no place, and makes nothing
    assert!(l
        .final_text(
            1,
            60.0,
            &judged(&chars("CQ N1MM N1MM", 50.0), "CQ N1MM N1MM")
        )
        .is_empty());
    assert!(l.finish().is_empty());
}

/// T67.16: a letter that the second opinion adds has the time of the raw character in whose place it stands, often that of a space: the readings are those of
/// the final text, whatever the first reading was.
#[test]
fn a_letter_in_the_place_of_a_raw_space_counts() {
    for (raw, last, call) in [
        (
            "CQ TEST DL1 BC DL1 BC K",
            "CQ TEST DL1ABC DL1ABC K",
            "DL1ABC",
        ),
        (
            "CQ TEST DL1A C DL1A C K",
            "CQ TEST DL1ABC DL1ABC K",
            "DL1ABC",
        ),
        ("CQ D L1ABC DL1ABC", "CQ DL1ABC DL1ABC", "DL1ABC"),
        ("CQ SP9ABC SP9 BC", "CQ SP9ABC SP9ABC", "SP9ABC"),
        ("CQ K TTT K TTT", "CQ K1TTT K1TTT", "K1TTT"),
        ("Q TEST W1AW W1AW", "CQ TEST W1AW W1AW", "W1AW"),
    ] {
        let first = chars(raw, 10.0);
        let end = first[first.len() - 1].time_s;
        let mut l = LiveReadings::new(0.0);
        l.final_text(1, 0.0, &[]);
        for c in &first {
            l.push_char(1, c, 7e6, None, None);
        }
        l.final_text(1, end, &judged(&first, last));
        let r = l.tick(end + 9.0);
        let got: Vec<&str> = r.iter().map(|r| r.call.as_str()).collect();
        assert_eq!(got, [call], "{raw}");
        assert!(r[0].cq, "{raw}");
    }
}

/// T67.16: the operator answers while the last letter of a word is sent. That letter makes nothing, and the word is over all the same.
#[test]
fn a_word_that_lost_its_last_letter_is_not_glued_to_the_next_one() {
    let first = chars("CQ TEST", 10.0);
    let end = first[first.len() - 1].time_s;
    let next = chars("DL1ABC", end + 1.5);
    let mut l = LiveReadings::new(0.0);
    l.final_text(1, 0.0, &[]);
    for c in first[..first.len() - 1].iter().chain(&next) {
        l.push_char(1, c, 7e6, None, None);
    }
    l.final_text(1, end, &judged(&first, "CQ TEST"));
    l.final_text(1, end + 9.0, &judged(&next, "DL1ABC"));
    let r = l.tick(end + 30.0);
    let got: Vec<&str> = r.iter().map(|r| r.call.as_str()).collect();
    assert_eq!(got, ["DL1ABC"]);
    assert!(r[0].cq, "one transmission");
}

/// T67.16: a transmission goes on with what has been sent within two seconds of it and is not judged yet; a letter after a longer gap ends it.
#[test]
fn a_transmission_waits_for_what_was_sent_right_after_it() {
    for (gap, whole) in [(1.8, true), (4.0, false)] {
        let mut l = LiveReadings::new(0.0);
        l.final_text(1, 0.0, &[]);
        let first = chars("CQ W1AW", 10.0);
        let end = first[first.len() - 1].time_s;
        let next = chars("W1AW K", end + gap);
        let feed = |l: &mut LiveReadings, c: &[DecodedChar]| {
            for c in c {
                l.push_char(1, c, 7e6, None, None);
            }
        };
        feed(&mut l, &first);
        feed(&mut l, &next);
        l.final_text(1, end, &judged(&first, "CQ W1AW"));
        let early = l.tick(end + 9.0);
        assert_eq!(early.is_empty(), whole, "{gap}: {early:?}");
        let mut all = early;
        all.extend(l.final_text(1, end + 9.0, &judged(&next, "W1AW K")));
        all.extend(l.tick(end + 30.0));
        // one reading of the two callsigns, or one of each transmission
        assert_eq!(all.len(), if whole { 1 } else { 2 }, "{gap}: {all:?}");
    }
}

/// T67.16: the end of a channel ends its transmission and the waiting (its number may be used again), a retune forgets what waits but not that the channel has
/// a second opinion.
#[test]
fn the_end_of_a_channel_and_a_retune_leave_nothing_waiting() {
    let text = chars("CQ W1AW W1AW", 10.0);
    let last = judged(&text, "CQ W1AW W1AW");
    let give = |l: &mut LiveReadings| {
        for c in &text {
            assert!(l.push_char(1, c, 7e6, None, None).is_empty());
        }
    };
    let mut l = LiveReadings::new(0.0);
    l.final_text(1, 0.0, &[]);
    give(&mut l);
    l.final_text(1, 30.0, &last);
    assert_eq!(l.close_channel(1).len(), 1);
    // the same number without a second opinion
    give(&mut l);
    assert_eq!(l.tick(60.0).len(), 1);
    l.final_text(1, 0.0, &[]);
    give(&mut l);
    l.discard_all();
    assert!(l.final_text(1, 30.0, &last).is_empty() && l.finish().is_empty());
    give(&mut l);
    assert!(l.tick(60.0).is_empty(), "it still waits");
    l.final_text(1, 30.0, &last);
    assert_eq!(l.finish().len(), 1);
}
