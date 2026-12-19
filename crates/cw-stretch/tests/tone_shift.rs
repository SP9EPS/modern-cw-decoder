#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The quality thresholds P1-P6 of the own tone of the Learn area (T49.10), written in `docs/QUESTIONS.md` before the code (2026-12-14) and not
//! changed after the first result. P1-P4 run with the normal tests; P5 (timing, meaningful in release only) and P6 (decodes clips with the
//! neural decoder of the product) are `#[ignore]`: run
//! `cargo test --release -p cw-stretch --test tone_shift -- --include-ignored --nocapture --test-threads=1`.
//! Every test prints its numbers; `docs/results/t4910-przesuniecie-tonu.md` has them with the commit.

use cw_core::decoder::chars_to_string;
use cw_core::rng::Rng;
use cw_core::score::CerAccum;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::bench::{bench_scenario, BenchCond};
use cw_sim::render::render;
use cw_stretch::shift::{filter_taps, ToneShifter, TAPS};
use std::f64::consts::PI;
use std::path::PathBuf;
use std::time::Instant;

const FS: f64 = 8000.0;
/// The tones of the stations of the thresholds.
const STATIONS: [f64; 4] = [400.0, 700.0, 1200.0, 2500.0];
/// The chosen tone.
const TARGET: f64 = 600.0;
/// Index of 20 WPM in `BENCH_WPMS`, indices of 20 dB and 6 dB in `BENCH_SNRS`.
const WPM_20: usize = 1;
const SNR_20: usize = 8;
const SNR_6: usize = 6;

fn shift(x: &[f32], station: f64, target: f64, block: usize) -> Vec<f32> {
    let mut s = ToneShifter::new();
    s.set_station(Some(station));
    s.set_target(Some(target));
    let mut y = x.to_vec();
    for b in y.chunks_mut(block) {
        s.process(b);
    }
    y
}

/// A clip of `cw-sim` with the station at `freq`: the audio, the labels and the tone the decoder is tuned to (with the tuning error of the scenario).
fn clip(snr_idx: usize, k: u32, freq: f64) -> (Vec<f32>, cw_sim::scenario::Labels, f64) {
    let mut sc = bench_scenario(BenchCond::Awgn, snr_idx, WPM_20, k);
    sc.primary.tx.freq_hz = freq;
    let tuned = freq + sc.tune_err_hz;
    let (a, l) = render(&sc);
    (a, l, tuned)
}

/// A steady tone with white noise at `snr_db` in a 2500 Hz band.
fn noisy_tone(f: f64, n: usize, snr_db: f64, seed: u64) -> Vec<f32> {
    let amp = 0.3f64;
    let p_sig = amp * amp / 2.0;
    let sigma = (p_sig / 10f64.powf(snr_db / 10.0) * (FS / 2.0) / 2500.0).sqrt();
    let mut rng = Rng::from_seed(seed);
    (0..n)
        .map(|i| (amp * (2.0 * PI * f * i as f64 / FS).sin() + sigma * rng.normal()) as f32)
        .collect()
}

/// Amplitude of the component at `f` Hz in `x` (a single DFT bin, any frequency).
fn amp_at(x: &[f32], f: f64) -> f64 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let p = 2.0 * PI * f * i as f64 / FS;
        re += f64::from(*v) * p.cos();
        im += f64::from(*v) * p.sin();
    }
    2.0 * (re * re + im * im).sqrt() / x.len() as f64
}

/// The frequency of the spectral peak of `x` near `around`, Hz: the amplitude is evaluated on a grid of 0.05 Hz within `+-` 10 Hz.
fn peak_near(x: &[f32], around: f64) -> f64 {
    let mut best = (around, -1.0f64);
    let mut f = around - 10.0;
    while f <= around + 10.0 {
        let a = amp_at(x, f);
        if a > best.1 {
            best = (f, a);
        }
        f += 0.05;
    }
    best.0
}

#[test]
fn p1_the_tone_is_the_chosen_one() {
    let mut worst = 0.0f64;
    for f in STATIONS {
        for snr in [20.0, 6.0] {
            // the true tone is not a whole number of hertz
            let ft = f + 0.37;
            let x = noisy_tone(ft, 8000 * 4, snr, 11 + f as u64);
            let y = shift(&x, ft, TARGET, 800);
            // one second well inside the output
            let seg = &y[8000 * 2..8000 * 3];
            let err = (peak_near(seg, TARGET) - TARGET).abs();
            println!("P1 station {f} Hz, SNR {snr} dB: output tone error {err:.3} Hz");
            worst = worst.max(err);
        }
    }
    println!("P1 worst error {worst:.3} Hz (threshold 2 Hz)");
    // for the record, not a threshold: the tone of the station known 3 Hz wrong gives an output 3 Hz wrong
    let x = noisy_tone(700.0, 8000 * 4, 20.0, 5);
    let y = shift(&x, 703.0, TARGET, 800);
    println!(
        "P1 (information) station tone given 3 Hz too high: output {:.2} Hz",
        peak_near(&y[16000..24000], TARGET)
    );
    assert!(worst <= 2.0);
}

/// What switches the own tone off or on in the middle of the sound (T49.21).
#[derive(Clone, Copy, Debug)]
enum Switch {
    /// The tone to play is taken away (the setting is switched off).
    TargetOff,
    /// The station is gone (the channel closed).
    StationOff,
    /// The own tone is switched on.
    On,
}

/// The ratio of the largest step between two samples around a switch to the largest step of the steady sound: 10 ms before and after the switch
/// the window of the step is [switch - 1, switch + 160) samples; the steady one is the larger of the steps of the shifted tone (before, or after
/// for `On`) and of the plain one (after, or before for `On`), each far from the switch.
fn click_ratio(station: f64, offset: usize, sw: Switch) -> f64 {
    let b = 16_000 + offset;
    let x = tone_phase(station, 8000 * 3, 0.37 * offset as f64);
    let mut s = ToneShifter::new();
    s.set_station(Some(station));
    if !matches!(sw, Switch::On) {
        s.set_target(Some(TARGET));
    }
    let mut y = x.clone();
    s.process(&mut y[..b]);
    match sw {
        Switch::TargetOff => s.set_target(None),
        Switch::StationOff => s.set_station(None),
        Switch::On => s.set_target(Some(TARGET)),
    }
    s.process(&mut y[b..]);
    let step = |a: usize, z: usize| {
        y[a..z]
            .windows(2)
            .map(|w| f64::from((w[1] - w[0]).abs()))
            .fold(0.0f64, f64::max)
    };
    let steady = step(b - 4000, b - 400).max(step(b + 400, b + 4000));
    step(b - 1, b + 160) / steady
}

/// A tone of amplitude 0.5 with a start phase.
fn tone_phase(f: f64, n: usize, phase: f64) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 * (2.0 * PI * f * i as f64 / FS + phase).sin()) as f32)
        .collect()
}

#[test]
fn p7_switching_the_tone_off_or_on_does_not_click() {
    let mut worst = 0.0f64;
    for sw in [Switch::TargetOff, Switch::StationOff, Switch::On] {
        for f in STATIONS {
            let mut w = 0.0f64;
            for offset in 0..16 {
                w = w.max(click_ratio(f, offset, sw));
            }
            println!(
                "P7 {sw:?}, station {f} Hz: largest step at the switch {w:.2} x the steady one"
            );
            worst = worst.max(w);
        }
    }
    println!("P7 worst {worst:.2} x (threshold 2.0)");
    assert!(worst <= 2.0, "P7: {worst}");
}

/// The input after the filter of the channel, by a code that shares nothing with the shifter: a real band-pass filter, the low-pass filter of the
/// shifter modulated to the station tone (`2 h[k] cos(2 pi f (k - M))`), convolved with the input in the time domain.
fn channel_filtered(x: &[f32], station: f64) -> Vec<f32> {
    let h = filter_taps();
    let m = (TAPS - 1) / 2;
    let bp: Vec<f64> = h
        .iter()
        .enumerate()
        .map(|(k, v)| 2.0 * v * (2.0 * PI * station * (k as f64 - m as f64) / FS).cos())
        .collect();
    (0..x.len())
        .map(|n| {
            let mut a = 0.0f64;
            for (k, c) in bp.iter().enumerate() {
                if n >= k {
                    a += c * f64::from(x[n - k]);
                }
            }
            a as f32
        })
        .collect()
}

/// RMS of the samples inside the key-down marks, each shortened by 10 ms at both ends; `delay` samples later in `x` than in the labels.
fn keyed_rms(x: &[f32], l: &cw_sim::scenario::Labels, delay: usize) -> f64 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for m in &l.marks {
        let a = ((m.t_on + 0.010) * FS) as usize + delay;
        let b = ((m.t_off - 0.010) * FS) as usize + delay;
        if b > a && b <= x.len() {
            for v in &x[a..b] {
                sum += f64::from(*v) * f64::from(*v);
                n += 1;
            }
        }
    }
    (sum / n.max(1) as f64).sqrt()
}

#[test]
fn p2_the_level_of_the_keyed_parts_is_kept() {
    let (mut worst, mut worst_raw) = (0.0f64, 0.0f64);
    for f in STATIONS {
        for snr in [SNR_20, SNR_6] {
            let (x, l, tuned) = clip(snr, 0, f);
            let y = shift(&x, tuned, TARGET, 800);
            let reference = channel_filtered(&x, tuned);
            let d = (TAPS - 1) / 2;
            // the filter delays the sound by `d` samples; the marks are those of the input
            let (r_out, r_ref, r_raw) = (
                keyed_rms(&y, &l, d),
                keyed_rms(&reference, &l, d),
                keyed_rms(&x, &l, 0),
            );
            let db = 20.0 * (r_out / r_ref).log10();
            let db_raw = 20.0 * (r_out / r_raw).log10();
            println!("P2 station {f} Hz, snr_idx {snr}: {db:+.2} dB against the filtered input, {db_raw:+.2} dB against the raw input (information)");
            worst = worst.max(db.abs());
            worst_raw = worst_raw.max(db_raw.abs());
        }
    }
    println!("P2 worst change {worst:.2} dB (threshold 1.5 dB); against the raw input {worst_raw:.2} dB (information)");
    assert!(worst <= 1.5);
}

#[test]
fn p3_a_neighbour_300_hz_away_is_held_down() {
    let mut worst = f64::INFINITY;
    for f in STATIONS {
        for sign in [-300.0, 300.0] {
            let n = 8000 * 4;
            let a: Vec<f32> = (0..n)
                .map(|i| (0.3 * (2.0 * PI * f * i as f64 / FS).sin()) as f32)
                .collect();
            let b: Vec<f32> = (0..n)
                .map(|i| (0.3 * (2.0 * PI * (f + sign) * i as f64 / FS).sin()) as f32)
                .collect();
            let mix: Vec<f32> = a.iter().zip(&b).map(|(p, q)| p + q).collect();
            let y = shift(&mix, f, TARGET, 800);
            let seg = &y[8000 * 2..8000 * 3];
            // the neighbour would be at TARGET + sign after the shift
            let att = 20.0 * (0.3 / amp_at(seg, TARGET + sign)).log10();
            println!("P3 station {f} Hz, neighbour {sign:+} Hz: attenuation {att:.1} dB");
            worst = worst.min(att);
        }
    }
    println!("P3 worst attenuation {worst:.1} dB (threshold 20 dB)");
    assert!(worst >= 20.0);
}

#[test]
fn p4_the_blocks_do_not_matter() {
    for f in [700.0, 2500.0] {
        let (x, _, tuned) = clip(SNR_6, 1, f);
        let a = shift(&x, tuned, TARGET, 64);
        let b = shift(&x, tuned, TARGET, 800);
        let c = shift(&x, tuned, TARGET, 4096);
        let same = a == b && b == c;
        println!(
            "P4 station {f} Hz: blocks 64/800/4096 {}",
            if same { "identical" } else { "DIFFER" }
        );
        assert!(same);
    }
}

#[test]
#[ignore = "timing: release only"]
fn p5_the_cost_is_small() {
    let x: Vec<f32> = {
        let (a, _, _) = clip(SNR_6, 0, 700.0);
        a.iter().cycle().take(8000 * 60).copied().collect()
    };
    let mut worst = 0.0f64;
    for block in [128usize, 800] {
        let t = Instant::now();
        let y = shift(&x, 700.0, TARGET, block);
        let el = t.elapsed().as_secs_f64();
        let share = el / (y.len() as f64 / FS) * 100.0;
        println!(
            "P5 blocks of {block}: {el:.3} s of work for 60 s of sound = {share:.3} % of a core"
        );
        worst = worst.max(share);
    }
    println!("P5 worst {worst:.3} % (threshold 2 %)");
    assert!(worst <= 2.0);
}

fn decode(audio: &[f32], freq_hz: f64, kind: &DecoderKind) -> String {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz },
        decoder: kind.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut ev = Vec::new();
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let mut chars: Vec<_> = ev
        .into_iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch),
            _ => None,
        })
        .collect();
    chars.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    chars_to_string(&chars)
}

#[test]
#[ignore = "decodes clips: run in release"]
fn p6_the_product_decoder_still_reads_the_shifted_sound() {
    let model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v6");
    assert!(
        model.join("model.json").exists(),
        "the model of the product is missing"
    );
    let kind = DecoderKind::Neural { model_dir: model };
    let clips = 12u32;
    let mut failed = false;
    let (mut e_orig, mut e_shift, mut n_ref) = (0u64, 0u64, 0u64);
    for f in STATIONS {
        // the last two cells (-6 and -9 dB) are for the record: they show that the measure can tell (the original has errors there), no threshold
        for snr in [SNR_20, SNR_6, 2, 1] {
            let info = snr < SNR_6;
            let (mut c0, mut c1) = (CerAccum::default(), CerAccum::default());
            for k in 0..clips {
                let (x, l, tuned) = clip(snr, k, f);
                c0.add(&l.text, &decode(&x, tuned, &kind));
                // the product tunes the shifter to the tone it follows (the one the decoder is tuned to); the decoder of the shifted
                // sound is tuned to the chosen tone, as the original is tuned to the tone of the station
                let y = shift(&x, tuned, TARGET, 800);
                c1.add(&l.text, &decode(&y, TARGET, &kind));
            }
            let (a, b) = (c0.cer() * 100.0, c1.cer() * 100.0);
            let diff = b - a;
            println!(
                "P6 station {f} Hz snr_idx={snr}: CER original {a:.2} %, shifted {b:.2} % ({diff:+.2} pp; {} and {} errors of {}){}",
                c0.errors,
                c1.errors,
                c0.ref_len,
                if info { " (information)" } else { "" }
            );
            if info {
                continue;
            }
            if diff > 1.0 {
                failed = true;
            }
            e_orig += c0.errors;
            e_shift += c1.errors;
            n_ref += c0.ref_len;
        }
    }
    println!(
        "P6 all cells together: original {:.2} %, shifted {:.2} % ({:+.2} pp)",
        e_orig as f64 / n_ref as f64 * 100.0,
        e_shift as f64 / n_ref as f64 * 100.0,
        (e_shift as f64 - e_orig as f64) / n_ref as f64 * 100.0
    );
    assert!(!failed, "P6 not met in at least one cell");
}
