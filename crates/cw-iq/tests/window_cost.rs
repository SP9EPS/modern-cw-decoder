#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.22 step 1 (measurement): where the fixed cost of one 384 kS/s window goes (spectrum rows, detector, the rest of `LiveBand::push`).
//!   cargo test -p cw-iq --release --test window_cost -- --ignored --nocapture --test-threads=1

use cw_core::rng::Rng;
use cw_iq::detect::WideDetector;
use cw_iq::live::{LiveBand, LiveConfig};
use cw_iq::spectrum::{WideSpectrum, USABLE_FRACTION};
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use std::path::PathBuf;
use std::time::Instant;

const RATE: u32 = 384_000;

fn noise(secs: f64) -> Vec<(f32, f32)> {
    let mut rng = Rng::from_seed(2);
    (0..(secs * f64::from(RATE)) as usize)
        .map(|_| ((rng.normal() * 0.007) as f32, (rng.normal() * 0.007) as f32))
        .collect()
}

#[test]
#[ignore = "measurement"]
fn fixed_cost_of_a_window() {
    let secs: f64 = std::env::var("WINDOW_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20.0);
    let x = noise(secs);
    let fs = f64::from(RATE);
    // 1. the spectrum rows alone
    let mut spec = WideSpectrum::new(RATE).unwrap();
    spec.restart(0);
    let t = Instant::now();
    let mut rows = 0u64;
    for c in x.chunks(16_384) {
        spec.process(c, &mut |_, _| rows += 1);
    }
    let a = t.elapsed().as_secs_f64() / secs;
    println!(
        "spectrum rows alone: {a:.4} core ({rows} rows, n {}, hop {})",
        spec.n, spec.hop
    );
    // 2. spectrum + detector
    let mut spec = WideSpectrum::new(RATE).unwrap();
    spec.restart(0);
    let mut det = WideDetector::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs);
    let t = Instant::now();
    for c in x.chunks(16_384) {
        spec.process(c, &mut |s, r| det.push_row(s, r));
    }
    let b = t.elapsed().as_secs_f64() / secs;
    println!("spectrum + detector: {b:.4} core (detector {:.4})", b - a);
    // 3. the whole LiveBand (budget 0: nothing decoded)
    let model = load_model(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(DEFAULT_MODEL_DIR),
    )
    .unwrap();
    let mut cfg = LiveConfig::new(RATE, Some(7_100_000.0));
    cfg.max_tracks = 0;
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut out = Vec::new();
    let t = Instant::now();
    for c in x.chunks(16_384) {
        band.push(c, &mut out).unwrap();
    }
    let c = t.elapsed().as_secs_f64() / secs;
    println!(
        "whole LiveBand, no decoders: {c:.4} core (rest {:.4})",
        c - b
    );
}
