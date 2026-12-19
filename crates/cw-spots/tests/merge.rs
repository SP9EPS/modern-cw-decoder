#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The merging moved from `cw-wide::spots` (T41.2a); the file-level checks stay with `iq spots`.

use cw_spots::{band_of_hz, call_follows_cq, merge_readings, Reading};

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

#[test]
fn same_call_merges_within_300_hz_and_600_s_and_splits_beyond() {
    let a = rd("W1AW", 7_010_000.0, 1000.0, 1005.0);
    let n = |df: f64, gap: f64| {
        let mut b = rd("W1AW", 7_010_000.0 + df, 1005.0 + gap, 1010.0 + gap);
        b.track = 2;
        merge_readings(vec![a.clone(), b]).len()
    };
    assert_eq!(n(300.0, 600.0), 1);
    assert_eq!(n(301.0, 10.0), 2);
    assert_eq!(n(0.0, 601.0), 2);
}

#[test]
fn different_calls_never_merge_and_overlapping_readings_count_once() {
    let a = rd("W1AW", 7_010_000.0, 1000.0, 1005.0);
    let b = rd("K1ABC", 7_010_000.0, 1000.0, 1005.0);
    assert_eq!(merge_readings(vec![a.clone(), b]).len(), 2);
    let mut c = a.clone();
    c.track = 2;
    let s = merge_readings(vec![a, c]);
    assert_eq!((s.len(), s[0].n_reads, s[0].n_tracks), (1, 1, 2));
    assert_eq!(s[0].band.as_deref(), Some("40m"));
    assert!(merge_readings(Vec::new()).is_empty());
}

#[test]
fn bands_and_cq_words() {
    assert_eq!(band_of_hz(14_025_000.0), Some("20m"));
    assert_eq!(band_of_hz(10_106_000.0), None);
    assert!(call_follows_cq("CQ CQ W1AW W1AW", "W1AW"));
    assert!(call_follows_cq("TEST W1AW", "W1AW") && call_follows_cq("W1AW TEST", "W1AW"));
    assert!(!call_follows_cq("W1AW DE K1ABC", "W1AW"));
}
