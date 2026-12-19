#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// the fingerprints are bit-exact hashes of float output, which differs between platforms (libm), so the test runs off Windows only
#![cfg(not(windows))]
//! T44.22 D1: the wide detector gives exactly the same tracks as before it was made faster. The fingerprint is of the closed tracks,
//! the tracks alive at every 10th row and the final tracks, on a scene of 30 CW stations and on noise; it was taken from the code
//! before the change (`docs/QUESTIONS.md`, T44.22).

use cw_core::rng::Rng;
use cw_iq::detect::WideDetector;
use cw_iq::spectrum::{WideSpectrum, USABLE_FRACTION};
use cw_sim::iq::{render_iq, IqScene, IqStation};

const RATE: u32 = 384_000;

fn fnv(h: &mut u64, s: &str) {
    for b in s.bytes() {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

fn fingerprint(iq: &[(f32, f32)]) -> u64 {
    let fs = f64::from(RATE);
    let mut spec = WideSpectrum::new(RATE).unwrap();
    spec.restart(0);
    let mut det = WideDetector::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut live = Vec::new();
    let mut row = 0u64;
    for c in iq.chunks(16_384) {
        spec.process(c, &mut |s, r| {
            det.push_row(s, r);
            row += 1;
            for t in det.take_closed() {
                fnv(&mut h, &format!("{t:?}"));
            }
            if row.is_multiple_of(10) {
                det.live_tracks_into(&mut live);
                fnv(&mut h, &format!("{live:?}"));
            }
        });
    }
    let fin = det.finish();
    println!("{} final tracks", fin.len());
    for t in fin {
        fnv(&mut h, &format!("{t:?}"));
    }
    h
}

fn scene() -> Vec<(f32, f32)> {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    render_iq(&IqScene {
        seed: 31,
        sample_rate: RATE,
        duration_s: 12.0,
        noise_dbfs: -40.0,
        stations: (0..30)
            .map(|k| IqStation {
                text: format!("CQ TEST DE {} {} K", calls[k % 8], calls[k % 8]),
                wpm: 18.0 + (k % 7) as f64 * 3.0,
                offset_hz: -170_000.0 + k as f64 * 11_300.0 + 137.0 * (k % 3) as f64,
                snr_db: 8.0 + (k % 6) as f64 * 3.0,
                start_s: 0.2 * (k % 5) as f64,
                repeat_gap_s: Some(1.0),
                carrier: false,
            })
            .collect(),
    })
}

fn noise() -> Vec<(f32, f32)> {
    let mut rng = Rng::from_seed(77);
    (0..12 * RATE as usize)
        .map(|_| ((rng.normal() * 0.007) as f32, (rng.normal() * 0.007) as f32))
        .collect()
}

#[test]
fn the_tracks_of_the_detector_are_unchanged() {
    let (a, b) = (fingerprint(&scene()), fingerprint(&noise()));
    println!("GOLDEN scene {a:#018x} noise {b:#018x}");
    assert_eq!(a, GOLDEN_SCENE, "scene");
    assert_eq!(b, GOLDEN_NOISE, "noise");
}

const GOLDEN_SCENE: u64 = 0x6160_2a90_10a9_a46d;
const GOLDEN_NOISE: u64 = 0xc9c2_6337_e1ab_d2a5;
