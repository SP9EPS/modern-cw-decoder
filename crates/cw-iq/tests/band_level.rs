#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.46d: the noise of a whole band.

use cw_core::rng::Rng;
use cw_iq::band_level::BandLevel;
use std::f64::consts::TAU;

/// `s` seconds of white noise of the density `density` (power per hertz) at `rate`, with `stations` strong carriers in the band.
fn sound(rate: u32, s: f64, density: f64, stations: usize, seed: u64) -> Vec<(f32, f32)> {
    let mut rng = Rng::from_seed(seed);
    let sigma = (density * f64::from(rate) / 2.0).sqrt();
    (0..(s * f64::from(rate)) as usize)
        .map(|k| {
            let t = k as f64 / f64::from(rate);
            let (mut i, mut q) = (sigma * rng.normal(), sigma * rng.normal());
            for n in 0..stations {
                // 500 Hz apart, 40 dB over the noise of 2.4 kHz each
                let a = (density * 2400.0 * 1e4).sqrt();
                let (sin, cos) = (TAU * ((700.0 + 500.0 * n as f64) * t).fract()).sin_cos();
                i += a * cos;
                q += a * sin;
            }
            (i as f32, q as f32)
        })
        .collect()
}

fn usual(rate: u32, frames: &[(f32, f32)], piece: usize) -> f64 {
    let mut b = BandLevel::new(rate).unwrap();
    frames.chunks(piece).for_each(|p| b.hear(p));
    b.usual().unwrap()
}

fn db(a: f64, b: f64) -> f64 {
    10.0 * (a / b).log10()
}

#[test]
fn the_same_density_reads_the_same_at_every_rate_and_stations_do_not_change_it() {
    let reference = usual(48_000, &sound(48_000, 2.0, 1e-9, 0, 1), 4096);
    for rate in [8_000, 48_000, 250_000] {
        let quiet = sound(rate, 2.0, 1e-9, 0, 2);
        assert!(
            db(usual(rate, &quiet, 4096), reference).abs() < 0.5,
            "{rate}"
        );
        let short = BandLevel::new(rate)
            .unwrap()
            .of(&quiet[..(rate as usize / 10).max(4096)]);
        assert!(db(short.unwrap(), reference).abs() < 1.5, "{rate}");
    }
    let busy = sound(48_000, 2.0, 1e-9, 8, 2);
    assert!(db(usual(48_000, &busy, 4096), reference).abs() < 1.0);
}

#[test]
fn the_size_of_the_pieces_does_not_matter_and_one_second_is_needed() {
    let x = sound(48_000, 3.0, 1e-9, 1, 3);
    let whole = usual(48_000, &x, x.len());
    for piece in [1, 333, 1024, 50_000] {
        assert_eq!(
            usual(48_000, &x, piece).to_bits(),
            whole.to_bits(),
            "{piece}"
        );
    }
    let mut b = BandLevel::new(48_000).unwrap();
    b.hear(&x[..47_999]);
    assert!(b.usual().is_none());
    b.hear(&x[47_999..48_000]);
    assert!(b.usual().is_some());
}

#[test]
fn scaled_taken_over_and_forgotten() {
    let mut b = BandLevel::new(48_000).unwrap();
    b.hear(&sound(48_000, 2.0, 1e-9, 0, 4));
    let was = b.usual().unwrap();
    b.scale(100.0);
    assert!(db(b.usual().unwrap(), was) > 19.99);
    let mut other = BandLevel::new(96_000).unwrap();
    other.take_over(&b);
    assert_eq!(other.usual(), b.usual());
    other.forget();
    assert!(other.usual().is_none());
}
