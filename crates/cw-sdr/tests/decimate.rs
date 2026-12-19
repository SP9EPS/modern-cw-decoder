#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The input decimator (T44.4): thresholds P1a-P1e of `docs/QUESTIONS.md`, entry "T44.4: progi P1".

use cw_sdr::decimate::{kaiser_lowpass, DecimateError, Decimator};
use cw_sdr::Frame;
use std::f64::consts::TAU;
use std::time::Instant;

fn tone(rate: f64, f: f64, n: usize, amp: f64) -> Vec<Frame> {
    (0..n)
        .map(|k| {
            let ph = TAU * ((f * k as f64 / rate).fract());
            ((amp * ph.cos()) as f32, (amp * ph.sin()) as f32)
        })
        .collect()
}

fn run(d: &mut Decimator, x: &[Frame]) -> Vec<Frame> {
    let mut out = Vec::new();
    d.process(x, &mut out);
    out
}

/// Amplitude of the strongest component of `y` after dropping the start-up part: mean of y * exp(-j 2 pi g k / fo)
/// at the frequency `g` the tone lands on after folding.
fn amplitude_at(y: &[Frame], fo: f64, g: f64) -> f64 {
    let y = &y[y.len() / 4..];
    let (mut sr, mut si) = (0.0, 0.0);
    for (k, &(i, q)) in y.iter().enumerate() {
        let (s, c) = (-TAU * (g * k as f64 / fo).fract()).sin_cos();
        sr += f64::from(i) * c - f64::from(q) * s;
        si += f64::from(i) * s + f64::from(q) * c;
    }
    (sr * sr + si * si).sqrt() / y.len() as f64
}

/// Where a tone at `f` (Hz) lands, folded into -fo/2..fo/2.
fn folded(f: f64, fo: f64) -> f64 {
    let mut g = f % fo;
    if g > fo / 2.0 {
        g -= fo;
    }
    if g < -fo / 2.0 {
        g += fo;
    }
    g
}

fn check_rates(fi: u32, fo: u32) {
    let (fin, fout) = (f64::from(fi), f64::from(fo));
    let d = f64::from(fi / fo);
    let n = (fi as usize / 30).max(20_000);
    // P1a: everything that would fold into the useful band is at least 80 dB down
    let mut worst: f64 = 0.0;
    let steps = 24;
    for k in 1..=(d as usize / 2) {
        for s in 0..=steps {
            let g = (f64::from(s) / f64::from(steps) * 2.0 - 1.0) * 0.4 * fout;
            for sign in [1.0, -1.0] {
                let f = sign * (k as f64 * fout) + g;
                if f.abs() >= fin / 2.0 - 1.0 {
                    continue;
                }
                let mut dec = Decimator::new(fi, fo).unwrap();
                let y = run(&mut dec, &tone(fin, f, n, 1.0));
                worst = worst.max(amplitude_at(&y, fout, folded(f, fout)));
            }
        }
    }
    assert!(
        worst <= 1e-4,
        "{fi}->{fo}: alias level {worst:e} (80 dB = 1e-4)"
    );
    // P1b: flat in the useful band
    let (mut lo, mut hi) = (f64::MAX, 0.0f64);
    for s in 0..=20 {
        let f = (f64::from(s) / 10.0 - 1.0) * 0.4 * fout;
        let mut dec = Decimator::new(fi, fo).unwrap();
        let y = run(&mut dec, &tone(fin, f, n, 1.0));
        let a = amplitude_at(&y, fout, f);
        lo = lo.min(a);
        hi = hi.max(a);
    }
    assert!(
        lo >= 0.98855 && hi <= 1.01158,
        "{fi}->{fo}: gain {lo}..{hi}"
    );
    println!(
        "{fi}->{fo}: alias {:.1} dB, gain {:.4}..{:.4}",
        20.0 * worst.max(1e-12).log10(),
        lo,
        hi
    );
}

#[test]
fn aliases_are_80_db_down_and_the_useful_band_is_flat_2_4_msps_to_240_khz() {
    check_rates(2_400_000, 240_000);
}

#[test]
fn aliases_are_80_db_down_and_the_useful_band_is_flat_2_5_msps_to_100_khz() {
    check_rates(2_500_000, 100_000);
}

#[test]
fn aliases_are_80_db_down_and_the_useful_band_is_flat_192_khz_to_48_khz() {
    check_rates(192_000, 48_000);
}

#[test]
fn only_whole_factors_without_huge_primes_are_accepted() {
    assert!(matches!(
        Decimator::new(1_000_000, 384_000),
        Err(DecimateError::NotWhole(..))
    ));
    assert!(matches!(
        Decimator::new(0, 48_000),
        Err(DecimateError::NotWhole(..))
    ));
    assert!(matches!(
        Decimator::new(48_000, 0),
        Err(DecimateError::NotWhole(..))
    ));
    assert!(matches!(
        Decimator::new(97 * 4000, 4000),
        Err(DecimateError::TooCoarse(97))
    ));
    let d = Decimator::new(2_400_000, 240_000).unwrap();
    assert_eq!((d.ratio(), d.out_rate()), (10, 240_000));
    // a ratio of 1 passes the frames unchanged
    let mut same = Decimator::new(96_000, 96_000).unwrap();
    let x = tone(96_000.0, 1000.0, 100, 0.5);
    assert_eq!(run(&mut same, &x), x);
    assert_eq!(same.delay_frames(), 0.0);
}

#[test]
fn the_output_is_the_same_for_any_cut_of_the_input() {
    let x = tone(2_400_000.0, 31_000.0, 60_000, 0.7);
    let want = run(&mut Decimator::new(2_400_000, 240_000).unwrap(), &x);
    assert!(want.len() > 5000);
    for sizes in [&[1usize][..], &[7, 1000, 3], &[4096], &[59_999]] {
        let mut d = Decimator::new(2_400_000, 240_000).unwrap();
        let (mut got, mut pos, mut k) = (Vec::new(), 0, 0);
        while pos < x.len() {
            let n = sizes[k % sizes.len()].min(x.len() - pos);
            d.process(&x[pos..pos + n], &mut got);
            pos += n;
            k += 1;
        }
        assert_eq!(got, want, "cut {sizes:?}");
    }
}

#[test]
fn the_output_matches_the_python_reference() {
    let inp = cw_testkit::read_f32("testdata/golden/sdr_decim_input.f32");
    let want = cw_testkit::read_f32("testdata/golden/sdr_decim_expected.f32");
    let x: Vec<Frame> = inp
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (c[0], c[1]))
        .collect();
    let y = run(&mut Decimator::new(2_400_000, 240_000).unwrap(), &x);
    assert_eq!(y.len() * 2, want.len());
    let worst = y
        .iter()
        .zip(want.as_chunks::<2>().0.iter())
        .map(|(a, b)| f64::from((a.0 - b[0]).abs().max((a.1 - b[1]).abs())))
        .fold(0.0, f64::max);
    println!("P1d: worst difference {worst:e}");
    assert!(worst <= 1e-5, "{worst:e}");
}

#[test]
fn the_delay_is_the_group_delay_of_the_filters() {
    // an impulse at input frame 3000: the output peak sits where the delay says
    let mut x = vec![(0.0f32, 0.0f32); 8000];
    x[3000] = (1.0, 0.0);
    let mut d = Decimator::new(2_400_000, 240_000).unwrap();
    let y = run(&mut d, &x);
    let peak = y
        .iter()
        .enumerate()
        .max_by(|a, b| a.1 .0.abs().total_cmp(&b.1 .0.abs()))
        .unwrap()
        .0;
    // output k describes input position k * ratio + delay (valid convolution: window starts at k * ratio)
    let at = peak as f64 * f64::from(d.ratio());
    let expect = 3000.0 - d.delay_frames();
    assert!(
        (at - expect).abs() <= f64::from(d.ratio()),
        "peak window starts at {at}, expected {expect}"
    );
}

#[test]
fn the_kaiser_design_is_symmetric_with_unit_gain() {
    let h = kaiser_lowpass(480_000.0, 96_000.0, 144_000.0, 90.0);
    assert_eq!(h.len() % 2, 1);
    assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    assert!(h
        .iter()
        .zip(h.iter().rev())
        .all(|(a, b)| (a - b).abs() < 1e-15));
}

/// P1c: one second of a 2.4 MS/s stream costs at most 150 ms of one core.
#[test]
fn a_second_of_2_4_msps_costs_at_most_a_seventh_of_a_core() {
    let x = tone(2_400_000.0, 12_345.0, 2_400_000, 0.5);
    let mut best = f64::MAX;
    let mut single = f64::MAX;
    for _ in 0..3 {
        let mut d = Decimator::new(2_400_000, 240_000).unwrap();
        let mut out = Vec::with_capacity(250_000);
        let t0 = Instant::now();
        for block in x.chunks(16_384) {
            d.process(block, &mut out);
        }
        best = best.min(t0.elapsed().as_secs_f64());
        assert!((239_000..=240_000).contains(&out.len()), "{}", out.len());
    }
    for _ in 0..3 {
        let mut d = Decimator::single_stage(2_400_000, 240_000).unwrap();
        let mut out = Vec::with_capacity(250_000);
        let t0 = Instant::now();
        for block in x.chunks(16_384) {
            d.process(block, &mut out);
        }
        single = single.min(t0.elapsed().as_secs_f64());
    }
    println!(
        "P1c: cascade {:.1} ms, single stage {:.1} ms per second of stream",
        best * 1000.0,
        single * 1000.0
    );
    assert!(best <= 0.150, "{:.1} ms", best * 1000.0);
}
