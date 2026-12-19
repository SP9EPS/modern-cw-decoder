//! T44.19, step 1: what one RTTY decoder costs per track, in cores of a real-time stream (8 kHz audio of one channel, as a track of the band
//! mode would feed it). Measurement, not a gate: run with
//! `cargo test -p cw-rtty --release --test cost -- --ignored --nocapture --test-threads=1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_rtty::{Decision, RttyConfig, RttyDecoder};
use std::time::Instant;

/// `secs` seconds of random-bit FSK (phase continuous) with white noise at 8 kHz around `cfg.center_hz`.
fn fsk(cfg: &RttyConfig, secs: f64, noise: f64, seed: u64) -> Vec<f32> {
    let fs = 8000.0;
    let n = (secs * fs) as usize;
    let mut rng = Rng::from_seed(seed);
    let spb = fs / cfg.baud;
    let (mut phase, mut bit, mut next) = (0.0f64, true, 0.0f64);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        if i as f64 >= next {
            bit = rng.bool(0.5);
            next += spb;
        }
        let f = if bit { cfg.mark_hz() } else { cfg.space_hz() };
        phase += 2.0 * std::f64::consts::PI * f / fs;
        out.push((0.5 * phase.sin() + noise * rng.normal()) as f32);
    }
    out
}

fn cost(cfg: &RttyConfig, audio: &[f32]) -> f64 {
    let t = Instant::now();
    let mut dec = RttyDecoder::new(cfg, Decision::Plain).unwrap();
    let mut out = Vec::new();
    for chunk in audio.chunks(4000) {
        dec.process(chunk, &mut out);
    }
    dec.flush(&mut out);
    t.elapsed().as_secs_f64() / (audio.len() as f64 / 8000.0)
}

#[test]
#[ignore = "measurement"]
fn per_track_cost_of_the_rtty_decoder() {
    for (label, baud, shift) in [
        ("45.45 Bd / 170 Hz", 45.45, 170.0),
        ("50 Bd / 170 Hz", 50.0, 170.0),
        ("75 Bd / 170 Hz", 75.0, 170.0),
        ("45.45 Bd / 425 Hz", 45.45, 425.0),
        ("100 Bd / 850 Hz", 100.0, 850.0),
    ] {
        let cfg = RttyConfig {
            baud,
            shift_hz: shift,
            ..RttyConfig::default()
        };
        let audio = fsk(&cfg, 60.0, 0.05, 7);
        let mut v: Vec<f64> = (0..5).map(|_| cost(&cfg, &audio)).collect();
        v.sort_by(f64::total_cmp);
        println!(
            "RTTY {label}: median {:.5} core per track (min {:.5}, max {:.5})",
            v[2], v[0], v[4]
        );
    }
}
