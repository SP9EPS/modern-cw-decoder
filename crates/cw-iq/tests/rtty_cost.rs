#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.19, step 1 (measurement; the thresholds R1-R7 for the code that follows are in `docs/QUESTIONS.md`): what the audio of one track costs
//! (the converter of the band to 8 kHz audio) and how that compares with the RTTY decoder (`crates/cw-rtty/tests/cost.rs`).
//!   cargo test -p cw-iq --release --test rtty_cost -- --ignored --nocapture --test-threads=1

use cw_iq::ddc::Ddc;
use std::time::Instant;

const RATE: u32 = 384_000;

/// Cost of one converter, in cores of a real-time stream of `RATE` frames per second (60 s of input, median of 3).
#[test]
#[ignore = "measurement"]
fn converter_cost_per_track() {
    let n = RATE as usize * 20;
    let x: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let p = 0.07 * i as f32;
            (
                0.1 * p.cos() + 0.01 * ((i * 7919) % 101) as f32 / 101.0,
                0.1 * p.sin(),
            )
        })
        .collect();
    let mut v = Vec::new();
    for _ in 0..3 {
        let mut ddc = Ddc::new(RATE, 12_345.0, 2_000.0, 600.0, 1.0).unwrap();
        let mut out = Vec::new();
        let t = Instant::now();
        for c in x.chunks(16_384) {
            ddc.process(c, &mut out);
            out.clear();
        }
        v.push(t.elapsed().as_secs_f64() / (n as f64 / f64::from(RATE)));
    }
    v.sort_by(f64::total_cmp);
    println!(
        "converter (384 kS/s -> 8 kHz audio): median {:.5} core per track",
        v[1]
    );
}
