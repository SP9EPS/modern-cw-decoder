#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Property tests for cw-dsp (Q2): seeds 0..N, failures report the seed.

use cw_core::consts::WARMUP_FRAMES;
use cw_core::decoder::FeatFrame;
use cw_core::rng::Rng;
use cw_dsp::channel::Channel;
use cw_dsp::channelizer::{Channelizer, Cplx};
use cw_dsp::features::FeatureExtractor;
use cw_dsp::resample::Resampler;
use cw_dsp::spectrum::SpectrumAnalyzer;
use cw_testkit::random_blocks;
use std::f64::consts::PI;

const N: u64 = 50;

/// Noise plus 1-3 tones at 8 kHz.
fn signal(seed: u64, secs: f64) -> Vec<f32> {
    signal_near(seed, secs, 600.0)
}

/// Like `signal`, plus a tone within +-40 Hz of `f0` so the channel sees a signal.
fn signal_near(seed: u64, secs: f64, f0: f64) -> Vec<f32> {
    gen_signal(seed, secs, 8000.0, Some(f0))
}

fn signal_fs(seed: u64, secs: f64, fs: f64) -> Vec<f32> {
    gen_signal(seed, secs, fs, None)
}

fn gen_signal(seed: u64, secs: f64, fs: f64, near: Option<f64>) -> Vec<f32> {
    let mut rng = Rng::from_seed(seed);
    let sigma = rng.range(0.02, 0.2);
    let mut tones: Vec<(f64, f64)> = (0..rng.int_range(1, 4))
        .map(|_| (rng.range(300.0, 2500.0), rng.range(0.02, 0.3)))
        .collect();
    if let Some(f0) = near {
        tones.push((f0 + rng.range(-40.0, 40.0), rng.range(0.1, 0.3)));
    }
    (0..(secs * fs) as usize)
        .map(|n| {
            let t = n as f64 / fs;
            let mut v = sigma * rng.normal();
            for (f, a) in &tones {
                v += a * (2.0 * PI * f * t).sin();
            }
            v as f32
        })
        .collect()
}

fn feed<T, O: Clone>(
    x: &[f32],
    seed: u64,
    mut proc: impl FnMut(&[f32], &mut Vec<O>) -> T,
) -> Vec<O> {
    let mut out = Vec::new();
    for b in random_blocks(x, 1500, seed) {
        proc(b, &mut out);
    }
    out
}

#[test]
fn block_independence_random_splits() {
    let rates = [8000u32, 12000, 16000, 22050, 44100, 48000, 96000];
    let mut afc_moved = 0;
    for seed in 0..N {
        let f0 = 400.0 + 10.0 * seed as f64;
        let x8 = signal_near(seed, 4.0, f0);
        // Resampler
        let fs = rates[(seed % 7) as usize];
        let xin = signal_fs(seed, 0.5, f64::from(fs));
        let mut r = Resampler::new(fs).unwrap();
        let mut whole = Vec::new();
        r.process(&xin, &mut whole);
        let mut r = Resampler::new(fs).unwrap();
        let split = feed(&xin, seed, |b, o| r.process(b, o));
        assert_eq!(whole, split, "resampler seed {seed} fs {fs}");
        // Channelizer
        let mut c = Channelizer::new(f0);
        let mut whole: Vec<Cplx> = Vec::new();
        c.process(&x8, &mut whole);
        let mut c = Channelizer::new(f0);
        let split = feed(&x8, seed, |b, o| c.process(b, o));
        assert_eq!(whole, split, "channelizer seed {seed}");
        // FeatureExtractor (blocks of baseband)
        let mut fx = FeatureExtractor::new();
        let mut whole_f: Vec<FeatFrame> = Vec::new();
        fx.process(&whole, &mut whole_f);
        let mut fx = FeatureExtractor::new();
        let mut split_f: Vec<FeatFrame> = Vec::new();
        let mut rng = Rng::from_seed(seed);
        let mut pos = 0;
        while pos < whole.len() {
            let end = (pos + rng.int_range(1, 100) as usize).min(whole.len());
            fx.process(&whole[pos..end], &mut split_f);
            pos = end;
        }
        assert_eq!(whole_f, split_f, "features seed {seed}");
        // SpectrumAnalyzer
        let rows = |blocks: Vec<&[f32]>| {
            let mut a = SpectrumAnalyzer::new();
            let mut v: Vec<Vec<f32>> = Vec::new();
            for b in blocks {
                a.process(b, &mut |_, p| v.push(p.to_vec()));
            }
            v
        };
        assert_eq!(
            rows(vec![&x8]),
            rows(random_blocks(&x8, 1500, seed)),
            "spectrum seed {seed}"
        );
        // Channel with and without AFC
        for afc in [false, true] {
            let mut ch = Channel::new(f0, afc);
            let mut whole_c = Vec::new();
            ch.process(&x8, &mut whole_c);
            let mut ch2 = Channel::new(f0, afc);
            let split_c = feed(&x8, seed, |b, o| ch2.process(b, o));
            assert_eq!(whole_c, split_c, "channel seed {seed} afc {afc}");
            assert_eq!(
                ch.freq_hz().to_bits(),
                ch2.freq_hz().to_bits(),
                "seed {seed}"
            );
            if afc && (ch.freq_hz() - f0).abs() > 0.5 {
                afc_moved += 1;
            }
        }
    }
    assert!(
        afc_moved >= N / 4,
        "AFC moved in only {afc_moved} seeds: test would be vacuous"
    );
}

fn features(x: &[f32], f0: f64) -> Vec<FeatFrame> {
    let mut ch = Channel::new(f0, false);
    let mut out = Vec::new();
    ch.process(x, &mut out);
    out
}

#[test]
fn features_are_in_range_and_finite() {
    for seed in 0..N {
        let f = features(&signal(seed, 3.0), 600.0);
        for fr in &f {
            assert!(
                fr.iter()
                    .all(|v| v.is_finite() && (-0.75..=3.0).contains(v)),
                "seed {seed}"
            );
        }
    }
}

#[test]
fn features_invariant_to_gain() {
    for seed in 0..N {
        let x = signal(seed, 4.0);
        let g = Rng::from_seed(seed).fork(7).range(0.01, 10.0) as f32;
        let y: Vec<f32> = x.iter().map(|v| v * g).collect();
        let (a, b) = (features(&x, 600.0), features(&y, 600.0));
        for (i, (fa, fb)) in a.iter().zip(&b).enumerate().skip(WARMUP_FRAMES as usize) {
            for j in 0..23 {
                assert!(
                    (fa[j] - fb[j]).abs() <= 0.01,
                    "seed {seed} frame {i} feat {j} gain {g}"
                );
            }
        }
    }
}

#[test]
fn features_shift_with_time() {
    for seed in 0..N {
        let x = signal(seed, 5.0);
        let mut y = vec![0.0f32; 32];
        y.extend_from_slice(&x);
        let (a, b) = (features(&x, 600.0), features(&y, 600.0));
        let (mut ok, mut total) = (0, 0);
        for i in WARMUP_FRAMES as usize..a.len() - 1 {
            for j in 0..23 {
                total += 1;
                if (b[i + 1][j] - a[i][j]).abs() <= 0.1 {
                    ok += 1;
                }
            }
        }
        assert!(
            f64::from(ok) / f64::from(total) >= 0.99,
            "seed {seed}: {ok}/{total}"
        );
    }
}

#[test]
fn channelizer_is_linear() {
    for seed in 0..N {
        let a = signal(seed, 1.0);
        let b = signal(seed + 1000, 1.0);
        let s: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
        let run = |x: &[f32]| {
            let mut c = Channelizer::new(700.0);
            let mut o = Vec::new();
            c.process(x, &mut o);
            o
        };
        let (ca, cb, cs) = (run(&a), run(&b), run(&s));
        for i in 0..cs.len() {
            assert!((cs[i].0 - ca[i].0 - cb[i].0).abs() < 1e-5, "seed {seed}");
            assert!((cs[i].1 - ca[i].1 - cb[i].1).abs() < 1e-5, "seed {seed}");
        }
    }
}
