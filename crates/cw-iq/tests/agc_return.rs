#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.46d: the automatic gain goes to another level of its input at once.

use cw_core::rng::Rng;
use cw_iq::listen::{Agc, LISTEN_RATE};

/// Noise, and from 1 s on a keyed tone 30 dB over it.
fn sound(s: f64) -> Vec<f32> {
    let mut rng = Rng::from_seed(5);
    (0..(s * f64::from(LISTEN_RATE)) as usize)
        .map(|k| {
            let t = k as f64 / f64::from(LISTEN_RATE);
            let on = t > 1.0 && (t / 0.1) as u64 % 4 < 3;
            let tone = (std::f64::consts::TAU * (700.0 * t).fract()).sin();
            (0.001 * rng.normal() + if on { 0.045 * tone } else { 0.0 }) as f32
        })
        .collect()
}

/// The output when everything from `at` samples on is `r` times as loud, with the gain told of it (`told`) or not.
fn heard(x: &[f32], at: usize, r: f32, told: bool) -> Vec<f32> {
    let mut agc = Agc::new();
    let (mut a, mut b) = (
        x[..at].to_vec(),
        x[at..].iter().map(|v| v * r).collect::<Vec<_>>(),
    );
    agc.process(&mut a);
    if told {
        agc.scale(f64::from(r));
    }
    agc.process(&mut b);
    a.extend(b);
    a
}

#[test]
fn a_scaled_gain_goes_on_as_if_the_level_had_not_changed() {
    let x = sound(8.0);
    // at a border of a block and inside one (in the first block the gain has a limit of its own, whatever the level)
    for at in [2000, 16_000, 33_333] {
        let same = heard(&x, at, 1.0, false);
        for r in [10.0, 3.16, 0.1] {
            let told = heard(&x, at, r, true);
            let worst = (same.iter().zip(&told)).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(worst < 1e-4, "at {at}, {r} times: {worst}");
        }
    }
    // without being told it is another sound
    let not = heard(&x, 33_333, 10.0, false);
    assert!(not
        .iter()
        .zip(heard(&x, 33_333, 1.0, false))
        .any(|(a, b)| (a - b).abs() > 0.1));
}
