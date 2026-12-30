#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The feed of spots from engine events (`cw_spots::feed`, T41.7e): the chain characters → readings → spots, with the radio frequency map.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_engine::engine::ChannelInfo;
use cw_engine::EngineEvent;
use cw_rig::{Convention, DisplayKind, RigMode, RigState};
use cw_spots::feed::{Fed, RfMap, SpotsFeed};

const CONV: Convention = Convention {
    display: DisplayKind::Signal,
    pitch_hz: 600.0,
};

fn state(freq_hz: f64) -> RigState {
    RigState {
        freq_hz,
        mode: RigMode::Cw,
        ptt: None,
    }
}

fn status(t: f64) -> EngineEvent {
    EngineEvent::Status {
        stream_time_s: t,
        channels: [1, 2]
            .iter()
            .map(|&c| ChannelInfo {
                channel: c,
                freq_hz: 700.0,
                wpm: Some(25.0),
                key_silence_s: None,
                snr_db: Some(15.0),
            })
            .collect(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    }
}

fn chars(ch: u32, text: &str, t0: f64) -> Vec<EngineEvent> {
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            EngineEvent::Char {
                channel: ch,
                ch: DecodedChar::new(tok, t0 + 0.3 * i as f64, 0.95),
            }
        })
        .collect()
}

/// Two channels read `CQ TEST SP9ABC` one after the other (readings that overlap in time count once).
fn scene(
    feed: &mut SpotsFeed,
    rf: Option<&RfMap>,
    own_tx: impl Fn(f64) -> bool + Copy,
) -> Vec<Fed> {
    let mut out = Vec::new();
    out.extend(feed.event(&status(10.0), rf, own_tx));
    for (ch, t0) in [(1, 10.0), (2, 30.0)] {
        for e in chars(ch, "CQ TEST SP9ABC SP9ABC", t0) {
            out.extend(feed.event(&e, rf, own_tx));
        }
    }
    out.extend(feed.event(&status(60.0), rf, own_tx));
    out
}

#[test]
fn two_readings_give_one_spot_at_the_radio_frequency_with_the_time_of_the_last_reading() {
    let st = state(7_010_000.0);
    let map = RfMap {
        state: &st,
        conv: &CONV,
    };
    let mut feed = SpotsFeed::new("SP0XXX", 1_795_867_200.0);
    let spots = scene(&mut feed, Some(&map), |_| false);
    assert_eq!(spots.len(), 1, "{spots:?}");
    let s = &spots[0];
    assert_eq!(s.line.call, "SP9ABC");
    assert!((s.line.rf_hz - 7_010_100.0).abs() < 1.0, "{}", s.line.rf_hz);
    assert!(s.line.cq);
    assert!(s.unix_s >= 1_795_867_200.0 + 30.0, "{}", s.unix_s);
}

#[test]
fn nothing_without_a_radio_frequency_in_the_operators_own_transmission_or_for_the_own_call() {
    let st = state(7_010_000.0);
    let map = RfMap {
        state: &st,
        conv: &CONV,
    };
    assert!(scene(&mut SpotsFeed::new("SP0XXX", 0.0), None, |_| false).is_empty());
    assert!(scene(&mut SpotsFeed::new("SP0XXX", 0.0), Some(&map), |_| true).is_empty());
    // the own call, also with a prefix or a suffix, is no spot
    assert!(scene(&mut SpotsFeed::new("DL/SP9ABC", 0.0), Some(&map), |_| false).is_empty());
    let other = RigState {
        mode: RigMode::Other,
        ..state(7_010_000.0)
    };
    let map = RfMap {
        state: &other,
        conv: &CONV,
    };
    assert!(scene(&mut SpotsFeed::new("SP0XXX", 0.0), Some(&map), |_| false).is_empty());
}

#[test]
fn a_retune_ends_open_transmissions_and_a_reset_forgets_everything() {
    let a = state(7_010_000.0);
    let b = state(7_020_000.0);
    let (ma, mb) = (
        RfMap {
            state: &a,
            conv: &CONV,
        },
        RfMap {
            state: &b,
            conv: &CONV,
        },
    );
    // the first reading is on one frequency, then the radio is retuned by 10 kHz: the second reading cannot be added to the first
    let mut feed = SpotsFeed::new("SP0XXX", 0.0);
    let mut out = feed.event(&status(10.0), Some(&ma), |_| false);
    for e in chars(1, "CQ TEST SP9ABC SP9ABC", 10.0) {
        out.extend(feed.event(&e, Some(&ma), |_| false));
    }
    out.extend(feed.event(&status(25.0), Some(&mb), |_| false));
    for e in chars(2, "CQ TEST SP9ABC SP9ABC", 30.0) {
        out.extend(feed.event(&e, Some(&mb), |_| false));
    }
    out.extend(feed.event(&status(60.0), Some(&mb), |_| false));
    for s in &out {
        assert!(
            (s.line.rf_hz - 7_010_100.0).abs() < 1.0 || (s.line.rf_hz - 7_020_100.0).abs() < 1.0,
            "never between the two frequencies: {}",
            s.line.rf_hz
        );
    }
    // a reset: the same scene after it gives the same one spot (nothing is carried over)
    feed.reset(0.0);
    assert_eq!(scene(&mut feed, Some(&mb), |_| false).len(), 1);
}

#[test]
fn readings_made_elsewhere_go_through_the_same_rule_and_the_own_call_is_left_out() {
    use cw_spots::Reading;
    let reading = |call: &str, rf_hz: f64, t: f64| Reading {
        call: call.to_string(),
        confidence: 1.0,
        rf_hz,
        t_first: 1_800_000_000.0 + t,
        t_last: 1_800_000_000.0 + t + 1.0,
        snr_db: 20.0,
        wpm: Some(25.0),
        cq: true,
        rtty: false,
        gaps: false,
        file: String::new(),
        file_id: String::new(),
        track: 1,
    };
    let mut feed = SpotsFeed::new("SP9ABC", 1_800_000_000.0);
    // one reading is no spot yet (the provisional rule asks for two), two readings at the same frequency are one
    assert!(feed
        .readings(
            vec![reading("DL1ZZZ", 7_030_050.0, 1.0)],
            Some(1_800_000_002.0)
        )
        .is_empty());
    let out = feed.readings(
        vec![reading("DL1ZZZ", 7_030_052.0, 20.0)],
        Some(1_800_000_021.0),
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].line.call, "DL1ZZZ");
    // the operator's own callsign is no spot, however often it is heard
    for i in 0..3 {
        let own = feed.readings(
            vec![reading("SP9ABC", 7_030_100.0, 30.0 + f64::from(i) * 15.0)],
            None,
        );
        assert!(own.is_empty());
    }
}

#[test]
fn readings_of_rtty_make_spots_that_say_rtty() {
    let mk = |t: f64| cw_spots::Reading {
        call: "DL1ZZZ".to_string(),
        confidence: 1.0,
        rf_hz: 14_083_000.0,
        t_first: 1_800_000_000.0 + t,
        t_last: 1_800_000_000.0 + t + 1.0,
        snr_db: 20.0,
        wpm: None,
        cq: true,
        rtty: true,
        gaps: false,
        file: String::new(),
        file_id: String::new(),
        track: 1,
    };
    let mut feed = SpotsFeed::new("SP9ABC", 1_800_000_000.0);
    assert!(feed
        .readings(vec![mk(1.0)], Some(1_800_000_002.0))
        .is_empty());
    let out = feed.readings(vec![mk(20.0)], Some(1_800_000_021.0));
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].line.rtty);
}

/// T67.16: the feed waits for the final text of a channel that has a second opinion, and the spot is of that text at the radio frequency of the first reading.
#[test]
fn the_spots_wait_for_the_second_opinion() {
    let st = state(7_010_000.0);
    let map = RfMap {
        state: &st,
        conv: &CONV,
    };
    let last = |channel: u32, t: f64, text: &str, t0: f64| EngineEvent::FinalText {
        channel,
        t,
        chars: chars(channel, text, t0)
            .into_iter()
            .filter_map(|e| match e {
                EngineEvent::Char { ch, .. } => Some(ch),
                _ => None,
            })
            .collect(),
        calls: Vec::new(),
    };
    for own in [false, true] {
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        let mut give = |e: &EngineEvent| feed.event(e, Some(&map), |_| own);
        give(&status(5.0));
        let mut out = Vec::new();
        for (ch, t0) in [(1, 10.0), (2, 30.0)] {
            give(&last(ch, t0, "", t0));
            for e in chars(ch, "CQ TEST SP9ABD SP9ABD", t0) {
                out.extend(give(&e));
            }
            out.extend(give(&status(t0 + 15.0)));
            assert!(out.is_empty(), "nothing of the first reading: {out:?}");
            give(&last(ch, t0 + 7.0, "CQ TEST SP9ABC SP9ABC", t0));
        }
        out.extend(give(&status(60.0)));
        let calls: Vec<&str> = out.iter().map(|f| f.line.call.as_str()).collect();
        // what the operator sent makes no spot, whoever reads it
        let expected: &[&str] = if own { &[] } else { &["SP9ABC"] };
        assert_eq!(calls, expected);
        assert!(out.iter().all(|f| (f.line.rf_hz - 7_010_100.0).abs() < 1.0));
    }
}

/// T67.69: the first word without its beginning is no spot; the same callsign heard whole is one.
#[test]
fn a_first_word_without_its_beginning_is_no_spot() {
    let st = state(7_010_000.0);
    let map = RfMap {
        state: &st,
        conv: &CONV,
    };
    for cut in [false, true] {
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        let mut events = vec![status(5.0)];
        for (channel, t0) in [(1, 10.0), (2, 30.0)] {
            for (i, e) in chars(channel, "L1ABC CQ TEST DL1XYZ DL1XYZ ", t0)
                .into_iter()
                .enumerate()
            {
                events.push(e);
                if cut && i < 5 {
                    events.push(EngineEvent::WordCut {
                        channel,
                        time_s: t0,
                        start: true,
                    });
                }
            }
            events.push(status(t0 + 15.0));
        }
        events.push(status(60.0));
        let mut out = Vec::new();
        for e in &events {
            out.extend(feed.event(e, Some(&map), |_| false));
        }
        let heard = out.iter().filter(|f| f.line.call == "L1ABC").count();
        let calls: Vec<&str> = out.iter().map(|f| f.line.call.as_str()).collect();
        assert!(calls.contains(&"DL1XYZ"), "{calls:?}");
        assert_eq!(heard > 0, !cut, "{calls:?}");
    }
}

/// T67.50 nr 3: a callsign that the program cut in the middle is no spot; the words before it are.
#[test]
fn a_word_that_the_program_cut_is_no_spot() {
    let st = state(7_010_000.0);
    let map = RfMap {
        state: &st,
        conv: &CONV,
    };
    for cut in [false, true] {
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        let mut events = vec![status(5.0)];
        for (channel, t0) in [(1, 10.0), (2, 30.0)] {
            events.extend(chars(
                channel,
                "CQ TEST SP9ABC SP9ABC CQ TEST DL1ABC DL1A",
                t0,
            ));
            let time_s = t0 + 13.0;
            if cut {
                events.push(EngineEvent::WordCut {
                    channel,
                    time_s,
                    start: false,
                });
            }
            events.push(EngineEvent::ChannelClosed { channel, time_s });
            events.push(status(t0 + 15.0));
        }
        events.push(status(60.0));
        let mut out = Vec::new();
        for e in &events {
            out.extend(feed.event(e, Some(&map), |_| false));
        }
        let calls: Vec<&str> = out.iter().map(|f| f.line.call.as_str()).collect();
        assert!(!calls.is_empty());
        assert_eq!(calls.contains(&"DL1A"), !cut, "{calls:?}");
    }
}
