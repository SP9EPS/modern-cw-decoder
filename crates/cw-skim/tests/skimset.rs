#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC1.2: `SkimSet` (thresholds Z1-Z3 in `docs/QUESTIONS.md`, written before the code). Measurements K1, O1, P1 are in
//! `tests/skimset_rt.rs`.

use cw_core::rng::Rng;
use cw_iq::live::{CloseReason, Frame, LiveBand, LiveConfig, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_skim::{
    BandConfig, SetEvent, SkimError, SkimSet, SkimSetConfig, LATE_AFTER_S, MAX_QUEUE_S,
    SILENT_AFTER_S,
};
use std::path::Path;
use std::sync::Arc;

fn model() -> Arc<cw_decode::Model> {
    load_model(Path::new("../../models/cw-v1-s-v7")).unwrap()
}

fn station(offset_hz: f64, snr_db: f64, start_s: f64) -> IqStation {
    IqStation {
        text: "CQ TEST DE SP9ABC SP9ABC".into(),
        wpm: 30.0,
        offset_hz,
        snr_db,
        start_s,
        repeat_gap_s: Some(0.5),
        carrier: false,
    }
}

fn scene(seed: u64, rate: u32, secs: f64, stations: &[(f64, f64, f64)]) -> Vec<Frame> {
    render_iq(&IqScene {
        seed,
        sample_rate: rate,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations: stations.iter().map(|s| station(s.0, s.1, s.2)).collect(),
    })
}

fn set(bands: Vec<BandConfig>, max_tracks: usize, workers: usize) -> SkimSet {
    let mut cfg = SkimSetConfig::new(bands);
    cfg.max_tracks = max_tracks;
    cfg.workers = workers;
    SkimSet::new(cfg, model()).unwrap()
}

fn text(events: &[SetEvent], band: usize) -> Vec<String> {
    events
        .iter()
        .filter(|e| e.band == band)
        .map(|e| format!("{:?}", e.event))
        .collect()
}

fn opened(events: &[SetEvent], band: usize) -> usize {
    events
        .iter()
        .filter(|e| e.band == band && matches!(e.event, LiveEvent::Opened { .. }))
        .count()
}

/// Z1: one band in a set gives the events of `LiveBand::push` with the same steps of 0.1 s, bit for bit, a gap in the middle
/// of a block included.
#[test]
fn one_band_is_bit_for_bit_the_live_band() {
    const RATE: u32 = 48_000;
    let block = RATE as usize / 10;
    let x = scene(
        1,
        RATE,
        11.0,
        &[
            (-15_000.0, 18.0, 0.2),
            (-4_000.0, 12.0, 0.6),
            (6_000.0, 25.0, 1.0),
            (17_000.0, 9.0, 0.4),
        ],
    );
    // the gap is 0.35 blocks after a block border
    let at = 63 * block + 7 * block / 20;
    let lost = Some(1000);

    let mut live = LiveConfig::new(RATE, Some(7_020_000.0));
    live.max_tracks = 226;
    let mut band = LiveBand::new(live, model()).unwrap();
    let mut want = Vec::new();
    for piece in x[..at].chunks(block) {
        band.push(piece, &mut want).unwrap();
    }
    band.gap(lost, &mut want).unwrap();
    for piece in x[at..].chunks(block) {
        band.push(piece, &mut want).unwrap();
    }
    band.finish(&mut want).unwrap();

    let mut s = set(vec![BandConfig::new("40m", 7_020_000.0, RATE)], 226, 2);
    let mut got = Vec::new();
    s.push(0, &x[..at]).unwrap();
    s.gap(0, lost).unwrap();
    s.push(0, &x[at..]).unwrap();
    s.finish(&mut got).unwrap();

    let want: Vec<String> = want.iter().map(|e| format!("{e:?}")).collect();
    assert!(want.iter().filter(|e| e.starts_with("Opened")).count() >= 6);
    assert!(want.iter().any(|e| e.starts_with("Gap {")));
    assert_eq!(text(&got, 0), want);
}

/// The scene of Z2: three bands of different rates, and a gap in the second.
fn three() -> (Vec<BandConfig>, Vec<Vec<Frame>>, usize) {
    let bands = vec![
        BandConfig::new("40m", 7_020_000.0, 48_000),
        BandConfig::new("17m", 18_082_000.0, 32_000),
        BandConfig::new("160m", 1_825_000.0, 36_000),
    ];
    let x = vec![
        scene(
            2,
            48_000,
            8.0,
            &[
                (-9_000.0, 20.0, 0.2),
                (2_000.0, 15.0, 0.3),
                (8_000.0, 28.0, 2.0),
                (15_000.0, 11.0, 0.5),
            ],
        ),
        scene(
            3,
            32_000,
            8.0,
            &[(-6_000.0, 13.0, 0.2), (5_000.0, 24.0, 1.5)],
        ),
        scene(
            4,
            36_000,
            8.0,
            &[(-5_000.0, 10.0, 0.4), (7_000.0, 30.0, 3.0)],
        ),
    ];
    // the gap is not on a block border
    (bands, x, 32_000 * 4 + 1_234)
}

/// Runs the scene of Z2: every band is pushed in pieces of `piece(band)` frames, in turns, stepping in between when `early`.
fn replay(workers: usize, early: bool, mut piece: impl FnMut(usize) -> usize) -> Vec<String> {
    let (bands, x, gap_at) = three();
    // five decoders for eight stations: the budget decides
    let mut s = set(bands, 5, workers);
    let mut got = Vec::new();
    let mut at = [0usize; 3];
    let mut ended = [false; 3];
    while ended.iter().any(|e| !e) {
        for k in 0..3 {
            if ended[k] {
                continue;
            }
            let mut n = piece(k).min(x[k].len() - at[k]);
            if k == 1 && at[k] < gap_at {
                n = n.min(gap_at - at[k]);
            }
            s.push(k, &x[k][at[k]..at[k] + n]).unwrap();
            at[k] += n;
            if k == 1 && at[k] == gap_at && n > 0 {
                s.gap(k, Some(320)).unwrap();
            }
            if at[k] == x[k].len() {
                s.end(k).unwrap();
                ended[k] = true;
            }
        }
        if early {
            while s.step(&mut got).unwrap() {}
        }
    }
    while s.step(&mut got).unwrap() {}
    assert!(s
        .status()
        .bands
        .iter()
        .all(|b| b.ended && b.queued_s == 0.0));
    got.iter()
        .map(|e| format!("{} {:?}", e.band, e.event))
        .collect()
}

/// Z2: the same events with 1, 2 and 3 worker threads and with the input cut in other ways.
#[test]
fn a_replay_does_not_depend_on_threads_or_cuts() {
    let blocks = [4_800, 3_200, 3_600];
    let want = replay(1, true, |k| blocks[k]);
    let count = |w: &str| want.iter().filter(|e| e.contains(w)).count();
    assert!(
        count("Opened") >= 5 && count("Gap {") == 1,
        "{}",
        want.len()
    );
    assert!(
        count("Shed") + count("Skipped") > 0,
        "the budget never decided"
    );
    assert_eq!(replay(2, true, |k| blocks[k]), want);
    assert_eq!(replay(3, true, |k| blocks[k]), want);
    // uneven pieces, one band far ahead of the others
    let mut rng = Rng::from_seed(12);
    assert_eq!(
        replay(2, true, |k| 1 + (rng.next_u64() % (9_000 >> k)) as usize),
        want
    );
    // everything queued before the first step, the end known from the start
    assert_eq!(replay(2, false, |_| usize::MAX), want);
}

/// A live run over virtual time: each band delivers block `i` at `(i + 1) · 0.1 s` unless `held(band, i)` returns a later time.
/// Gives the events, the largest delay of band 0 in seconds and the status after every call.
fn live(
    held: impl Fn(usize, usize) -> f64,
    ticks: usize,
    mut watch: impl FnMut(f64, &mut SkimSet),
) -> (Vec<SetEvent>, f64) {
    const TICK: f64 = 0.02;
    let rates = [48_000u32, 32_000];
    let bands = vec![
        BandConfig::new("40m", 7_020_000.0, rates[0]),
        BandConfig::new("17m", 18_082_000.0, rates[1]),
    ];
    let secs = ticks as f64 * TICK;
    let x = [
        scene(5, rates[0], secs, &[(3_000.0, 20.0, 0.2)]),
        scene(6, rates[1], secs, &[(-4_000.0, 20.0, 0.2)]),
    ];
    let mut s = set(bands, 8, 1);
    let mut got = Vec::new();
    let mut sent = [0usize; 2];
    let mut arrival = Vec::new();
    let mut worst = 0.0f64;
    for t in 1..=ticks {
        let now = t as f64 * TICK;
        for k in 0..2 {
            let block = rates[k] as usize / 10;
            while (sent[k] + 1) * block <= x[k].len() {
                let due = held(k, sent[k]).max((sent[k] + 1) as f64 * 0.1);
                if due > now + 1e-9 {
                    break;
                }
                s.push(k, &x[k][sent[k] * block..(sent[k] + 1) * block])
                    .unwrap();
                sent[k] += 1;
                if k == 0 {
                    arrival.push(now);
                }
            }
        }
        while s.step_live(now, &mut got).unwrap() {}
        let queued = (s.status().bands[0].queued_s * 10.0).round() as usize;
        if queued > 0 {
            worst = worst.max(now - arrival[sent[0] - queued]);
        }
        watch(now, &mut s);
    }
    (got, worst)
}

/// Z3: a band that stops does not hold the others (at most 0.3 s more), its tracks end after 3 s, and when data comes again it
/// gives tracks again.
#[test]
fn a_silent_band_does_not_hold_the_others_and_comes_back() {
    let mut silent = Vec::new();
    // band 1 delivers nothing between 6 s and 12 s, then continues where it stopped, at the usual pace
    let (got, worst) = live(
        |k, i| {
            if k == 1 && i >= 60 {
                12.0 + (i - 60) as f64 * 0.1
            } else {
                0.0
            }
        },
        900,
        |now, s| {
            let b = &s.status().bands[1];
            silent.push((now, b.silent_since, b.decoded));
        },
    );
    // a tick is the resolution of the delay
    assert!(worst <= LATE_AFTER_S + 0.02 + 1e-9, "delay {worst} s");
    let (since, _) = silent
        .iter()
        .find_map(|&(now, s, _)| s.map(|s| (s, now)))
        .unwrap();
    assert!((since - 6.0).abs() < 0.11, "silent since {since}");
    // silent for good from 3 s after the last data: no decoder left, a gap and the end of the track
    let at = |t: f64| *silent.iter().find(|s| s.0 >= t).unwrap();
    assert!(at(6.0 + SILENT_AFTER_S - 0.2).1.is_none());
    assert_eq!(at(6.0 + SILENT_AFTER_S + 0.2).2, 0);
    assert!(at(12.2).1.is_none());
    let of_one: Vec<&LiveEvent> = got
        .iter()
        .filter(|e| e.band == 1)
        .map(|e| &e.event)
        .collect();
    let gap = of_one
        .iter()
        .position(|e| matches!(e, LiveEvent::Gap { lost: None, .. }))
        .unwrap();
    assert!(of_one[..gap].iter().any(|e| matches!(
        e,
        LiveEvent::Closed {
            reason: CloseReason::Gap,
            ..
        }
    )));
    assert!(of_one[gap..]
        .iter()
        .any(|e| matches!(e, LiveEvent::Opened { .. })));
}

/// A band that comes back with everything at once catches up, and the other band is not delayed by it.
#[test]
fn a_backlog_is_worked_off_without_delaying_the_others() {
    let mut after = 0.0f64;
    let (_, worst) = live(
        |k, i| {
            if k == 1 && (20..35).contains(&i) {
                3.5
            } else {
                0.0
            }
        },
        220,
        |now, s| {
            if now > 3.55 {
                after = after.max(s.status().bands[1].queued_s);
            }
        },
    );
    assert!(worst <= LATE_AFTER_S + 0.02 + 1e-9, "delay {worst} s");
    // the calls go on until nothing can be done, so the backlog is gone within the tick
    assert!(after < 0.15, "{after} s still queued");
}

/// The weak station of one band keeps a decoder while another band has many stronger ones (its guaranteed minimum).
#[test]
fn a_weak_band_keeps_its_guaranteed_decoder() {
    let strong: Vec<(f64, f64, f64)> = (0..8)
        .map(|i| (-18_000.0 + 5_000.0 * f64::from(i), 30.0, 0.2))
        .collect();
    let mut s = set(
        vec![
            BandConfig::new("20m", 14_030_000.0, 48_000),
            BandConfig::new("10m", 28_030_000.0, 32_000),
        ],
        4,
        2,
    );
    s.push(0, &scene(7, 48_000, 6.0, &strong)).unwrap();
    s.push(1, &scene(8, 32_000, 6.0, &[(3_000.0, 8.0, 0.2)]))
        .unwrap();
    let mut got = Vec::new();
    while s.step(&mut got).unwrap() {}
    let status = s.status();
    assert_eq!(status.budget, 4);
    assert_eq!(status.bands[1].decoded, 1, "{status:?}");
    assert_eq!(status.bands[0].decoded, 3, "{status:?}");
    assert_eq!(status.bands[0].found, 8);
    assert_eq!(status.bands[0].waiting, 5);
    assert_eq!(opened(&got, 1), 1);
}

/// Only the frequencies a band owns are decoded.
#[test]
fn a_band_decodes_the_range_it_owns() {
    let mut b = BandConfig::new("40m", 7_020_000.0, 48_000);
    b.owned_hz = Some((7_000_000.0, 7_020_000.0));
    let mut s = set(vec![b], 8, 1);
    s.push(
        0,
        &scene(
            9,
            48_000,
            8.0,
            &[(-9_000.0, 20.0, 0.2), (9_000.0, 20.0, 0.2)],
        ),
    )
    .unwrap();
    let mut got = Vec::new();
    s.finish(&mut got).unwrap();
    let freqs: Vec<f64> = got
        .iter()
        .filter_map(|e| match e.event {
            LiveEvent::Opened { rf_hz, .. } => rf_hz,
            _ => None,
        })
        .collect();
    assert_eq!(freqs.len(), 1);
    assert!((freqs[0] - 7_011_000.0).abs() < 100.0, "{freqs:?}");
}

/// A caller that never steps gets an error instead of a queue that grows, and can go on after it has stepped or recorded a gap.
#[test]
fn the_queue_is_bounded() {
    let mut s = set(vec![BandConfig::new("40m", 7_020_000.0, 16_000)], 8, 0);
    let x = vec![(0.0, 0.0); 16_000];
    let mut pushed = 0;
    let e = loop {
        match s.push(0, &x) {
            Ok(()) => pushed += 1,
            Err(e) => break e,
        }
        assert!(pushed <= MAX_QUEUE_S as usize);
    };
    assert_eq!(pushed, MAX_QUEUE_S as usize);
    assert!(
        matches!(e, SkimError::QueueFull { band: 0, queued_s } if (queued_s - MAX_QUEUE_S).abs() < 1e-9)
    );
    // the refused frames can be recorded as lost, and stepping makes room again
    s.gap(0, Some(16_000)).unwrap();
    let mut got = Vec::new();
    assert!(s.step(&mut got).unwrap());
    s.push(0, &x[..1_600]).unwrap();
    s.finish(&mut got).unwrap();
    assert!(got.iter().any(|e| matches!(
        e.event,
        LiveEvent::Gap {
            lost: Some(16_000),
            ..
        }
    )));
}

/// Calls for bands that do not exist or have ended are refused; a set with an unusable configuration is not made.
#[test]
fn wrong_calls_are_errors() {
    let mut s = set(vec![BandConfig::new("40m", 7_020_000.0, 16_000)], 8, 1);
    assert!(matches!(s.push(1, &[]), Err(SkimError::UnknownBand(1))));
    assert!(matches!(s.gap(2, None), Err(SkimError::UnknownBand(2))));
    assert!(matches!(s.end(3), Err(SkimError::UnknownBand(3))));
    let mut got = Vec::new();
    // nothing queued: no step
    assert!(!s.step(&mut got).unwrap());
    assert!(!s.step_live(0.0, &mut got).unwrap());
    s.end(0).unwrap();
    assert!(matches!(s.push(0, &[]), Err(SkimError::Ended(0))));
    assert!(matches!(s.gap(0, None), Err(SkimError::Ended(0))));
    assert!(s.step(&mut got).unwrap());
    assert!(!s.step(&mut got).unwrap());
    assert!(s.status().bands[0].ended && got.is_empty());
    let cfg = SkimSetConfig::new(Vec::new());
    assert!(matches!(
        SkimSet::new(cfg, model()),
        Err(SkimError::Config(_))
    ));
}
