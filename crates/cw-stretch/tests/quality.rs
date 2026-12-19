#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The quality thresholds Q1-Q7 of the time stretch (T49.5), written in `docs/QUESTIONS.md` before the code (2026-12-14) and not
//! changed after the first result. Q1-Q4 and Q7 run with the normal tests; Q5 (decodes clips of `cw-sim`) and Q6 (timing, only meaningful
//! in release) are `#[ignore]`: run
//! `cargo test --release -p cw-stretch --test quality -- --ignored --nocapture --test-threads=1`.
//! Every test prints its numbers (`--nocapture`); `docs/results/t495-rozciaganie-czasu.md` has them with the commit.

use cw_core::decoder::chars_to_string;
use cw_core::score::CerAccum;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::bench::{bench_scenario, BenchCond};
use cw_sim::render::render;
use cw_stretch::Stretcher;
use std::path::PathBuf;
use std::time::Instant;

/// The speeds of the Learn area.
const SPEEDS: [f64; 4] = [1.0, 0.75, 0.5, 0.35];
/// Index of 20 WPM in `BENCH_WPMS`.
const WPM_20: usize = 1;
/// Indices of 20 dB and 6 dB in `BENCH_SNRS`.
const SNR_20: usize = 8;
const SNR_6: usize = 6;

fn stretch(x: &[f32], r: f64, block: usize, finish: bool) -> Vec<f32> {
    let mut s = Stretcher::new(r, 0);
    let mut out = Vec::new();
    for b in x.chunks(block) {
        s.push(b, &mut out);
    }
    if finish {
        s.finish(&mut out);
    }
    out
}

fn tone(f: f64, n: usize) -> Vec<f32> {
    cw_testkit::tone(f, 0.5, n)
}

fn clip(snr_idx: usize, k: u32) -> (Vec<f32>, cw_sim::scenario::Labels, f64) {
    let sc = bench_scenario(BenchCond::Awgn, snr_idx, WPM_20, k);
    let f = sc.primary.tx.freq_hz + sc.tune_err_hz;
    let (a, l) = render(&sc);
    (a, l, f)
}

/// RMS of the samples inside the key-down marks (each shortened by 10 ms at both ends), times scaled by `1 / r`.
fn keyed_rms(x: &[f32], l: &cw_sim::scenario::Labels, scale: f64) -> f64 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for m in &l.marks {
        let a = ((m.t_on * scale + 0.010) * 8000.0) as usize;
        let b = ((m.t_off * scale - 0.010) * 8000.0) as usize;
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
fn q1_the_pitch_is_kept() {
    let mut worst = 0.0f64;
    for f in [450.0, 600.0, 800.0] {
        let x = tone(f, 8000 * 6);
        for &r in &SPEEDS {
            let y = stretch(&x, r, 800, false);
            // one second well inside the output
            let mid = &y[8000 * 2..8000 * 3];
            let err = (cw_testkit::peak_freq(mid) - f).abs() / f * 100.0;
            println!("Q1 f={f} r={r}: error {err:.3} %");
            worst = worst.max(err);
        }
    }
    println!("Q1 worst error {worst:.3} % (threshold 1 %)");
    assert!(worst <= 1.0);
}

#[test]
fn q2_the_level_of_the_keyed_parts_is_kept() {
    let mut worst = 0.0f64;
    for snr in [SNR_20, SNR_6] {
        for k in 0..3 {
            let (x, l, _) = clip(snr, k);
            let rin = keyed_rms(&x, &l, 1.0);
            for &r in &SPEEDS {
                let y = stretch(&x, r, 800, true);
                let rout = keyed_rms(&y, &l, 1.0 / r);
                let db = 20.0 * (rout / rin).log10();
                println!("Q2 snr_idx={snr} clip={k} r={r}: {db:+.2} dB");
                worst = worst.max(db.abs());
            }
        }
    }
    println!("Q2 worst change {worst:.2} dB (threshold 1.5 dB)");
    assert!(worst <= 1.5);
}

#[test]
fn q3_the_length_is_the_input_over_the_speed() {
    let mut worst = 0.0f64;
    for k in 0..3 {
        let (x, _, _) = clip(SNR_20, k);
        for &r in &SPEEDS {
            let want = x.len() as f64 / r;
            for (name, fin) in [("stream", false), ("finished", true)] {
                let y = stretch(&x, r, 800, fin);
                let err = (y.len() as f64 - want) / want * 100.0;
                println!(
                    "Q3 clip={k} r={r} {name}: {} for {want:.0} ({err:+.2} %)",
                    y.len()
                );
                if !fin {
                    worst = worst.max(err.abs());
                }
            }
        }
    }
    println!("Q3 worst length error of the stream {worst:.2} % (threshold 1 %)");
    assert!(worst <= 1.0);
}

#[test]
fn q4_the_blocks_do_not_matter() {
    let (x, _, _) = clip(SNR_6, 0);
    for &r in &SPEEDS {
        let a = stretch(&x, r, 64, true);
        let b = stretch(&x, r, 800, true);
        let c = stretch(&x, r, 4096, true);
        let same = a == b && b == c;
        println!(
            "Q4 r={r}: blocks 64/800/4096 {}",
            if same { "identical" } else { "DIFFER" }
        );
        assert!(same, "r={r}");
    }
}

#[test]
fn q7_no_clicks_at_the_joins() {
    let max_step = |v: &[f32]| {
        v.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    };
    let mut worst = 0.0f64;
    let mut sets: Vec<(String, Vec<f32>)> = vec![("tone 600 Hz".into(), tone(600.0, 8000 * 6))];
    for snr in [SNR_20, SNR_6] {
        sets.push((format!("clip snr_idx {snr}"), clip(snr, 0).0));
    }
    for (name, x) in &sets {
        let sin = max_step(x);
        for &r in &SPEEDS {
            let y = stretch(x, r, 800, true);
            let ratio = f64::from(max_step(&y)) / f64::from(sin);
            println!(
                "Q7 {name} r={r}: max step {:.4} vs input {sin:.4} (x{ratio:.2})",
                max_step(&y)
            );
            worst = worst.max(ratio);
        }
    }
    println!("Q7 worst ratio {worst:.2} (threshold 2)");
    assert!(worst <= 2.0);
}

#[test]
#[ignore = "timing: release only"]
fn q6_the_cost_is_small() {
    let x: Vec<f32> = {
        let (a, _, _) = clip(SNR_6, 0);
        a.iter().cycle().take(8000 * 60).copied().collect()
    };
    let mut worst = 0.0f64;
    for &r in &SPEEDS {
        let t = Instant::now();
        let y = stretch(&x, r, 800, true);
        let el = t.elapsed().as_secs_f64();
        // the stream played is the output: its length is the time the work must fit in
        let played = y.len() as f64 / 8000.0;
        let share = el / played * 100.0;
        println!("Q6 r={r}: {el:.3} s of work for {played:.1} s of sound = {share:.3} % of a core");
        worst = worst.max(share);
    }
    println!("Q6 worst {worst:.3} % (threshold 2 %)");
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
fn q5_the_decoder_still_reads_the_stretched_sound() {
    let model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v6");
    let mut kinds = vec![("classic", DecoderKind::Classic)];
    if model.join("model.json").exists() {
        kinds.push(("neural v6", DecoderKind::Neural { model_dir: model }));
    }
    let clips = 12u32;
    // clips 0..12 are the ones the frame size was tuned on; Q5_FIRST=100 measures clips that were not looked at
    let first: u32 = std::env::var("Q5_FIRST")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    println!("Q5 clips {first}..{}", first + clips);
    let mut failed = false;
    for (kname, kind) in &kinds {
        for snr in [SNR_20, SNR_6] {
            let mut cer = [
                CerAccum::default(),
                CerAccum::default(),
                CerAccum::default(),
                CerAccum::default(),
            ];
            for k in 0..clips {
                let (x, l, f) = clip(snr, first + k);
                for (i, &r) in SPEEDS.iter().enumerate() {
                    // r = 1: the original sound (not stretched)
                    let y = if i == 0 {
                        x.clone()
                    } else {
                        stretch(&x, r, 800, true)
                    };
                    cer[i].add(&l.text, &decode(&y, f, kind));
                }
            }
            for (i, &r) in SPEEDS.iter().enumerate() {
                let (c, c0) = (cer[i].cer() * 100.0, cer[0].cer() * 100.0);
                let diff = c - c0;
                let verdict = if i == 0 {
                    "original".to_string()
                } else if r < 0.4 {
                    "reported, no threshold".to_string()
                } else if diff <= 3.0 {
                    "met".to_string()
                } else {
                    "NOT MET".to_string()
                };
                println!(
                    "Q5 {kname} snr_idx={snr} r={r}: CER {c:.2} % (original {c0:.2} %, {diff:+.2} pp, {} errors of {}) {verdict}",
                    cer[i].errors, cer[i].ref_len
                );
                // the test stands on the neural decoder (the one of the product); the classic one is reported: it fails at 50 % because it
                // fails on sound that was sent at 10 WPM (see `q5_control_the_same_text_sent_slowly`)
                if *kname != "classic" && i > 0 && r >= 0.4 && diff > 3.0 {
                    failed = true;
                }
            }
        }
    }
    assert!(!failed, "Q5 not met at 100/75/50 % by the neural decoder");
}

/// A control for Q5 (not a threshold): the same texts sent natively at the slower speed (`20 WPM * r`), no stretch. A decoder that fails
/// here fails because of the speed, not because of the stretch.
#[test]
#[ignore = "decodes clips: run in release"]
fn q5_control_the_same_text_sent_slowly() {
    let model = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v6");
    let mut kinds = vec![("classic", DecoderKind::Classic)];
    if model.join("model.json").exists() {
        kinds.push(("neural v6", DecoderKind::Neural { model_dir: model }));
    }
    for (kname, kind) in &kinds {
        for snr in [SNR_20, SNR_6] {
            for &r in &SPEEDS {
                let mut cer = CerAccum::default();
                for k in 0..12u32 {
                    let mut sc = bench_scenario(BenchCond::Awgn, snr, WPM_20, 100 + k);
                    sc.primary.fist = cw_sim::keying::Fist::machine(20.0 * r);
                    let f = sc.primary.tx.freq_hz + sc.tune_err_hz;
                    let (a, l) = render(&sc);
                    cer.add(&l.text, &decode(&a, f, kind));
                }
                println!(
                    "Q5-control {kname} snr_idx={snr} sent at {:.1} WPM: CER {:.2} %",
                    20.0 * r,
                    cer.cer() * 100.0
                );
            }
        }
    }
}
