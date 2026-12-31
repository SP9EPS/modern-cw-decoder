#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.36: the band mode lowers its number of decoders by itself while the computer cannot keep up.

mod common;

use common::{receiver, texts, wait, wait_ended, Step, CENTER};
use cw_iq::live::{CloseReason, LiveConfig, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sdr::band::BandRunner;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::Path;

const RATE: u32 = 96_000;
/// Configured decoders: above the floor of the governor (32), so there is room to cut.
const MAX: usize = 48;
const BLOCK: usize = RATE as usize / 10;

/// 48 strong stations, 12 s.
fn crowded() -> Vec<cw_sdr::Frame> {
    let stations = (0..48)
        .map(|k| IqStation {
            text: "CQ TEST DL1ABC DL1ABC".into(),
            wpm: 24.0,
            offset_hz: -36_000.0 + 1500.0 * f64::from(k) + 137.0,
            snr_db: 20.0,
            start_s: 0.1 * f64::from(k % 5),
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    render_iq(&IqScene {
        seed: 36,
        sample_rate: RATE,
        duration_s: 12.0,
        noise_dbfs: -45.0,
        stations,
    })
}

fn runner(rx: cw_sdr::Receiver) -> BandRunner {
    let model = load_model(Path::new("../../models/cw-v1-s-v7")).unwrap();
    let mut cfg = LiveConfig::new(RATE, Some(CENTER));
    cfg.max_tracks = MAX;
    BandRunner::with_workers(rx, cfg, Some(model), 0).unwrap()
}

#[test]
fn a_late_decoding_cuts_the_budget_and_the_weakest_tracks_go() {
    let steps = vec![
        Step::Frames(crowded()),
        Step::Gap(96_000),
        Step::Retune(CENTER + 10_000.0),
        Step::Frames(vec![(0.0, 0.0); BLOCK]),
    ];
    let mut r = runner(receiver(steps, RATE, false, None));
    wait_ended(&mut r);
    assert_eq!((r.max_tracks(), r.budget()), (MAX, MAX));
    let mut ev = Vec::new();
    // nothing was taken yet: the delay is the whole script; a block is taken, then the clock goes on
    let (mut now, mut shed_at_budget) = (0.0, None);
    loop {
        let n = r.pump(BLOCK, &mut ev);
        now += 0.2;
        r.regulate(now);
        if shed_at_budget.is_none()
            && ev.iter().any(|e| {
                matches!(
                    e,
                    LiveEvent::Closed {
                        reason: CloseReason::Shed,
                        ..
                    }
                )
            })
        {
            shed_at_budget = Some(r.budget());
        }
        if n == 0 {
            break;
        }
    }
    let shed_at = shed_at_budget.expect("decoders were taken away");
    assert!(shed_at < MAX, "{shed_at}");
    // 12 s of delay at first, then less and less: cut every 2 s of this clock, and held once the delay is small
    assert!((32..MAX).contains(&r.budget()), "{}", r.budget());
    let lost = r.receiver().counters().snapshot();
    // the gap of the script is the only loss: none comes from the slow reading
    assert_eq!((lost.lost_frames, lost.ring_drops), (96_000, 0));
    // the budget stays over the gap and the retune, and is not given back within a minute
    let held = r.budget();
    r.regulate(now + 30.0);
    assert_eq!(r.budget(), held);
    r.finish(&mut ev).unwrap();
}

#[test]
fn without_delay_the_regulator_changes_nothing() {
    let run = |regulate: bool| {
        let frames = crowded();
        let steps: Vec<Step> = frames
            .chunks(BLOCK)
            .map(|c| Step::Frames(c.to_vec()))
            .collect();
        let count = steps.len();
        let (let_go, gate) = std::sync::mpsc::channel();
        let mut r = runner(receiver(steps, RATE, false, Some(gate)));
        let mut ev = Vec::new();
        let mut taken = 0;
        for k in 0..count {
            let_go.send(()).unwrap();
            let due = BLOCK.min(frames.len() - taken);
            wait(|| r.receiver().waiting_frames() >= due);
            taken += r.pump(BLOCK, &mut ev);
            if regulate {
                r.regulate(0.1 * k as f64);
                assert_eq!(r.budget(), MAX);
            }
        }
        assert_eq!(taken, frames.len());
        r.finish(&mut ev).unwrap();
        texts(&ev)
    };
    let free = run(false);
    assert!(free.len() > 100, "{}", free.len());
    assert_eq!(free, run(true));
}

#[test]
fn a_file_is_never_regulated() {
    let mut r = runner(receiver(vec![Step::Frames(crowded())], RATE, true, None));
    wait_ended(&mut r);
    assert!(r.receiver().is_lossless());
    assert!(r.receiver().waiting_frames() > 10 * BLOCK);
    for k in 0..100 {
        r.regulate(f64::from(k));
    }
    assert_eq!(r.budget(), MAX);
}
