#![cfg(feature = "skimmer")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.18: the skimmer of a whole band (thresholds S1-S5 in `docs/QUESTIONS.md`, written before the code).
//! The cheap tests run with `cargo test -p cw-iq --release --features skimmer --test skimmer`; S1-S5 need minutes:
//!   cargo test -p cw-iq --release --features skimmer --test skimmer -- --ignored --nocapture --test-threads=1

use cw_iq::skimmer::{
    channel_offset_hz, AdcStage, Channelizer, ADC_RATE, BAND_RATE, SPACING_HZ, STEP, WINDOWS,
    WINDOW_RATE,
};
use rustfft::num_complex::Complex32;
use std::f64::consts::PI;

/// A complex tone of `f` Hz at the band rate, `n` samples.
fn tone(f: f64, n: usize) -> Vec<Complex32> {
    (0..n)
        .map(|i| {
            let a = 2.0 * PI * f * i as f64 / f64::from(BAND_RATE);
            Complex32::new(a.cos() as f32, a.sin() as f32)
        })
        .collect()
}

/// Runs the filter bank over `x`; returns the frames of every channel after the first `skip` frames.
fn run_bank(x: &[Complex32], skip: usize) -> Vec<Vec<Complex32>> {
    let mut bank = Channelizer::new();
    let mut out = vec![Vec::new(); WINDOWS];
    let mut o = [Complex32::new(0.0, 0.0); WINDOWS];
    for (i, c) in x.chunks_exact(STEP).enumerate() {
        bank.block(c, &mut o);
        if i >= skip {
            for (v, o) in out.iter_mut().zip(o.iter()) {
                v.push(*o);
            }
        }
    }
    out
}

/// Mean power and the frequency (Hz) of a channel's frames: the slope of the unwrapped phase (least squares).
fn power_and_freq(v: &[Complex32]) -> (f64, f64) {
    let p = v.iter().map(|c| f64::from(c.norm_sqr())).sum::<f64>() / v.len() as f64;
    let mut ph = Vec::with_capacity(v.len());
    let mut prev = 0.0f64;
    let mut off = 0.0f64;
    for (i, c) in v.iter().enumerate() {
        let a = f64::from(c.arg());
        if i > 0 {
            let d = a + off - prev;
            if d > PI {
                off -= 2.0 * PI;
            } else if d < -PI {
                off += 2.0 * PI;
            }
        }
        prev = a + off;
        ph.push(prev);
    }
    let n = ph.len() as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for (i, y) in ph.iter().enumerate() {
        let x = i as f64;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
    (p, slope / (2.0 * PI) * f64::from(WINDOW_RATE))
}

#[test]
fn the_bank_puts_a_tone_in_the_right_windows_at_the_right_frequency() {
    // 100 kHz above window 3's centre; the half-overlapping neighbour (window 4) sees it 92 kHz below its own centre
    let centre = channel_offset_hz(3);
    for off in [-90_000.0, -3_700.0, 0.0, 12_345.0, 90_000.0] {
        let x = tone(centre + off, 60_000 * STEP);
        let ch = run_bank(&x, 200);
        let (p, f) = power_and_freq(&ch[3]);
        assert!((p - 1.0).abs() < 0.05, "gain {p} at {off}");
        assert!((f - off).abs() < 5.0, "frequency {f} at {off}");
        // a window two channels away (384 kHz) hears (almost) nothing
        let (pf, _) = power_and_freq(&ch[5]);
        assert!(pf < 1e-5, "leak {pf} into window 5 at {off}");
    }
}

#[test]
fn the_bank_maps_negative_channels() {
    for k in [0usize, 1, 15, 16, 17, 31] {
        let off = channel_offset_hz(k) + 7_000.0;
        // channel 16 is centred on -3.072 MHz, the edge of the band: the tone is then inside the band's last samples
        let x = tone(off, 40_000 * STEP);
        let ch = run_bank(&x, 200);
        let (p, f) = power_and_freq(&ch[k]);
        assert!(p > 0.5, "window {k}: power {p}");
        assert!((f - 7_000.0).abs() < 5.0, "window {k}: frequency {f}");
        assert!((SPACING_HZ - 192_000.0).abs() < 1e-9);
    }
}

#[test]
fn the_adc_stage_mixes_a_real_tone_to_the_band() {
    let mut st = AdcStage::new(7_100_000.0).unwrap();
    let f_rf = 7_112_345.0;
    let n = 400_000usize;
    let x: Vec<i16> = (0..n)
        .map(|i| {
            let a = 2.0 * PI * f_rf * i as f64 / f64::from(ADC_RATE);
            (a.cos() * 20_000.0) as i16
        })
        .collect();
    let mut out = Vec::new();
    st.process(&x[..123_457], &mut out);
    st.process(&x[123_457..], &mut out);
    assert_eq!(
        out.len() + 15,
        n / 10,
        "outputs: the filter holds the last taps"
    );
    let tail = &out[1000..];
    let (p, f0) = power_and_freq(tail);
    let f = f0 * f64::from(BAND_RATE) / f64::from(WINDOW_RATE);
    assert!((f - 12_345.0).abs() < 2.0, "frequency {f}");
    // a real cosine of amplitude 0.61 gives 0.305 in the positive half (0.093 in power)
    assert!((p - 0.093).abs() < 0.01, "power {p}");
}

/// T44.30: the stage says how many samples complete the next outputs, whatever waits in it.
#[test]
fn the_adc_stage_says_how_many_samples_complete_the_outputs() {
    let x: Vec<i16> = (0..90_000i32)
        .map(|i| ((i * 7919) % 20_001 - 10_000) as i16)
        .collect();
    let mut st = AdcStage::new(7_100_000.0).unwrap();
    let mut out = Vec::new();
    let mut at = 0usize;
    for outputs in [1usize, 3, 1, 250, 4_100, 1, 1_024, 33] {
        let (need, before) = (st.samples_for(outputs), out.len());
        st.process(&x[at..at + need - 1], &mut out);
        assert_eq!(out.len(), before + outputs - 1, "one sample short");
        assert_eq!(st.samples_for(1), 1);
        st.process(&x[at + need - 1..at + need], &mut out);
        assert_eq!(out.len(), before + outputs);
        at += need;
        // the next output takes ten more samples; four of them come now
        assert_eq!(st.samples_for(1), 10);
        st.process(&x[at..at + 4], &mut out);
        at += 4;
        assert_eq!((out.len(), st.samples_for(1)), (before + outputs, 6));
    }
}

/// T44.30: the filter bank gives the same bits step by step and in pieces of any number of steps, and samples that do not complete
/// a step are left out.
#[test]
fn the_bank_gives_the_same_bits_in_pieces_of_any_length() {
    let pieces = [1usize, 31, 32, 33, 0, 64, 65, 7, 200, 2];
    let mut rng = Rng::from_seed(4430);
    let x: Vec<Complex32> = (0..STEP * pieces.iter().sum::<usize>())
        .map(|_| Complex32::new(rng.normal() as f32, rng.normal() as f32))
        .collect();
    let want = run_bank(&x, 0);
    let mut bank = Channelizer::new();
    let mut got: Vec<Vec<Frame>> = vec![Vec::new(); WINDOWS];
    let mut rest = &x[..];
    for (i, steps) in pieces.into_iter().enumerate() {
        let (now, later) = rest.split_at(steps * STEP);
        rest = later;
        let mut piece = now.to_vec();
        piece.extend(vec![Complex32::new(9.0, -9.0); i % STEP]);
        bank.run(&piece, &mut got);
    }
    for (k, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(g.len(), w.len(), "window {k}");
        let same = |(g, w): (&Frame, &Complex32)| {
            g.0.to_bits() == w.re.to_bits() && g.1.to_bits() == w.im.to_bits()
        };
        assert!(g.iter().zip(w).all(same), "window {k}");
    }
}

// ---- synthetic bands (the generator makes the signal block by block: a band of 6.144 MS/s does not fit in memory for long) ----

use cw_core::rng::Rng;
use cw_core::token::encode_lossy;
use cw_decode::Model;
use cw_iq::live::{Frame, LiveEvent};
use cw_iq::skimmer::{SkimConfig, SkimEvent, SkimmerBand, BLOCK, MAX_TRACKS};
use cw_iq::trackdec::load_model;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_sim::keying::{key_text, Fist};
use cw_sim::textgen::gen_callsign;
use std::path::Path;
use std::sync::Arc;

fn model() -> Arc<Model> {
    load_model(Path::new("../../models/cw-v1-s-v6")).unwrap()
}

/// Noise power per complex sample at the window rate, dB relative to full scale (the scenes of T44.17).
const NOISE_DBFS: f64 = -40.0;

struct Synth {
    stations: Vec<St>,
    noise: Rng,
    sigma: f64,
    next: usize,
}

struct St {
    marks: Vec<(f64, f64)>,
    period: f64,
    offset_hz: f64,
    amp: f64,
    phase: f64,
}

const RAMP_S: f64 = 0.005;

fn up(u: f64) -> f64 {
    if u <= 0.0 {
        0.0
    } else if u >= 1.0 {
        1.0
    } else {
        0.5 - 0.5 * (PI * u).cos()
    }
}

impl Synth {
    /// `(text, wpm, offset from the band centre, snr, start)`: each station repeats its text every `period`.
    fn new(list: &[(String, f64, f64, f64, f64)], seed: u64) -> Synth {
        let p = 10f64.powf(NOISE_DBFS / 10.0);
        let n0 = p / f64::from(WINDOW_RATE);
        let stations = list
            .iter()
            .enumerate()
            .map(|(k, (text, wpm, off, snr, start))| {
                let r = Rng::from_seed(seed).fork(100 + k as u64);
                let keying = key_text(&encode_lossy(text), &Fist::machine(*wpm), &mut r.fork(1));
                St {
                    marks: keying
                        .marks
                        .iter()
                        .map(|m| (start + m.t_on, start + m.t_off))
                        .collect(),
                    period: keying.duration_s + 1.0,
                    offset_hz: *off,
                    amp: (10f64.powf(snr / 10.0) * n0 * 2500.0).sqrt(),
                    phase: 2.0 * PI * r.fork(2).f64(),
                }
            })
            .collect();
        Synth {
            stations,
            noise: Rng::from_seed(seed).fork(3),
            sigma: (16.0 * p / 2.0).sqrt(),
            next: 0,
        }
    }

    /// The next block of the band.
    fn block(&mut self) -> Vec<Complex32> {
        let fs = f64::from(BAND_RATE);
        let i0 = self.next;
        self.next += BLOCK;
        let mut v: Vec<Complex32> = (0..BLOCK)
            .map(|_| {
                Complex32::new(
                    (self.sigma * self.noise.normal()) as f32,
                    (self.sigma * self.noise.normal()) as f32,
                )
            })
            .collect();
        let (t0, t1) = (i0 as f64 / fs, (i0 + BLOCK) as f64 / fs);
        for st in &self.stations {
            let w = 2.0 * PI * st.offset_hz / fs;
            let (ws, wc) = w.sin_cos();
            let reps_lo = ((t0 - 1.0) / st.period).floor().max(0.0) as usize;
            let reps_hi = (t1 / st.period).ceil() as usize;
            for rep in reps_lo..=reps_hi {
                let shift = rep as f64 * st.period;
                for &(on, off) in &st.marks {
                    let (a, b) = (on + shift, off + shift + RAMP_S);
                    if b < t0 || a >= t1 {
                        continue;
                    }
                    let lo = (((a.max(t0)) * fs).floor() as usize).max(i0);
                    let hi = ((b.min(t1) * fs).ceil() as usize).min(i0 + BLOCK);
                    let (s, c) = (st.phase + w * lo as f64).sin_cos();
                    let (mut zr, mut zi) = (c, s);
                    for i in lo..hi {
                        let t = i as f64 / fs - shift;
                        let e = up((t - on) / RAMP_S) * (1.0 - up((t - off) / RAMP_S));
                        if e > 0.0 {
                            let o = &mut v[i - i0];
                            o.re += (st.amp * e * zr) as f32;
                            o.im += (st.amp * e * zi) as f32;
                        }
                        let nr = zr * wc - zi * ws;
                        zi = zr * ws + zi * wc;
                        zr = nr;
                    }
                }
            }
        }
        v
    }
}

fn texts_of(ev: &[SkimEvent]) -> Vec<(usize, String, f64)> {
    let mut v = Vec::new();
    for e in ev {
        if let LiveEvent::Closed { tx, .. } = &e.event {
            for t in tx {
                v.push((e.window, t.text.clone(), t.rf_hz.unwrap_or(0.0)));
            }
        }
    }
    v
}

/// S3: stations all over the band, 8 of them on the border of two windows, are decoded, with their frequency.
#[test]
#[ignore]
fn s3_stations_over_the_band_and_on_the_borders() {
    s3_run(1);
}

/// T44.21 V2: the same scene with only every second window decoded; stations inside the owned zones are decoded.
#[test]
#[ignore]
fn t4421_stride_2_covers_the_owned_zones() {
    s3_run(2);
}

fn s3_run(stride: usize) {
    let centre = 7_100_000.0;
    let mut rng = Rng::from_seed(5);
    let mut offs: Vec<f64> = Vec::new();
    // on the borders of the owned regions of windows (centre + 96 kHz of window k), alternately a little below and above
    let border_windows: [usize; 8] = if stride == 2 {
        [2, 4, 6, 8, 10, 12, 14, 18]
    } else {
        [1, 3, 5, 7, 9, 11, 13, 17]
    };
    let edge = if stride == 2 { 180_000.0 } else { 96_000.0 };
    for (i, k) in border_windows.iter().enumerate() {
        offs.push(channel_offset_hz(*k) + edge + if i % 2 == 0 { -2_300.0 } else { 2_700.0 });
    }
    let n_border = offs.len();
    // inside the windows, at least 4 kHz from every other station
    let mut f = -2_850_000.0 + 1_111.0;
    while offs.len() < 40 {
        f += 140_000.0 + 7_000.0 * rng.f64();
        if f > 2_850_000.0 {
            f = -2_800_000.0 + 3_333.0 * offs.len() as f64;
        }
        if offs.iter().all(|o| (o - f).abs() > 6_000.0) {
            offs.push(f);
        }
    }
    let mut calls: Vec<String> = Vec::new();
    while calls.len() < offs.len() {
        let c = gen_callsign(&mut rng);
        if !calls.contains(&c) {
            calls.push(c);
        }
    }
    let list: Vec<(String, f64, f64, f64, f64)> = offs
        .iter()
        .zip(&calls)
        .enumerate()
        .map(|(k, (o, c))| {
            (
                format!("CQ TEST {c} {c}"),
                18.0 + (k % 5) as f64 * 3.0,
                *o,
                16.0,
                0.2 * (k % 5) as f64,
            )
        })
        .collect();
    let mut synth = Synth::new(&list, 9);
    let mut cfg = SkimConfig::new(centre);
    cfg.stride = stride;
    let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
    let mut ev = Vec::new();
    let secs = 10usize;
    let t0 = std::time::Instant::now();
    for _ in 0..secs * 10 {
        let b = synth.block();
        sk.push_band(&b, &mut ev).unwrap();
    }
    sk.finish(&mut ev).unwrap();
    let took = t0.elapsed().as_secs_f64();
    let tx = texts_of(&ev);
    let (mut ok, mut ok_border, mut worst_df, mut in_zone) = (0usize, 0usize, 0.0f64, 0usize);
    // a station is in an owned zone when it is within the zone of the nearest decoded window
    let zone = |o: f64| -> bool {
        if stride == 2 {
            let m = (o / 384_000.0).round() * 384_000.0;
            (o - m).abs() < 180_000.0 - 500.0
        } else {
            true
        }
    };
    let zone_total = offs.iter().filter(|o| zone(**o)).count();
    for (k, (o, c)) in offs.iter().zip(&calls).enumerate() {
        let rf = centre + o;
        if !zone(*o) {
            continue;
        }
        in_zone += 1;
        let hit = tx
            .iter()
            .find(|(_, t, f)| t.split_whitespace().any(|w| w == c) && (f - rf).abs() < 300.0);
        match hit {
            Some((_, _, f)) => {
                ok += 1;
                if k < n_border {
                    ok_border += 1;
                }
                worst_df = worst_df.max((f - rf).abs());
            }
            None => println!(
                "MISSED {c} at offset {o:.0} (window {})",
                (o / 192_000.0).round()
            ),
        }
    }
    println!(
        "S3 (stride {stride}): {ok}/{in_zone} stations in the owned zones decoded ({} in all), {ok_border}/{n_border} on the borders; worst frequency error {worst_df:.1} Hz; {took:.1} s for {secs} s; max active {}",
        offs.len(),
        sk.max_active_seen()
    );
    let _ = zone_total;
    assert!(
        ok as f64 >= 0.95 * in_zone as f64,
        "decoded {ok} of {in_zone}"
    );
    assert!(worst_df <= 20.0, "frequency error {worst_df}");
}

/// A scene of `n` stations in one window (spread over its owned 180 kHz, SNR from `lo` to `hi` dB) as frames.
fn window_scene(n: usize, secs: f64, seed: u64, lo: f64, hi: f64) -> Vec<Frame> {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let stations = (0..n)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            offset_hz: -90_000.0 + (k as f64 + 0.5) * (180_000.0 / n as f64) + 137.0,
            snr_db: lo + (hi - lo) * ((k * 37) % n) as f64 / n as f64,
            start_s: 0.2 * (k % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    render_iq(&IqScene {
        seed,
        sample_rate: WINDOW_RATE,
        duration_s: secs,
        noise_dbfs: NOISE_DBFS,
        stations,
    })
}

/// S1 and S2: more stations than the budget, spread unevenly over windows; at most 226 decoders at any border of a block, the
/// budget is used, and the strongest tracks hold the decoders.
#[test]
#[ignore]
fn s1_s2_the_budget_is_shared_and_goes_to_the_strongest() {
    let secs = 8.0;
    let sizes = [(5usize, 110usize), (9, 80), (14, 60), (20, 30), (26, 20)];
    let scenes: Vec<(usize, Vec<Frame>)> = sizes
        .iter()
        .map(|&(k, n)| (k, window_scene(n, secs, 40 + k as u64, 8.0, 26.0)))
        .collect();
    let len = scenes[0].1.len();
    let zero = vec![(0.0f32, 0.0f32); len];
    let frames: Vec<&[Frame]> = (0..WINDOWS)
        .map(|k| {
            scenes
                .iter()
                .find(|s| s.0 == k)
                .map_or(&zero[..], |s| &s.1[..])
        })
        .collect();
    let mut sk = SkimmerBand::new(SkimConfig::new(7_100_000.0), model(), false).unwrap();
    let mut ev = Vec::new();
    let t0 = std::time::Instant::now();
    sk.push_windows(&frames, &mut ev).unwrap();
    let took = t0.elapsed().as_secs_f64();
    let max_active = sk.max_active_seen();
    let tracks = sk.tracks();
    let act: Vec<f64> = tracks.iter().filter(|t| t.3).map(|t| t.2).collect();
    let rest: Vec<f64> = tracks.iter().filter(|t| !t.3).map(|t| t.2).collect();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let opened = ev
        .iter()
        .filter(|e| matches!(e.event, LiveEvent::Opened { .. }))
        .count();
    println!(
        "S1/S2: demand {} tracks ({} stations), decoded {} (max {max_active}), mean SNR decoded {:.1} dB, not decoded {:.1} dB (weakest decoded {:.1}, strongest not decoded {:.1}); opened {opened}; {took:.1} s for {secs} s",
        tracks.len(),
        sizes.iter().map(|s| s.1).sum::<usize>(),
        act.len(),
        mean(&act),
        mean(&rest),
        act.iter().copied().fold(f64::MAX, f64::min),
        rest.iter().copied().fold(f64::MIN, f64::max)
    );
    assert!(max_active <= MAX_TRACKS, "max {max_active}");
    assert!(
        tracks.len() >= MAX_TRACKS + 40,
        "demand too low: {}",
        tracks.len()
    );
    assert!(max_active >= 200, "the budget is not used: {max_active}");
    assert!(mean(&act) >= mean(&rest) - 3.0, "not the strongest");
}

/// S5: the same stream gives the same events whatever the pieces and the number of workers.
#[test]
#[ignore]
fn s5_the_output_does_not_depend_on_pieces_or_workers() {
    s5_run(1, [3, 4]);
}

/// T44.21 V4: the same with every second window decoded.
#[test]
#[ignore]
fn t4421_stride_2_does_not_depend_on_pieces_or_workers() {
    s5_run(2, [4, 6]);
}

fn s5_run(stride: usize, win: [usize; 2]) {
    let secs = 8.0;
    let sc: Vec<Vec<Frame>> = win
        .iter()
        .map(|&k| window_scene(6, secs, 70 + k as u64, 16.0, 20.0))
        .collect();
    let len = sc[0].len();
    let zero = vec![(0.0f32, 0.0f32); len];
    let all = |from: usize, to: usize| -> Vec<Vec<Frame>> {
        (0..WINDOWS)
            .map(|k| {
                if k == win[0] {
                    sc[0][from..to].to_vec()
                } else if k == win[1] {
                    sc[1][from..to].to_vec()
                } else {
                    zero[from..to].to_vec()
                }
            })
            .collect()
    };
    let run = |workers: usize, cuts: &[usize]| -> Vec<String> {
        let mut cfg = SkimConfig::new(7_100_000.0);
        cfg.workers = workers;
        cfg.stride = stride;
        let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
        let mut ev = Vec::new();
        let mut at = 0usize;
        for &c in cuts.iter().chain(std::iter::once(&len)) {
            let part = all(at, c);
            let refs: Vec<&[Frame]> = part.iter().map(Vec::as_slice).collect();
            sk.push_windows(&refs, &mut ev).unwrap();
            at = c;
        }
        sk.finish(&mut ev).unwrap();
        ev.iter()
            .map(|e| format!("{}:{:?}", e.window, e.event))
            .collect()
    };
    let a = run(1, &[len]);
    let b = run(3, &[1, 40_000, 40_001, 99_999]);
    assert!(
        a.iter().any(|l| l.contains("Closed")),
        "no track was decoded"
    );
    assert_eq!(a, b);
}

/// CPU seconds of this process so far (`/proc/self/stat`, 10 ms ticks).
fn cpu_s() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

/// S4: the cost of the whole skimmer in cores: the windows with 226 decoders (frames pushed as windows), the filter bank and the
/// ADC stage, each measured alone (CPU time of the process).
#[test]
#[ignore]
fn s4_cost_in_cores() {
    s4_run(
        1,
        &[(5usize, 110usize), (9, 80), (14, 60), (20, 30), (26, 20)],
        3.0,
    );
}

/// T44.21 V1: the cost with every second window decoded (at least 80 decoders in the windows).
#[test]
#[ignore]
fn t4421_stride_2_cost_in_cores() {
    s4_run(
        2,
        &[(4usize, 40usize), (8, 30), (12, 25), (16, 20), (22, 15)],
        3.0,
    );
}

fn s4_run(stride: usize, sizes: &[(usize, usize)], limit: f64) {
    let secs = 10.0;
    let scenes: Vec<(usize, Vec<Frame>)> = sizes
        .iter()
        .map(|&(k, n)| (k, window_scene(n, secs, 40 + k as u64, 8.0, 26.0)))
        .collect();
    let len = scenes[0].1.len();
    let zero = vec![(0.0f32, 0.0f32); len];
    let frames: Vec<&[Frame]> = (0..WINDOWS)
        .map(|k| {
            scenes
                .iter()
                .find(|s| s.0 == k)
                .map_or(&zero[..], |s| &s.1[..])
        })
        .collect();
    let mut cfg = SkimConfig::new(7_100_000.0);
    cfg.stride = stride;
    let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
    let mut ev = Vec::new();
    let (c0, w0) = (cpu_s(), std::time::Instant::now());
    sk.push_windows(&frames, &mut ev).unwrap();
    let (c1, w1) = (cpu_s(), w0.elapsed().as_secs_f64());
    let rss = std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .map(str::to_string)
        .unwrap_or_default();
    let windows_cores = (c1 - c0) / secs;
    let count = |f: &dyn Fn(&LiveEvent) -> bool| ev.iter().filter(|e| f(&e.event)).count();
    println!(
        "opened {}, closed {} (shed {}), skipped {}",
        count(&|e| matches!(e, LiveEvent::Opened { .. })),
        count(&|e| matches!(e, LiveEvent::Closed { .. })),
        count(&|e| matches!(
            e,
            LiveEvent::Closed {
                reason: cw_iq::live::CloseReason::Shed,
                ..
            }
        )),
        count(&|e| matches!(e, LiveEvent::Skipped { .. }))
    );
    let active = sk.active_tracks();
    // the filter bank alone, on 10 s of noise-like samples
    let mut rng = Rng::from_seed(1);
    let x: Vec<Complex32> = (0..BLOCK)
        .map(|_| Complex32::new(rng.normal() as f32 * 0.01, rng.normal() as f32 * 0.01))
        .collect();
    let mut bank = Channelizer::new();
    let mut o = [Complex32::new(0.0, 0.0); WINDOWS];
    let c2 = cpu_s();
    for _ in 0..(secs * 10.0) as usize {
        for c in x.chunks_exact(STEP) {
            bank.block(c, &mut o);
        }
    }
    let bank_cores = (cpu_s() - c2) / secs;
    // the ADC stage alone
    let real: Vec<i16> = (0..6_144_000)
        .map(|i| (((i * 7919 + 13) % 4096) as i16 - 2048) * 8)
        .collect();
    let mut adc = AdcStage::new(7_100_000.0).unwrap();
    let mut sink = Vec::new();
    let c3 = cpu_s();
    for _ in 0..(secs / 0.1) as usize {
        sink.clear();
        adc.process(&real, &mut sink);
    }
    let adc_cores = (cpu_s() - c3) / secs;
    let total = windows_cores + bank_cores + adc_cores;
    println!(
        "S4 (stride {stride}): windows + {active} decoders {windows_cores:.2} cores (wall {:.1} s for {secs} s), filter bank {bank_cores:.2}, ADC stage {adc_cores:.2}; total {total:.2} cores of 4; {rss}",
        w1
    );
    assert!(total <= limit, "{total} cores");
    if stride == 2 {
        assert!(active >= 80, "only {active} decoders");
    }
}

/// Probe of S4: where the CPU goes (empty windows; the same scenes with a budget no one reaches).
#[test]
#[ignore]
fn s4_probe() {
    let secs = 10.0;
    let len = (secs * f64::from(WINDOW_RATE)) as usize;
    let mut rng = Rng::from_seed(2);
    let noise: Vec<Frame> = (0..len)
        .map(|_| ((rng.normal() * 0.007) as f32, (rng.normal() * 0.007) as f32))
        .collect();
    let frames: Vec<&[Frame]> = (0..WINDOWS).map(|_| &noise[..]).collect();
    let mut sk = SkimmerBand::new(SkimConfig::new(7_100_000.0), model(), false).unwrap();
    let mut ev = Vec::new();
    let c0 = cpu_s();
    sk.push_windows(&frames, &mut ev).unwrap();
    println!(
        "PROBE 32 noise windows, no stations: {:.2} cores",
        (cpu_s() - c0) / secs
    );
    let one = window_scene(110, secs, 45, 8.0, 26.0);
    let frames: Vec<&[Frame]> = (0..WINDOWS)
        .map(|k| if k == 5 { &one[..] } else { &noise[..] })
        .collect();
    for budget in [226usize, 1000] {
        let mut cfg = SkimConfig::new(7_100_000.0);
        cfg.max_tracks = budget;
        let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
        let mut ev = Vec::new();
        let c0 = cpu_s();
        sk.push_windows(&frames, &mut ev).unwrap();
        println!(
            "PROBE 110 stations in one window + 31 noise windows, budget {budget}: {:.2} cores, active {}",
            (cpu_s() - c0) / secs,
            sk.active_tracks()
        );
    }
}

/// T44.19, R5/R7 in the skimmer: an RTTY signal next to CW stations in one window is found and decoded with the option on, the
/// events do not depend on the workers or the pieces, and with the option off there is no RTTY event.
#[test]
#[ignore]
fn t4419_rtty_in_the_skimmer_is_deterministic() {
    use cw_core::{ita2, token};
    let secs = 30.0;
    let mut w3 = window_scene(3, secs, 71, 16.0, 20.0);
    // RTTY, 45.45 Bd, mark = upper tone, 30 kHz above the centre of the window
    let sigma = (10f64.powf(NOISE_DBFS / 10.0) / 2.0).sqrt();
    let spec = cw_iq::spectrum::WideSpectrum::new(cw_iq::skimmer::WINDOW_RATE).unwrap();
    let floor_bin =
        2.0 * sigma * sigma * spec.noise_bandwidth_hz() / f64::from(cw_iq::skimmer::WINDOW_RATE);
    let a = (10f64.powf(3.0) * floor_bin).sqrt();
    let codes = ita2::encode_lossy(
        &token::encode_lossy(&"CQ TEST DE SP9ABC SP9ABC K RY RY ".repeat(8)),
        true,
    );
    let tb = 1.0 / 45.45;
    let mut runs = vec![(0.5f64, true)];
    let mut t = 0.5;
    for c in codes {
        runs.push((t + tb, false));
        for i in 0..5 {
            runs.push((t + (2 + i) as f64 * tb, (c >> i) & 1 == 1));
        }
        runs.push((t + 7.5 * tb, true));
        t += 7.5 * tb;
    }
    runs.push((1e9, true));
    let (mut cur, mut phase) = (0usize, 0.0f64);
    let fs = f64::from(cw_iq::skimmer::WINDOW_RATE);
    for (i, o) in w3.iter_mut().enumerate() {
        let ts = i as f64 / fs;
        while runs[cur].0 <= ts {
            cur += 1;
        }
        let f = 30_000.0 + if runs[cur].1 { 85.0 } else { -85.0 };
        phase += 2.0 * PI * f / fs;
        let (sn, cs) = phase.sin_cos();
        o.0 += (a * cs) as f32;
        o.1 += (a * sn) as f32;
    }
    let len = w3.len();
    let zero = vec![(0.0f32, 0.0f32); len];
    let all = |from: usize, to: usize| -> Vec<Vec<Frame>> {
        (0..WINDOWS)
            .map(|k| {
                if k == 3 {
                    w3[from..to].to_vec()
                } else {
                    zero[from..to].to_vec()
                }
            })
            .collect()
    };
    let run = |rtty: bool, workers: usize, cuts: &[usize]| -> Vec<String> {
        let mut cfg = SkimConfig::new(7_100_000.0);
        cfg.workers = workers;
        cfg.rtty = rtty;
        let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
        let mut ev = Vec::new();
        let mut at = 0usize;
        for &c in cuts.iter().chain(std::iter::once(&len)) {
            let part = all(at, c);
            let refs: Vec<&[Frame]> = part.iter().map(Vec::as_slice).collect();
            sk.push_windows(&refs, &mut ev).unwrap();
            at = c;
        }
        sk.finish(&mut ev).unwrap();
        ev.iter()
            .map(|e| format!("{}:{:?}", e.window, e.event))
            .collect()
    };
    let rtty_lines = |v: &[String]| -> usize {
        v.iter()
            .filter(|l| l.contains("RttyInfo") || l.contains("track: 107374"))
            .count()
    };
    let off = run(false, 3, &[]);
    assert_eq!(rtty_lines(&off), 0);
    let a1 = run(true, 1, &[len]);
    let b3 = run(true, 3, &[1, 40_000, 40_001, 99_999]);
    println!("RTTY lines: {}", rtty_lines(&a1));
    assert!(a1.iter().any(|l| l.contains("RttyInfo")), "no RTTY track");
    assert_eq!(a1, b3, "the events depend on the workers or the pieces");
}

// ---- T44.26: profile of the cost of the skimmer at 1-4 workers (measurement only; protocol in docs/QUESTIONS.md) ----
// cargo test -p cw-iq --release --features skimmer --test skimmer -- --ignored --nocapture --test-threads=1 t4426_profile
// T4426_PART = comma list of: scan, decomp, micro, scale, one (default: scan,decomp,micro,scale); T4426_ROUNDS (default 6).

/// Process counters: (user s, system s, minor faults).
fn proc_counters() -> (f64, f64, u64) {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    (
        f[11].parse::<f64>().unwrap() / 100.0,
        f[12].parse::<f64>().unwrap() / 100.0,
        f[7].parse().unwrap(),
    )
}

/// CPU time (s) of the calling thread.
fn thread_cpu_s() -> f64 {
    let s = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

/// System-wide (busy ticks of all CPUs, steal ticks) from /proc/stat.
fn sys_ticks() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/stat").unwrap();
    let l = s.lines().next().unwrap();
    let v: Vec<f64> = l
        .split_whitespace()
        .skip(1)
        .map(|x| x.parse().unwrap())
        .collect();
    (v[0] + v[1] + v[2] + v[5] + v[6], v[7])
}

/// One measured interval: wall, user, system CPU (s), minor faults, steal (cores), other processes' load (cores).
#[derive(Clone, Copy, Default)]
struct Meter {
    c: (f64, f64, u64),
    sys: (f64, f64),
    t: Option<std::time::Instant>,
}

#[derive(Clone, Copy, Default, Debug)]
struct Sample {
    wall: f64,
    user: f64,
    sys: f64,
    faults: u64,
    steal: f64,
    other: f64,
}

impl Meter {
    fn start() -> Meter {
        Meter {
            c: proc_counters(),
            sys: sys_ticks(),
            t: Some(std::time::Instant::now()),
        }
    }
    fn stop(self) -> Sample {
        let wall = self.t.unwrap().elapsed().as_secs_f64();
        let c = proc_counters();
        let s = sys_ticks();
        let own = (c.0 - self.c.0) + (c.1 - self.c.1);
        Sample {
            wall,
            user: c.0 - self.c.0,
            sys: c.1 - self.c.1,
            faults: c.2 - self.c.2,
            steal: (s.1 - self.sys.1) / 100.0 / wall,
            other: (((s.0 - self.sys.0) / 100.0 - own) / wall).max(0.0),
        }
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn spread(v: &[f64]) -> String {
    let mut s = v.to_vec();
    let m = median(&mut s);
    format!("{:.3} [{:.3}-{:.3}]", m, s[0], s[s.len() - 1])
}

const FRAMES_PER_BLK: usize = BLOCK / cw_iq::skimmer::STEP;

fn s4_frames_owned() -> Vec<Vec<Frame>> {
    let sizes = [(5usize, 110usize), (9, 80), (14, 60), (20, 30), (26, 20)];
    let secs = 10.0;
    let scenes: Vec<(usize, Vec<Frame>)> = sizes
        .iter()
        .map(|&(k, n)| (k, window_scene(n, secs, 40 + k as u64, 8.0, 26.0)))
        .collect();
    let len = scenes[0].1.len();
    (0..cw_iq::skimmer::WINDOWS)
        .map(|k| {
            scenes
                .iter()
                .find(|s| s.0 == k)
                .map_or_else(|| vec![(0.0f32, 0.0f32); len], |s| s.1.clone())
        })
        .collect()
}

/// One pass of the skimmer over the windows; returns the sample, the events, the active decoders, the cap per window.
fn run_skim(workers: usize, fr: &[&[Frame]]) -> (Sample, usize, usize, Vec<usize>) {
    let mut cfg = SkimConfig::new(7_100_000.0);
    cfg.workers = workers;
    let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
    let mut ev = Vec::new();
    let m = Meter::start();
    sk.push_windows(fr, &mut ev).unwrap();
    let s = m.stop();
    let mut caps = vec![0usize; cw_iq::skimmer::WINDOWS];
    for (k, _, _, a) in sk.tracks() {
        if a {
            caps[k] += 1;
        }
    }
    (s, ev.len(), sk.active_tracks(), caps)
}

fn lb_config(k: usize, cap: usize) -> cw_iq::live::LiveConfig {
    let mut lc = cw_iq::live::LiveConfig::new(
        WINDOW_RATE,
        Some(7_100_000.0 + cw_iq::skimmer::channel_offset_hz(k)),
    );
    lc.max_tracks = cap;
    lc.own_bb_hz = Some((-cw_iq::skimmer::OWN_HALF_HZ, cw_iq::skimmer::OWN_HALF_HZ));
    lc
}

#[test]
#[ignore]
fn t4426_profile() {
    let parts = std::env::var("T4426_PART").unwrap_or_else(|_| "scan,decomp,micro,scale".into());
    let has = |p: &str| parts.split(',').any(|x| x == p);
    let rounds: usize = std::env::var("T4426_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    let secs = 10.0;
    let owned = s4_frames_owned();
    let fr: Vec<&[Frame]> = owned.iter().map(|v| &v[..]).collect();
    let line = |tag: &str, w: usize, r: usize, s: &Sample, ev: usize, act: usize| {
        println!(
            "T4426 {tag} workers={w} round={r} cpu={:.3} user={:.3} sys={:.3} wall={:.2} faults={} steal={:.2} other={:.2} events={ev} active={act}",
            (s.user + s.sys) / secs, s.user / secs, s.sys / secs, s.wall, s.faults, s.steal, s.other
        );
    };
    let mut caps_last = Vec::new();
    if has("one") {
        let (s, ev, act, _) = run_skim(3, &fr);
        line("one", 3, 0, &s, ev, act);
    }
    if has("scan") {
        for r in 0..rounds {
            for i in 0..4 {
                let w = 1 + (i + r) % 4;
                let (s, ev, act, caps) = run_skim(w, &fr);
                line("scan", w, r, &s, ev, act);
                caps_last = caps;
            }
        }
    }
    if has("decomp") {
        if caps_last.is_empty() {
            caps_last = run_skim(3, &fr).3;
        }
        println!("T4426 caps {:?}", caps_last);
        let m = model();
        for r in 0..rounds {
            // a1: window by window
            let mut ev = Vec::new();
            let mut tot = Sample::default();
            for k in 0..cw_iq::skimmer::WINDOWS {
                let mut lb =
                    cw_iq::live::LiveBand::new(lb_config(k, caps_last[k]), m.clone()).unwrap();
                let mt = Meter::start();
                for c in fr[k].chunks(FRAMES_PER_BLK) {
                    ev.clear();
                    lb.push(c, &mut ev).unwrap();
                }
                let s = mt.stop();
                tot.wall += s.wall;
                tot.user += s.user;
                tot.sys += s.sys;
                tot.faults += s.faults;
            }
            line("a1_seq", 1, r, &tot, 0, 0);
            // a2: interleaved
            let mut lbs: Vec<_> = (0..cw_iq::skimmer::WINDOWS)
                .map(|k| cw_iq::live::LiveBand::new(lb_config(k, caps_last[k]), m.clone()).unwrap())
                .collect();
            let nblk = fr[0].len() / FRAMES_PER_BLK;
            let mt = Meter::start();
            for b in 0..nblk {
                for (k, lb) in lbs.iter_mut().enumerate() {
                    ev.clear();
                    lb.push(
                        &fr[k][b * FRAMES_PER_BLK..(b + 1) * FRAMES_PER_BLK],
                        &mut ev,
                    )
                    .unwrap();
                }
            }
            let s = mt.stop();
            let act: usize = lbs.iter().map(cw_iq::live::LiveBand::active_tracks).sum();
            line("a2_inter", 1, r, &s, 0, act);
        }
    }
    if has("micro") {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Mutex;
        let reps = 20_000usize;
        for k in 1..=4usize {
            for jobs in [false, true] {
                let mut cpu = Vec::new();
                let mut wall = Vec::new();
                for _ in 0..5 {
                    let jv: Vec<Mutex<u64>> = (0..32).map(|_| Mutex::new(0)).collect();
                    let m = Meter::start();
                    for _ in 0..reps {
                        let at = AtomicUsize::new(0);
                        std::thread::scope(|s| {
                            for _ in 0..k {
                                s.spawn(|| {
                                    if jobs {
                                        loop {
                                            let i = at.fetch_add(1, Ordering::Relaxed);
                                            let Some(j) = jv.get(i) else { break };
                                            if let Ok(mut g) = j.lock() {
                                                *g += 1;
                                            }
                                        }
                                    }
                                });
                            }
                        });
                    }
                    let s = m.stop();
                    cpu.push((s.user + s.sys) / reps as f64);
                    wall.push(s.wall / reps as f64);
                }
                println!(
                    "T4426 micro_spawn threads={k} jobs={jobs} cpu_us_per_step={} wall_us_per_step={} -> cores at 10 steps/s: {:.5}",
                    spread(&cpu.iter().map(|x| x * 1e6).collect::<Vec<_>>()),
                    spread(&wall.iter().map(|x| x * 1e6).collect::<Vec<_>>()),
                    { let mut c = cpu.clone(); median(&mut c) * 10.0 }
                );
            }
        }
        // copies and allocations of push_windows / step (serial, on the calling thread)
        for _ in 0..6 {
            let mut prev: Vec<Vec<Frame>> = Vec::new();
            let m = Meter::start();
            for b in 0..(fr[0].len() / FRAMES_PER_BLK) {
                let block: Vec<Vec<Frame>> = fr
                    .iter()
                    .map(|f| f[b * FRAMES_PER_BLK..(b + 1) * FRAMES_PER_BLK].to_vec())
                    .collect();
                let per: Vec<Vec<LiveEvent>> = vec![Vec::new(); cw_iq::skimmer::WINDOWS];
                drop(std::mem::replace(&mut prev, block));
                std::hint::black_box(&per);
            }
            let s = m.stop();
            line("micro_copy", 1, 0, &s, 0, 0);
        }
    }
    if has("scale") {
        let m = model();
        let scene = &owned[5];
        for r in 0..rounds.min(5) {
            for k in 1..=4usize {
                let bar = std::sync::Barrier::new(k);
                let cpus: Vec<f64> = std::thread::scope(|s| {
                    let hs: Vec<_> = (0..k)
                        .map(|_| {
                            let (m, bar) = (m.clone(), &bar);
                            s.spawn(move || {
                                let mut lb =
                                    cw_iq::live::LiveBand::new(lb_config(5, 40), m).unwrap();
                                let mut ev = Vec::new();
                                bar.wait();
                                let t0 = thread_cpu_s();
                                let w0 = std::time::Instant::now();
                                for c in scene.chunks(FRAMES_PER_BLK) {
                                    ev.clear();
                                    lb.push(c, &mut ev).unwrap();
                                }
                                (thread_cpu_s() - t0, w0.elapsed().as_secs_f64())
                            })
                        })
                        .collect();
                    hs.into_iter().map(|h| h.join().unwrap().0).collect()
                });
                let mean = cpus.iter().sum::<f64>() / k as f64;
                println!(
                    "T4426 scale threads={k} round={r} cpu_per_thread_s={mean:.3} (all: {cpus:?})"
                );
            }
        }
    }
}
