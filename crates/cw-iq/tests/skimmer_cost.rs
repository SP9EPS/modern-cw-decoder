#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.17: the cost of a skimmer of the whole RX888 band on 4 cores (thresholds K1-K6 in `docs/QUESTIONS.md`, 2026-12-11, written before the
//! measurement). A prototype in a test, not product code.
//!   cargo test -p cw-iq --release --test skimmer_cost window -- --ignored --nocapture      (K1, K5: one window of 384 kS/s, N stations)
//!   cargo test -p cw-iq --release --test skimmer_cost parallel -- --ignored --nocapture    (K4: four windows at once)
//!   cargo test -p cw-iq --release --test skimmer_cost frontend -- --ignored --nocapture    (K2: 16-channel polyphase filter bank at 6.144 MS/s)

use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use rustfft::{num_complex::Complex32, FftPlanner};
use std::path::Path;
use std::time::Instant;

const RATE: u32 = 384_000;

fn scene(n: usize, secs: f64, seed: u64) -> IqScene {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let stations = (0..n)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            offset_hz: -180_000.0 + k as f64 * (360_000.0 / n as f64) + 137.0,
            snr_db: 14.0,
            start_s: 0.2 * (k % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    IqScene {
        seed,
        sample_rate: RATE,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations,
    }
}

fn model() -> std::sync::Arc<cw_decode::Model> {
    load_model(Path::new("../../models/cw-v1-s-v6")).unwrap()
}

fn rss_mb() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

/// Runs one window over `iq`; returns (seconds taken, opened, active at the end of the input, the RSS growth in MB).
fn run_window(iq: &[(f32, f32)], model: std::sync::Arc<cw_decode::Model>) -> (f64, usize, usize) {
    let mut cfg = LiveConfig::new(RATE, Some(7_010_000.0));
    // the default stops at 32 tracks (the product limit, R3); the first run of this test measured only 32 tracks for N > 32
    cfg.max_tracks = std::env::var("MAX_TRACKS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000);
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut ev = Vec::new();
    let t0 = Instant::now();
    for b in iq.chunks(4096) {
        band.push(b, &mut ev).unwrap();
    }
    let active = band.active_tracks();
    band.finish(&mut ev).unwrap();
    let t = t0.elapsed().as_secs_f64();
    let opened = ev
        .iter()
        .filter(|e| matches!(e, LiveEvent::Opened { .. }))
        .count();
    (t, opened, active)
}

#[test]
#[ignore]
fn window() {
    let secs: f64 = std::env::var("SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    let m = model();
    let base = rss_mb();
    println!("K1/K5 window 384 kS/s, {secs} s of stream, base RSS {base:.0} MB");
    for n in [16usize, 64, 128, 256] {
        let iq = render_iq(&scene(n, secs, 7));
        let before = rss_mb();
        let (t, opened, active) = run_window(&iq, m.clone());
        let after = rss_mb();
        println!(
            "N={n:4}  time {t:7.2} s for {secs} s of stream = {:6.1} % of a core ({:.3} core-s per stream-s); opened {opened}, decoded at the end {active}; RSS before {before:.0} after {after:.0} MB (data {:.0} MB)",
            t / secs * 100.0,
            t / secs,
            iq.len() as f64 * 8.0 / 1e6
        );
    }
}

#[test]
#[ignore]
fn parallel() {
    let secs: f64 = std::env::var("SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    let per = 64usize; // stations per window
    let m = model();
    let iqs: Vec<Vec<(f32, f32)>> = (0..4)
        .map(|k| render_iq(&scene(per, secs, 11 + k)))
        .collect();
    let (alone, opened_alone, _) = run_window(&iqs[0], m.clone());
    println!("K4 one window alone (N={per}): {alone:.2} s, opened {opened_alone}");
    let t0 = Instant::now();
    let results: Vec<(f64, usize, usize)> = std::thread::scope(|s| {
        let hs: Vec<_> = iqs
            .iter()
            .map(|iq| {
                let m = m.clone();
                s.spawn(move || run_window(iq, m))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let wall = t0.elapsed().as_secs_f64();
    for (k, (t, o, a)) in results.iter().enumerate() {
        println!(
            "  thread {k}: {t:.2} s ({:.2}x of alone), opened {o}, decoded at the end {a}",
            t / alone
        );
    }
    let worst = results.iter().map(|r| r.0).fold(0.0, f64::max);
    println!("K4 four windows at once: wall {wall:.2} s, slowest thread {:.2}x of alone (threshold <= 1.43x); {:.1} % of 4 cores busy over the stream", worst / alone, results.iter().map(|r| r.0).sum::<f64>() / secs / 4.0 * 100.0);
}

/// A critically sampled uniform polyphase DFT filter bank: `m` channels, `p` taps per phase.
struct Bank {
    m: usize,
    p: usize,
    h: Vec<f32>,
    hist: Vec<Complex32>,
    fft: std::sync::Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<Complex32>,
}

impl Bank {
    fn new(m: usize, p: usize) -> Bank {
        let len = m * p;
        // a Kaiser-ish (Hann-windowed sinc) prototype with the cut-off at half a channel
        let h = (0..len)
            .map(|i| {
                let x = i as f64 - (len as f64 - 1.0) / 2.0;
                let fc = 0.5 / m as f64;
                let sinc = if x == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
                };
                let w =
                    0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64 + 0.5) / len as f64).cos();
                (sinc * w * m as f64) as f32
            })
            .collect();
        let fft = FftPlanner::new().plan_fft_forward(m);
        let scratch = vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        Bank {
            m,
            p,
            h,
            hist: vec![Complex32::new(0.0, 0.0); m * p],
            fft,
            scratch,
        }
    }

    /// Takes `m` new samples, gives `m` channel outputs (one per channel).
    fn block(&mut self, x: &[Complex32], out: &mut [Complex32]) {
        let (m, p) = (self.m, self.p);
        self.hist.copy_within(m.., 0);
        let n = m * p;
        self.hist[n - m..].copy_from_slice(x);
        for (r, o) in out.iter_mut().enumerate().take(m) {
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for q in 0..p {
                let s = self.hist[n - 1 - r - q * m];
                let c = self.h[r + q * m];
                re += c * s.re;
                im += c * s.im;
            }
            *o = Complex32::new(re, im);
        }
        self.fft.process_with_scratch(out, &mut self.scratch);
    }
}

#[test]
#[ignore]
fn frontend() {
    let (m, p) = (16usize, 16usize);
    let rate = 384_000.0 * m as f64; // 6.144 MS/s
    let secs = 10.0;
    let blocks = (secs * rate / m as f64) as usize;
    let mut bank = Bank::new(m, p);
    // a tone and some noise (the content does not change the cost)
    let mut x = vec![Complex32::new(0.0, 0.0); m];
    let mut out = vec![Complex32::new(0.0, 0.0); m];
    let mut acc = 0.0f32;
    let t0 = Instant::now();
    let mut ph = 0.0f32;
    for _ in 0..blocks {
        for s in &mut x {
            ph += 0.3;
            *s = Complex32::new(ph.cos(), ph.sin());
        }
        bank.block(&x, &mut out);
        acc += out[3].re;
    }
    let t = t0.elapsed().as_secs_f64();
    println!(
        "K2 polyphase bank {m} channels x {p} taps at {:.3} MS/s: {t:.2} s for {secs} s of stream = {:.1} % of a core (sink {acc:.1}); includes the generation of the input (a sin/cos per sample)",
        rate / 1e6,
        t / secs * 100.0
    );
    // the same without the generator, from a prepared block
    let prepared: Vec<Complex32> = (0..m)
        .map(|i| Complex32::new((i as f32).sin(), (i as f32).cos()))
        .collect();
    let t1 = Instant::now();
    for _ in 0..blocks {
        bank.block(&prepared, &mut out);
        acc += out[5].im;
    }
    let t = t1.elapsed().as_secs_f64();
    println!(
        "K2 the bank alone: {t:.2} s for {secs} s of stream = {:.1} % of a core (sink {acc:.1})",
        t / secs * 100.0
    );
}

/// The ADC stage of an RX888 (T44.17, K7): real `i16` at 61.44 MS/s -> `f32`, mixed to complex with a phase accumulator and a table,
/// low-passed and decimated by 10 with a 160-tap polyphase FIR to 6.144 MS/s complex (the input of the bank above).
struct AdcStage {
    h: Vec<f32>,
    xr: Vec<f32>,
    xi: Vec<f32>,
    table: Vec<(f32, f32)>,
    phase: u32,
    step: u32,
}

const DECIM: usize = 10;
const TAPS: usize = 160;
const BLOCK_IN: usize = 40_960; // a multiple of DECIM

impl AdcStage {
    fn new() -> AdcStage {
        let h: Vec<f32> = (0..TAPS)
            .map(|i| {
                let x = i as f64 - (TAPS as f64 - 1.0) / 2.0;
                let fc = 0.45 / DECIM as f64; // cycles per input sample
                let sinc = if x == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
                };
                let w =
                    0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64 + 0.5) / TAPS as f64).cos();
                (sinc * w) as f32
            })
            .collect();
        let table = (0..4096)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * i as f64 / 4096.0;
                (a.cos() as f32, -a.sin() as f32)
            })
            .collect();
        AdcStage {
            h,
            xr: vec![0.0; TAPS - 1 + BLOCK_IN],
            xi: vec![0.0; TAPS - 1 + BLOCK_IN],
            table,
            phase: 0,
            step: (0.2171 * 4294967296.0) as u32, // the centre of the band, a fraction of the sample rate
        }
    }

    /// Takes `BLOCK_IN` samples, gives `BLOCK_IN / DECIM` complex samples.
    fn block(&mut self, input: &[i16], out: &mut [Complex32]) {
        // keep the tail of the previous block
        self.xr.copy_within(BLOCK_IN.., 0);
        self.xi.copy_within(BLOCK_IN.., 0);
        let (head_r, tail_r) = self.xr.split_at_mut(TAPS - 1);
        let (_, tail_i) = self.xi.split_at_mut(TAPS - 1);
        let _ = head_r;
        for (k, &s) in input.iter().enumerate() {
            let (c, sn) = self.table[(self.phase >> 20) as usize];
            self.phase = self.phase.wrapping_add(self.step);
            let v = f32::from(s) * (1.0 / 32768.0);
            tail_r[k] = v * c;
            tail_i[k] = v * sn;
        }
        for (k, o) in out.iter_mut().enumerate().take(BLOCK_IN / DECIM) {
            let at = k * DECIM;
            let (wr, wi) = (&self.xr[at..at + TAPS], &self.xi[at..at + TAPS]);
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for j in 0..TAPS {
                re += self.h[j] * wr[j];
                im += self.h[j] * wi[j];
            }
            *o = Complex32::new(re, im);
        }
    }
}

#[test]
#[ignore]
fn adc() {
    let secs = 5.0;
    let rate = 61_440_000.0;
    let blocks = (secs * rate / BLOCK_IN as f64) as usize;
    let mut st = AdcStage::new();
    // noise-like input that does not change the cost
    let input: Vec<i16> = (0..BLOCK_IN)
        .map(|i| (((i * 7919 + 13) % 4096) as i16 - 2048) * 8)
        .collect();
    let mut out = vec![Complex32::new(0.0, 0.0); BLOCK_IN / DECIM];
    let mut acc = 0.0f32;
    let t0 = Instant::now();
    for _ in 0..blocks {
        st.block(&input, &mut out);
        acc += out[7].re;
    }
    let t = t0.elapsed().as_secs_f64();
    println!(
        "K7 ADC stage (i16 -> f32, complex mix by accumulator and table, {TAPS}-tap polyphase FIR by {DECIM}) 61.44 MS/s real -> 6.144 MS/s complex: {t:.2} s for {secs} s of stream = {:.1} % of a core (sink {acc:.1})",
        t / secs * 100.0
    );
}
