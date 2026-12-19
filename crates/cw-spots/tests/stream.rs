#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `SpotStream`: equal to the batch merge, bounded, deterministic, quiet by default.

use cw_core::rng::Rng;
use cw_spots::{
    merge_readings, PublishRule, Reading, SpotStream, MAX_OPEN_SPOTS, MAX_READINGS_PER_SPOT,
    REPUBLISH_HZ, REPUBLISH_S,
};

fn rd(call: &str, rf: f64, t0: f64, t1: f64) -> Reading {
    Reading {
        call: call.into(),
        confidence: 0.9,
        rf_hz: rf,
        t_first: t0,
        t_last: t1,
        snr_db: 10.0,
        wpm: Some(25.0),
        cq: false,
        rtty: false,
        gaps: false,
        file: "f.wav".into(),
        file_id: "f.wav".into(),
        track: 1,
    }
}

fn random_readings(seed: u64, n: usize) -> Vec<Reading> {
    let mut r = Rng::from_seed(seed);
    let calls = ["W1AW", "K1ABC", "DL1ABC", "EA8/OH2BH", "JA1XYZ"];
    let mut v: Vec<Reading> = (0..n)
        .map(|i| {
            let t0 = r.int_range(0, 20_000) as f64;
            let mut x = rd(
                calls[r.int_range(0, 4) as usize],
                7_000_000.0 + r.int_range(0, 20) as f64 * 150.0,
                t0,
                t0 + 5.0 + r.int_range(0, 8) as f64,
            );
            x.confidence = 0.5 + r.int_range(0, 49) as f64 / 100.0;
            x.snr_db = r.int_range(0, 30) as f64;
            x.track = i as u32;
            x
        })
        .collect();
    v.sort_by(|a, b| {
        a.t_first
            .total_cmp(&b.t_first)
            .then(a.rf_hz.total_cmp(&b.rf_hz))
            .then_with(|| a.call.cmp(&b.call))
            .then_with(|| a.file_id.cmp(&b.file_id))
            .then(a.track.cmp(&b.track))
    });
    v
}

#[test]
fn the_stream_lists_exactly_the_spots_of_the_batch_merge() {
    for seed in 1..=5 {
        let readings = random_readings(seed, 120);
        let mut s = SpotStream::new(PublishRule::all());
        for r in &readings {
            s.push_reading(r.clone());
        }
        assert_eq!(s.open_spots(), merge_readings(readings), "seed {seed}");
    }
}

#[test]
fn by_default_nothing_is_published() {
    let mut s = SpotStream::default();
    for r in random_readings(3, 50) {
        assert!(s.push_reading(r).is_empty());
    }
    assert!(!s.is_empty());
}

#[test]
fn the_rule_asks_for_reads_and_confidence() {
    let rule = PublishRule {
        min_confidence: 0.95,
        min_reads: 2,
        cq_only: false,
    };
    let mut s = SpotStream::new(rule);
    assert!(
        s.push_reading(rd("W1AW", 7e6, 0.0, 5.0)).is_empty(),
        "one read"
    );
    // a second independent read: noisy-or of 0.9 and 0.9 = 0.99
    let out = s.push_reading(rd("W1AW", 7e6 + 20.0, 50.0, 55.0));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].line.call, "W1AW");
    assert!((out[0].line.rf_hz - 7e6 - 10.0).abs() < 1e-9);
    assert!(out[0].line.snr_db == Some(10.0) && out[0].line.wpm == Some(25.0));
    assert_eq!(out[0].spot.n_reads, 2);
    // low confidence never passes
    let mut low = SpotStream::new(rule);
    for k in 0..2 {
        let mut r = rd("K1ABC", 7e6, 100.0 * k as f64, 100.0 * k as f64 + 5.0);
        r.confidence = 0.3;
        assert!(low.push_reading(r).is_empty());
    }
}

#[test]
fn a_callsign_is_published_again_after_the_interval_or_a_move_not_before() {
    let mut s = SpotStream::new(PublishRule::all());
    assert_eq!(s.push_reading(rd("W1AW", 7e6, 0.0, 5.0)).len(), 1);
    assert!(s
        .push_reading(rd("W1AW", 7e6 + 10.0, 20.0, 25.0))
        .is_empty());
    assert!(s.push_reading(rd("W1AW", 7e6, 100.0, 105.0)).is_empty());
    // the interval counts from the end of the reading that was published to the end of the new one
    let t = REPUBLISH_S - 10.0;
    assert!(
        s.push_reading(rd("W1AW", 7e6, t, t + 5.0)).is_empty(),
        "590 s after the publication"
    );
    assert_eq!(
        s.push_reading(rd("W1AW", 7e6, t + 10.0, t + 15.0)).len(),
        1,
        "600 s"
    );
    // a move: median frequency leaves the published one by REPUBLISH_HZ
    let mut m = SpotStream::new(PublishRule::all());
    assert_eq!(m.push_reading(rd("K1ABC", 7e6, 0.0, 5.0)).len(), 1);
    let mut got = 0;
    for k in 1..=6 {
        let t0 = 10.0 * k as f64;
        got += m.push_reading(rd("K1ABC", 7e6 + 290.0, t0, t0 + 5.0)).len();
    }
    assert!(got >= 1, "the median moved by more than {REPUBLISH_HZ} Hz");
}

#[test]
fn memory_stays_bounded_for_many_callsigns_and_many_readings() {
    let mut s = SpotStream::new(PublishRule::default());
    for i in 0..100_000u32 {
        let t = i as f64;
        s.push_reading(rd(&format!("K{}ABC", i), 7e6, t, t + 1.0));
        assert!(s.len() <= MAX_OPEN_SPOTS);
    }
    assert_eq!(s.len(), MAX_OPEN_SPOTS);
    // the oldest spots were the ones dropped
    assert!(s
        .open_spots()
        .iter()
        .all(|x| x.t_first >= (100_000 - MAX_OPEN_SPOTS - 1) as f64));
    let mut one = SpotStream::new(PublishRule::default());
    for i in 0..10 * MAX_READINGS_PER_SPOT {
        let t = 10.0 * i as f64;
        one.push_reading(rd("W1AW", 7e6, t, t + 5.0));
    }
    let sp = one.open_spots();
    assert_eq!(sp.len(), 1);
    assert_eq!(sp[0].n_tracks, 1);
    assert!(sp[0].n_reads as usize <= MAX_READINGS_PER_SPOT);
}

#[test]
fn tick_closes_idle_spots_and_a_later_reading_starts_a_new_one() {
    let mut s = SpotStream::new(PublishRule::all());
    s.push_reading(rd("W1AW", 7e6, 0.0, 5.0));
    s.push_reading(rd("K1ABC", 7e6 + 5_000.0, 500.0, 505.0));
    assert_eq!(s.tick(600.0), 0);
    assert_eq!(s.tick(606.0), 1);
    assert_eq!(s.len(), 1);
    assert_eq!(s.tick(1e9), 1);
    assert!(s.is_empty());
    assert_eq!(s.push_reading(rd("W1AW", 7e6, 2000.0, 2005.0)).len(), 1);
}

#[test]
fn the_same_input_gives_the_same_lines() {
    let run = || {
        let mut s = SpotStream::new(PublishRule::all());
        let mut out = Vec::new();
        for r in random_readings(9, 300) {
            out.extend(s.push_reading(r));
        }
        out
    };
    let a = run();
    assert!(!a.is_empty());
    assert_eq!(a, run());
}

#[test]
fn cq_only_waits_for_a_reading_that_follows_a_cq() {
    let rule = PublishRule {
        min_confidence: 0.0,
        min_reads: 1,
        cq_only: true,
    };
    let mut s = SpotStream::new(rule);
    assert!(s.push_reading(rd("W1AW", 7e6, 0.0, 5.0)).is_empty());
    let mut r = rd("W1AW", 7e6, 30.0, 35.0);
    r.cq = true;
    let out = s.push_reading(r);
    assert_eq!(out.len(), 1);
    assert!(out[0].spot.cq && out[0].spot.n_reads == 2);
}

#[test]
fn the_provisional_rule_waits_for_a_second_independent_reading() {
    let mut s = SpotStream::new(PublishRule::provisional());
    assert!(s.push_reading(rd("W1AW", 7e6, 0.0, 5.0)).is_empty());
    // an overlapping copy of the same signal is not a second reading
    let mut copy = rd("W1AW", 7e6 + 5.0, 1.0, 4.0);
    copy.track = 2;
    assert!(s.push_reading(copy).is_empty());
    assert_eq!(s.push_reading(rd("W1AW", 7e6, 30.0, 35.0)).len(), 1);
}
