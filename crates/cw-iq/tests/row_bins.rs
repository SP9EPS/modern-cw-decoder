#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC8.4: what the rows with every bin of the spectrum show and what they cost (thresholds Z2 and Z6 in `docs/QUESTIONS.md`, 2026-12-29, written before
//! the measurement).
//!   cargo test --release -p cw-iq --test row_bins -- --nocapture                        (Z6: two stations 40 Hz apart)
//!   cargo test --release -p cw-iq --test row_bins cost -- --ignored --nocapture          (Z2: the thread of the band with and without the bins)

use cw_core::rng::Rng;
use cw_iq::live::{LiveBand, LiveConfig, WaterRow};
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::f64::consts::PI;
use std::path::PathBuf;

fn model() -> std::sync::Arc<cw_decode::Model> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    load_model(&root.join(DEFAULT_MODEL_DIR)).unwrap()
}

const RATE: f64 = 96_000.0;

/// The envelope of PARIS sent again and again from `start` on, with edges of 5 ms: that of P7 in `cw_engine::zoom`, at the rate of the band.
fn keying(wpm: f64, seconds: f64, start: f64) -> Vec<f32> {
    let mut env = vec![0.0f32; (seconds * RATE) as usize];
    let (dot, mut t) = (1.2 / wpm, start);
    while t < seconds {
        for letter in [".--.", ".-", ".-.", "..", "..."] {
            for e in letter.chars() {
                let d = dot * if e == '-' { 3.0 } else { 1.0 };
                let (i, j) = ((t * RATE) as usize, ((t + d + 0.005) * RATE) as usize);
                for (n, v) in env.iter_mut().enumerate().take(j + 1).skip(i) {
                    let s = n as f64 / RATE;
                    let edge = ((s - t) / 0.005)
                        .min((t + d + 0.005 - s) / 0.005)
                        .clamp(0.0, 1.0);
                    *v = (0.5 - 0.5 * (PI * edge).cos()) as f32;
                }
                t += d + dot;
            }
            t += 2.0 * dot;
        }
        t += 4.0 * dot;
    }
    env
}

/// The rows of two equally loud stations `gap` Hz apart, the lower one at `low` Hz.
fn rows_of(a: &[f32], b: &[f32], low: f64, gap: f64, seed: u64) -> Vec<WaterRow> {
    let mut rng = Rng::from_seed(seed);
    let x: Vec<(f32, f32)> = (0..a.len())
        .map(|n| {
            let w = 2.0 * PI * n as f64 / RATE;
            let (p, q) = (w * low, w * (low + gap) + 1.0);
            let (a, b) = (f64::from(a[n]) * 0.05, f64::from(b[n]) * 0.05);
            // the noise of P7 to the hertz: 0.002 in 4 kHz of real sound
            (
                (a * p.cos() + b * q.cos() + 0.007 * rng.normal()) as f32,
                (a * p.sin() + b * q.sin() + 0.007 * rng.normal()) as f32,
            )
        })
        .collect();
    let mut cfg = LiveConfig::new(RATE as u32, None);
    (cfg.row_hz, cfg.row_bins, cfg.max_tracks) = (10.0, true, 1);
    let mut band = LiveBand::new(cfg, model()).unwrap();
    let (mut out, mut rows) = (Vec::new(), Vec::new());
    for c in x.chunks(4096) {
        band.push(c, &mut out).unwrap();
        rows.extend(band.take_rows());
    }
    rows
}

/// Z6: two equally loud stations 40 Hz apart are two traces: a valley of 3 dB between them, in the rows in whose middle both have the key down (as P7).
#[test]
fn two_stations_forty_hertz_apart_are_two_traces() {
    let (gap, bin, half) = (40.0, RATE / 16_384.0, 8192.0);
    let share = |wpm: f64| {
        let seconds = 60.0;
        let (a, b) = (keying(wpm, seconds, 0.0), keying(wpm * 0.93, seconds, 0.41));
        // places between the bins: 0, a quarter, a half and three quarters of one
        let (mut rows, mut seen, mut deep, mut every, mut every_seen) =
            (0u32, 0u32, 0u32, 0u32, 0u32);
        for k in 0..4u32 {
            let low = (700.0 + f64::from(k) / 4.0) * bin;
            for r in rows_of(&a, &b, low, gap, 1 + u64::from(k)) {
                let bins = r.bins.as_ref().unwrap();
                let level = |from: f64, to: f64, most: bool| {
                    let at = |hz: f64| (hz / bin + half).round() as usize;
                    let part = bins.levels[at(low + from)..=at(low + to)].iter();
                    let v = if most { part.max() } else { part.min() };
                    bins.db(*v.unwrap())
                };
                let left = level(-10.0, 5.0, true);
                let right = level(gap - 5.0, gap + 10.0, true);
                let dip = left.min(right) - level(0.0, gap, false);
                every += 1;
                every_seen += u32::from(dip >= 3.0);
                // the middle of the two spectra of the row, 4096 samples apart
                let middle = (r.t_s * RATE) as usize - 2048;
                if a[middle] > 0.9 && b[middle] > 0.9 {
                    rows += 1;
                    seen += u32::from(dip >= 3.0);
                    deep += u32::from(dip >= 6.0);
                }
            }
        }
        let got = f64::from(seen) / f64::from(rows);
        println!(
            "Z6: {wpm} WPM: {seen} of {rows} rows ({got:.3}); a valley of 6 dB in {deep}; of all rows, also between the elements, {every_seen} of {every}"
        );
        (wpm, rows, got)
    };
    let all: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = [18.0, 28.0, 40.0]
            .map(|wpm| s.spawn(move || share(wpm)))
            .into_iter()
            .collect();
        runs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (wpm, rows, got) in all {
        assert!(rows > 200 && got >= 0.95, "{wpm} WPM: {got} of {rows}");
    }
}

/// Nanoseconds on a core that this thread has taken.
fn cpu_ns() -> f64 {
    let s = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    s.split_whitespace().next().unwrap().parse().unwrap()
}

#[test]
#[ignore = "a measurement: prints the cost of the band with and without the bins (Linux)"]
fn cost() {
    let m = model();
    let secs = 20.0;
    for rate in [96_000u32, 192_000, 384_000] {
        let half = f64::from(rate) * 0.45;
        let iq = render_iq(&IqScene {
            seed: 84,
            sample_rate: rate,
            duration_s: secs,
            noise_dbfs: -50.0,
            stations: (0..6)
                .map(|k| IqStation {
                    text: "CQ CQ DE SP5XYZ SP5XYZ K".into(),
                    wpm: 18.0 + 3.0 * f64::from(k),
                    offset_hz: -half + f64::from(k) * half / 3.0 + 137.0,
                    snr_db: 20.0,
                    start_s: 0.5,
                    repeat_gap_s: Some(1.0),
                    carrier: false,
                })
                .collect(),
        });
        let run = |bins: bool| {
            let mut cfg = LiveConfig::new(rate, None);
            (cfg.row_hz, cfg.row_bins) = (10.0, bins);
            let mut band = LiveBand::new(cfg, m.clone()).unwrap();
            let mut out = Vec::new();
            let t = cpu_ns();
            for c in iq.chunks(4096) {
                band.push(c, &mut out).unwrap();
                drop(band.take_rows());
            }
            (cpu_ns() - t) / 1e9 / secs * 100.0
        };
        run(true);
        // in pairs, so that what the machine does besides falls on both
        let pairs: Vec<(f64, f64)> = (0..7)
            .map(|i| match i % 2 {
                0 => (run(false), run(true)),
                _ => {
                    let with = run(true);
                    (run(false), with)
                }
            })
            .collect();
        let mid = |f: &dyn Fn(&(f64, f64)) -> f64| {
            let mut v: Vec<f64> = pairs.iter().map(f).collect();
            v.sort_by(f64::total_cmp);
            (v[v.len() / 2], v[0], v[v.len() - 1])
        };
        let (before, with, more) = (mid(&|p| p.0), mid(&|p| p.1), mid(&|p| p.1 - p.0));
        println!(
            "Z2: {rate} Hz: without {:.2} % of a core, with {:.2} %; more: median {:.2} (from {:.2} to {:.2})",
            before.0, with.0, more.0, more.1, more.2
        );
    }
}
