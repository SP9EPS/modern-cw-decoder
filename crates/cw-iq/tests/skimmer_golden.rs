#![cfg(feature = "skimmer")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// the fingerprints are bit-exact hashes of float output, which differs between platforms (libm), so the test runs off Windows only
#![cfg(not(windows))]
//! T44.23 E1: the skimmer gives exactly the same output as before it was made faster. Fingerprints (FNV-1a of the bits or of the
//! `Debug` text) of the ADC stage, of the filter bank and of the events of `SkimmerBand` on fixed synthetic scenes; the values were
//! taken from the code before the change (`docs/QUESTIONS.md`, T44.23).
//!   cargo test -p cw-iq --release --features skimmer --test skimmer_golden

use cw_core::rng::Rng;
use cw_iq::live::Frame;
use cw_iq::skimmer::{AdcStage, Channelizer, SkimConfig, SkimmerBand, STEP, WINDOWS, WINDOW_RATE};
use cw_iq::trackdec::{load_model, AfcRange};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use rustfft::num_complex::Complex32;
use std::f64::consts::PI;
use std::path::Path;

const SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv_bytes(h: &mut u64, b: &[u8]) {
    for &b in b {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

fn fnv_c(h: &mut u64, v: &[Complex32]) {
    for c in v {
        fnv_bytes(h, &c.re.to_bits().to_le_bytes());
        fnv_bytes(h, &c.im.to_bits().to_le_bytes());
    }
}

/// Real ADC samples: noise and a few carriers, `n` samples.
fn adc_input(n: usize) -> Vec<i16> {
    let mut rng = Rng::from_seed(23);
    let tones = [7_012_345.0, 7_100_000.0, 7_155_555.5, 9_000_000.0];
    (0..n)
        .map(|i| {
            let t = i as f64 / 61_440_000.0;
            let s: f64 = tones
                .iter()
                .enumerate()
                .map(|(k, f)| (2.0 * PI * f * t).cos() * 2000.0 / (k + 1) as f64)
                .sum();
            (s + rng.normal() * 300.0).round() as i16
        })
        .collect()
}

#[test]
fn the_adc_stage_gives_the_same_bits() {
    let x = adc_input(3_000_000);
    let mut st = AdcStage::new(7_100_000.0).unwrap();
    let mut out = Vec::new();
    // pieces of odd sizes, one smaller than the filter
    let cuts = [0usize, 77, 100, 123_457, 1_000_003, 2_999_990, x.len()];
    for w in cuts.windows(2) {
        st.process(&x[w[0]..w[1]], &mut out);
    }
    let mut h = SEED;
    fnv_c(&mut h, &out);
    println!("ADC: {} outputs, fingerprint {h:#018x}", out.len());
    assert_eq!(out.len(), 299_985);
    assert_eq!(h, 0xaecd_82bf_45ea_c00f);
}

#[test]
fn the_filter_bank_gives_the_same_bits() {
    let mut rng = Rng::from_seed(29);
    let n = STEP * 40_000;
    let x: Vec<Complex32> = (0..n)
        .map(|i| {
            let a = 2.0 * PI * 0.0123 * i as f64;
            let b = 2.0 * PI * -0.311 * i as f64;
            Complex32::new(
                (0.1 * a.cos() + 0.02 * b.cos() + rng.normal() * 0.01) as f32,
                (0.1 * a.sin() + 0.02 * b.sin() + rng.normal() * 0.01) as f32,
            )
        })
        .collect();
    let mut bank = Channelizer::new();
    let mut o = [Complex32::new(0.0, 0.0); WINDOWS];
    let mut h = SEED;
    for c in x.chunks_exact(STEP) {
        bank.block(c, &mut o);
        fnv_c(&mut h, &o);
    }
    println!("bank: fingerprint {h:#018x}");
    assert_eq!(h, 0xf006_c2fb_aa8b_5f15);
}

/// `n` stations in one window, as in the S-tests of `skimmer.rs`.
fn window_scene(n: usize, secs: f64, seed: u64) -> Vec<Frame> {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    render_iq(&IqScene {
        seed,
        sample_rate: WINDOW_RATE,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations: (0..n)
            .map(|k| IqStation {
                text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
                wpm: 18.0 + (k % 7) as f64 * 3.0,
                offset_hz: -90_000.0 + (k as f64 + 0.5) * (180_000.0 / n as f64) + 137.0,
                snr_db: 8.0 + 18.0 * ((k * 37) % n) as f64 / n as f64,
                start_s: 0.2 * (k % 5) as f64,
                repeat_gap_s: Some(1.0),
                carrier: false,
            })
            .collect(),
    })
}

#[test]
fn the_skimmer_events_are_the_same() {
    let secs = 8.0;
    let sizes = [(3usize, 24usize), (10, 14), (17, 8)];
    let scenes: Vec<(usize, Vec<Frame>)> = sizes
        .iter()
        .map(|&(k, n)| (k, window_scene(n, secs, 50 + k as u64)))
        .collect();
    let len = scenes[0].1.len();
    let mut rng = Rng::from_seed(31);
    let noise: Vec<Frame> = (0..len)
        .map(|_| ((rng.normal() * 0.007) as f32, (rng.normal() * 0.007) as f32))
        .collect();
    let frames: Vec<&[Frame]> = (0..WINDOWS)
        .map(|k| {
            scenes
                .iter()
                .find(|s| s.0 == k)
                .map_or(&noise[..], |s| &s.1[..])
        })
        .collect();
    let model = load_model(Path::new("../../models/cw-v1-s-v6")).unwrap();
    // up to T44.31 the first was 0x2355_f968_e86e_797b: two tracks (20 characters) were opened and lost their decoder in the same step;
    // they are not opened any more, everything else is the same (`docs/results/t4431-skimmer-tracone-tory.md`). The second is the
    // skimmer since T70.6: the gate of 11 dB and the limit of the AFC.
    for (before, want) in [
        (true, 0xe7b0_e6be_edee_fa29u64),
        (false, 0xfa01_2126_f81b_874c),
    ] {
        let mut cfg = SkimConfig::new(7_100_000.0);
        // fewer decoders than tracks: the budget is shared and tracks are shed
        cfg.max_tracks = 30;
        if before {
            (cfg.afc, cfg.gate_db) = (AfcRange(None), 12.0);
        }
        let mut sk = SkimmerBand::new(cfg, model.clone(), false).unwrap();
        let mut ev = Vec::new();
        sk.push_windows(&frames, &mut ev).unwrap();
        sk.finish(&mut ev).unwrap();
        let mut h = SEED;
        let mut closed = 0usize;
        for e in &ev {
            if matches!(e.event, cw_iq::live::LiveEvent::Closed { .. }) {
                closed += 1;
            }
            fnv_bytes(&mut h, format!("{}:{:?}", e.window, e.event).as_bytes());
        }
        println!(
            "skimmer before {before}: {} events, {closed} closed, fingerprint {h:#018x}",
            ev.len()
        );
        assert!(closed > 20, "only {closed} tracks closed");
        assert_eq!(h, want, "before T70.6: {before}");
    }
}
