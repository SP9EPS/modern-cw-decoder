#![cfg(feature = "skimmer")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.30: does the skimmer keep up with the band? The whole path, from the samples of the ADC to the events, on synthetic bands
//! with noise in every window, and the decoders spread over the band or all in one window (a contest: the CW segment of one band
//! is about 100 kHz wide). Measurements (ignored); protocol and thresholds in `docs/QUESTIONS.md` (T44.30).
//!   cargo test -p cw-iq --release --features skimmer --test skimmer_rt -- --ignored --nocapture --test-threads=1
//! `RT_SECS` (seconds of the band, default 10) and `RT_WORKERS` (default 3) change a run; `RT_BEFORE=1`: the gate and the AFC of before T70.6.

use cw_core::rng::Rng;
use cw_iq::live::{Frame, LiveEvent};
use cw_iq::skimmer::{
    channel_offset_hz, BlockTimes, SkimConfig, SkimEvent, SkimmerBand, ADC_DECIM, ADC_RATE,
    BAND_RATE, BLOCK, STEP, WINDOWS, WINDOW_RATE,
};
use cw_iq::trackdec::{load_model, AfcRange};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::f64::consts::PI;
use std::path::Path;
use std::time::Instant;

const CENTRE_HZ: f64 = 7_100_000.0;
/// Noise power per complex sample at the window rate, dB relative to full scale (the scenes of T44.17 and T44.18).
const NOISE_DBFS: f64 = -40.0;
/// Scale of the band in the samples of the ADC (leaves room for the sum of the stations).
const ADC_SCALE: f64 = 0.25;
const TAPS16: usize = 8;
const TAPS10: usize = 8;
/// Threads that make the scene (outside the measured time).
const GEN: usize = 4;

fn env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Low-pass for an interpolation by `l`: `taps · l` coefficients, gain `l`, cut-off half of the input rate times `cut`.
fn interp_taps(l: usize, taps: usize, cut: f64) -> Vec<f32> {
    let n = l * taps;
    let mid = (n as f64 - 1.0) / 2.0;
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let x = i as f64 - mid;
            let fc = cut / (2.0 * l as f64);
            let sinc = if x == 0.0 {
                2.0 * fc
            } else {
                (2.0 * PI * fc * x).sin() / (PI * x)
            };
            let w = 0.42 + 0.5 * (PI * x / mid).cos() + 0.08 * (2.0 * PI * x / mid).cos();
            sinc * w
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s * l as f64) as f32).collect()
}

/// `(window, stations)`: stations are `(offset in the window in Hz, SNR in dB)`.
type Plan = Vec<(usize, Vec<(f64, f64)>)>;

/// A synthetic band as samples of the ADC: noise all over the band and stations in a few windows; made block by block.
struct AdcScene {
    /// Stations of a window without noise, frames at the window rate (split into real and imaginary parts).
    windows: Vec<(usize, Vec<f32>, Vec<f32>)>,
    h16: Vec<f32>,
    h10: Vec<f32>,
    seed: u64,
    rot: Vec<(f32, f32)>,
}

impl AdcScene {
    fn new(plan: &Plan, secs: f64, seed: u64) -> AdcScene {
        let calls = [
            "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
        ];
        let windows = plan
            .iter()
            .map(|(k, st)| {
                let all: Vec<IqStation> = st
                    .iter()
                    .enumerate()
                    .map(|(i, &(offset_hz, snr_db))| IqStation {
                        text: format!("CQ TEST {} {}", calls[i % 8], calls[i % 8]),
                        wpm: 18.0 + (i % 7) as f64 * 3.0,
                        offset_hz,
                        // the noise of the scene is put 100 dB down, the stations keep their level: the noise comes from the ADC
                        snr_db: snr_db + 100.0,
                        start_s: 0.2 * (i % 5) as f64,
                        repeat_gap_s: Some(1.0),
                        carrier: false,
                    })
                    .collect();
                let part = all.len().div_ceil(GEN).max(1);
                let parts: Vec<Vec<Frame>> = std::thread::scope(|s| {
                    let hs: Vec<_> = all
                        .chunks(part)
                        .enumerate()
                        .map(|(p, c)| {
                            s.spawn(move || {
                                render_iq(&IqScene {
                                    seed: seed + (*k * 10 + p) as u64,
                                    sample_rate: WINDOW_RATE,
                                    duration_s: secs + 0.1,
                                    noise_dbfs: NOISE_DBFS - 100.0,
                                    stations: c.to_vec(),
                                })
                            })
                        })
                        .collect();
                    hs.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let n = parts[0].len();
                let (mut re, mut im) = (vec![0.0f32; n], vec![0.0f32; n]);
                for p in &parts {
                    for ((r, i), f) in re.iter_mut().zip(im.iter_mut()).zip(p) {
                        *r += f.0;
                        *i += f.1;
                    }
                }
                (*k, re, im)
            })
            .collect();
        AdcScene {
            windows,
            h16: interp_taps(STEP, TAPS16, 1.0),
            h10: interp_taps(ADC_DECIM, TAPS10, 1.0),
            seed,
            rot: (0..65_536)
                .map(|i| {
                    let a = 2.0 * PI * f64::from(i) / 65_536.0;
                    (a.cos() as f32, a.sin() as f32)
                })
                .collect(),
        }
    }

    /// Samples of block `b` (0.1 s).
    fn block(&self, b: usize) -> Vec<i16> {
        // the band of the block with the samples before it that the second interpolation needs
        let lead = TAPS10;
        let n = BLOCK + lead;
        let first = (b * BLOCK) as i64 - lead as i64;
        let (mut re, mut im) = (vec![0.0f32; n], vec![0.0f32; n]);
        for (k, wr, wi) in &self.windows {
            // the centre of window k is a whole multiple of 1/32 of the band rate: 32 values of the rotation
            let step = channel_offset_hz(*k) / f64::from(BAND_RATE);
            for (i, (r, m)) in re.iter_mut().zip(im.iter_mut()).enumerate() {
                let t = first + i as i64;
                if t < 0 {
                    continue;
                }
                let (q, p) = ((t / STEP as i64) as usize, (t % STEP as i64) as usize);
                let (mut a, mut c) = (0.0f32, 0.0f32);
                for j in 0..TAPS16.min(q + 1) {
                    let h = self.h16[p + j * STEP];
                    a += h * wr[q - j];
                    c += h * wi[q - j];
                }
                let ph = (step * t as f64).rem_euclid(1.0);
                let (co, si) = self.rot[(ph * 65_536.0).round() as usize % 65_536];
                *r += a * co - c * si;
                *m += a * si + c * co;
            }
        }
        let mut noise = Rng::from_seed(self.seed).fork(1000 + b as u64);
        // white noise of the ADC that gives NOISE_DBFS in a window (160 times narrower than the ADC rate)
        let sigma =
            (10f64.powf(NOISE_DBFS / 10.0) * f64::from(ADC_RATE) / f64::from(WINDOW_RATE)).sqrt();
        let osc_step = (CENTRE_HZ / f64::from(ADC_RATE) * 4_294_967_296.0).round() as u32;
        let mut osc = osc_step.wrapping_mul((b * BLOCK * ADC_DECIM) as u32);
        // a sum of four uniform values: standard deviation sqrt(4/12)
        let unif = (sigma * ADC_SCALE * 32_768.0 / (4.0f64 / 12.0).sqrt()) as f32 / 65_536.0;
        let amp = (2.0 * ADC_SCALE * 32_768.0) as f32;
        let mut out = vec![0i16; BLOCK * ADC_DECIM];
        for (i, o) in out.chunks_exact_mut(ADC_DECIM).enumerate() {
            let at = i + lead;
            for (p, o) in o.iter_mut().enumerate() {
                let (mut a, mut c) = (0.0f32, 0.0f32);
                for j in 0..TAPS10 {
                    let h = self.h10[p + j * ADC_DECIM];
                    a += h * re[at - j];
                    c += h * im[at - j];
                }
                let (co, si) = self.rot[(osc >> 16) as usize];
                osc = osc.wrapping_add(osc_step);
                let u = noise.next_u64();
                let s = (u & 0xffff) + ((u >> 16) & 0xffff) + ((u >> 32) & 0xffff) + (u >> 48);
                let v = amp * (a * co - c * si) + (s as f32 - 131_070.0) * unif;
                *o = v.round().clamp(-32_768.0, 32_767.0) as i16;
            }
        }
        out
    }
}

/// CPU seconds of this process so far (`/proc/self/stat`, 10 ms ticks).
fn cpu_s() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

fn rss_mb(field: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

/// FNV-1a of the `Debug` text of the events: two builds or two settings give the same number when their output is the same.
fn fingerprint(ev: &[SkimEvent]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for e in ev {
        for b in format!("{}:{:?}", e.window, e.event).bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// What a run took.
#[derive(Default)]
struct Took {
    wall: f64,
    cpu: f64,
    times: BlockTimes,
    /// Memory (MB) the skimmer added by the end of the input, and the most it added.
    rss: f64,
    peak: f64,
}

fn run(scene: &AdcScene, secs: f64, workers: usize) -> (Took, Vec<SkimEvent>, usize) {
    let mut cfg = SkimConfig::new(CENTRE_HZ);
    cfg.workers = workers;
    if env("RT_BEFORE", 0) == 1 {
        (cfg.afc, cfg.gate_db) = (AfcRange(None), 12.0);
    }
    let model = load_model(Path::new("../../models/cw-v1-s-v7")).unwrap();
    let before = rss_mb("VmRSS:");
    let mut sk = SkimmerBand::new(cfg, model, true).unwrap();
    let mut ev = Vec::new();
    let mut took = Took::default();
    let blocks = (secs * 10.0).round() as usize;
    let mut b = 0usize;
    while b < blocks {
        let made: Vec<Vec<i16>> = std::thread::scope(|s| {
            let hs: Vec<_> = (b..(b + GEN).min(blocks))
                .map(|i| s.spawn(move || scene.block(i)))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        b += made.len();
        for x in &made {
            let (c0, t0) = (cpu_s(), Instant::now());
            sk.push_adc(x, &mut ev).unwrap();
            let d = t0.elapsed().as_secs_f64();
            took.cpu += cpu_s() - c0;
            took.wall += d;
            took.times.steps.push(d);
        }
        drop(made);
        took.rss = rss_mb("VmRSS:") - before;
        took.peak = took.peak.max(took.rss);
    }
    let active = sk.active_tracks();
    sk.finish(&mut ev).unwrap();
    (took, ev, active)
}

fn report(tag: &str, secs: f64, workers: usize, took: &Took, ev: &[SkimEvent], active: usize) {
    let count = |f: &dyn Fn(&LiveEvent) -> bool| ev.iter().filter(|e| f(&e.event)).count();
    let mut s = took.times.steps.clone();
    s.sort_by(f64::total_cmp);
    let delay = took.times.delay();
    println!(
        "RT {tag}: {active} decoders at the end, workers {workers}: wall {:.2} s for {secs} s ({:.2} of real time, sustained {}), CPU {:.2} cores, memory {:.0} MB (most {:.0}); step median {:.0} ms, 95% {:.0} ms, longest {:.0} ms; worst lag {:.2} s, at the end {:.2} s, none over 0.2 s after {:.1} s; opened {}, closed {}, skipped {}, events {}; fingerprint {:#018x}",
        took.wall,
        took.wall / secs,
        took.times
            .sustained()
            .map_or_else(|| "-".into(), |v| format!("{v:.2}")),
        took.cpu / secs,
        took.rss,
        took.peak,
        1e3 * s[s.len() / 2],
        1e3 * s[s.len() * 95 / 100],
        1e3 * s[s.len() - 1],
        delay.worst_s,
        delay.last_s,
        delay.settled_s,
        count(&|e| matches!(e, LiveEvent::Opened { .. })),
        count(&|e| matches!(e, LiveEvent::Closed { .. })),
        count(&|e| matches!(e, LiveEvent::Skipped { .. })),
        ev.len(),
        fingerprint(ev)
    );
}

/// `n` stations between `lo` and `hi` Hz of a window, SNR from 8 to 26 dB.
fn stations(n: usize, lo: f64, hi: f64) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            (
                lo + (i as f64 + 0.5) * (hi - lo) / n as f64,
                8.0 + 18.0 * ((i * 37) % n) as f64 / n as f64,
            )
        })
        .collect()
}

/// The stations of S4, spread over five windows.
fn spread() -> Plan {
    vec![
        (5, stations(110, -90_000.0, 90_000.0)),
        (9, stations(80, -90_000.0, 90_000.0)),
        (12, stations(60, -90_000.0, 90_000.0)),
        (22, stations(30, -90_000.0, 90_000.0)),
        (26, stations(20, -90_000.0, 90_000.0)),
    ]
}

/// A contest: 300 stations in the CW segment of one band (7.000-7.100 MHz), 96% of them in the window centred on 7.1 MHz.
fn contest() -> Plan {
    vec![(0, stations(300, -100_000.0, 0.0))]
}

/// R1: 300 stations spread over the band as in S4, noise everywhere.
#[test]
#[ignore = "measurement"]
fn rt_stations_spread_over_the_band() {
    let (secs, workers) = (env("RT_SECS", 10) as f64, env("RT_WORKERS", 3));
    let scene = AdcScene::new(&spread(), secs, 1);
    let (took, ev, active) = run(&scene, secs, workers);
    report("spread", secs, workers, &took, &ev, active);
}

/// R2: 300 stations in the 100 kHz of one CW segment.
#[test]
#[ignore = "measurement"]
fn rt_a_contest_in_one_window() {
    let (secs, workers) = (env("RT_SECS", 10) as f64, env("RT_WORKERS", 3));
    let scene = AdcScene::new(&contest(), secs, 2);
    let (took, ev, active) = run(&scene, secs, workers);
    report("contest", secs, workers, &took, &ev, active);
}

/// The scene is what it should be: the ADC samples give back the stations at their frequencies and the noise at its level.
#[test]
fn the_scene_of_the_adc_has_the_stations_and_the_noise() {
    use cw_iq::skimmer::{AdcStage, Channelizer};
    use rustfft::num_complex::Complex32;
    let plan: Plan = vec![(3, vec![(12_345.0, 40.0)])];
    let scene = AdcScene::new(&plan, 0.5, 7);
    let (mut adc, mut bank) = (AdcStage::new(CENTRE_HZ).unwrap(), Channelizer::new());
    let mut band = Vec::new();
    for b in 0..5 {
        adc.process(&scene.block(b), &mut band);
    }
    let mut o = [Complex32::new(0.0, 0.0); WINDOWS];
    let (mut w3, mut w7) = (Vec::new(), Vec::new());
    for c in band.chunks_exact(STEP) {
        bank.block(c, &mut o);
        w3.push(o[3]);
        w7.push(o[7]);
    }
    let power = |v: &[Complex32]| {
        v.iter().map(|c| f64::from(c.norm_sqr())).sum::<f64>()
            / v.len() as f64
            / (ADC_SCALE * ADC_SCALE)
    };
    // a window without stations has the noise of the plan (the pass-band of the bank is a little wider than the window rate is dense)
    let db = 10.0 * power(&w7[2000..]).log10();
    assert!((db - NOISE_DBFS).abs() < 1.0, "noise {db} dB");
    // the station: the strongest line of a DFT around its frequency is at 12 345 Hz
    let at = |f: f64| {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, c) in w3.iter().enumerate() {
            let (s, co) = (-2.0 * PI * f * i as f64 / f64::from(WINDOW_RATE)).sin_cos();
            re += f64::from(c.re) * co - f64::from(c.im) * s;
            im += f64::from(c.re) * s + f64::from(c.im) * co;
        }
        re * re + im * im
    };
    let best = (-20..=20)
        .map(|k| 12_345.0 + f64::from(k) * 25.0)
        .max_by(|a, b| at(*a).total_cmp(&at(*b)))
        .unwrap();
    assert!((best - 12_345.0).abs() < 26.0, "station at {best} Hz");
}
