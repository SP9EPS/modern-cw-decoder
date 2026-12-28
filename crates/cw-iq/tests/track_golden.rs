#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// the fingerprints are bit-exact hashes of float output, which differs between platforms (libm), so the test runs off Windows only
#![cfg(not(windows))]
//! T44.24 E1: the conversion of one signal of a 384 kS/s window to audio ([`Ddc`]) and its decoding ([`TrackDecoder`], the neural
//! decoder) give exactly the same output as before they were made faster. Fingerprints (FNV-1a of the bits, or of the `Debug`
//! text) taken from the code before the change (`docs/QUESTIONS.md`, T44.24).
//! The decoder is the one without a limit of its AFC (`AfcRange(None)`), as it was then; the limit is of T70.6 (`tests/afc_range.rs`).
//!   cargo test -p cw-iq --release --test track_golden

use cw_iq::ddc::Ddc;
use cw_iq::trackdec::{load_model, AfcRange, TrackDecoder, TRACK_PITCH_HZ, TRACK_WIDTH_HZ};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::Path;

const RATE: u32 = 384_000;
const SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv_bytes(h: &mut u64, b: &[u8]) {
    for &b in b {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// Three stations and noise, 12 s.
fn scene() -> Vec<(f32, f32)> {
    let st = |text: &str, wpm: f64, offset_hz: f64, snr_db: f64| IqStation {
        text: text.to_string(),
        wpm,
        offset_hz,
        snr_db,
        start_s: 0.4,
        repeat_gap_s: Some(1.0),
        carrier: false,
    };
    render_iq(&IqScene {
        seed: 4424,
        sample_rate: RATE,
        duration_s: 12.0,
        noise_dbfs: -40.0,
        stations: vec![
            st("CQ TEST SP9ABC SP9ABC", 24.0, -61_234.5, 14.0),
            st("DL1XYZ 5NN 14", 31.0, 103_000.0, 9.0),
            st("CQ CQ DE OH2BH K", 18.0, 417.0, 22.0),
        ],
    })
}

/// The audio of the signal at `f_bb`, the input cut into pieces of odd sizes.
fn audio(iq: &[(f32, f32)], f_bb: f64, gain: f64) -> Vec<f32> {
    let mut d = Ddc::new(RATE, f_bb, TRACK_PITCH_HZ, TRACK_WIDTH_HZ, gain).unwrap();
    let mut out = Vec::new();
    let sizes = [1usize, 95, 96, 97, 511, 513, 16_384, 38_400, 100_003];
    let (mut at, mut k) = (0usize, 0usize);
    while at < iq.len() {
        let n = sizes[k % sizes.len()].min(iq.len() - at);
        d.process(&iq[at..at + n], &mut out);
        at += n;
        k += 1;
    }
    d.finish(&mut out);
    out
}

#[test]
fn the_converter_and_the_track_decoder_give_the_same_bits() {
    let iq = scene();
    let model = load_model(Path::new("../../models/cw-v1-s-v6")).unwrap();
    let mut ha = SEED;
    let mut ht = SEED;
    let mut chars = 0usize;
    // the last frequency has no station: noise alone, and a frequency that is not a whole number of Hz
    for (f_bb, gain) in [
        (-61_234.5, 30.0),
        (103_000.0, 55.0),
        (417.0, 12.5),
        (-150_000.25, 40.0),
    ] {
        let a = audio(&iq, f_bb, gain);
        for v in &a {
            fnv_bytes(&mut ha, &v.to_bits().to_le_bytes());
        }
        let mut dec = TrackDecoder::new(model.clone()).unwrap();
        dec.set_afc_range(AfcRange(None));
        // pieces that are not multiples of the engine's blocks
        for c in a.chunks(3001) {
            dec.push(c);
        }
        dec.finish();
        chars += dec.n_chars();
        println!("{f_bb}: {:?}", dec.text());
        fnv_bytes(&mut ht, format!("{:?}", dec.chars()).as_bytes());
        for (t, f) in dec.freq_track() {
            fnv_bytes(&mut ht, &t.to_bits().to_le_bytes());
            fnv_bytes(&mut ht, &f.to_bits().to_le_bytes());
        }
        for (t, l) in dec.level_track() {
            fnv_bytes(&mut ht, &t.to_bits().to_le_bytes());
            fnv_bytes(&mut ht, &l.to_bits().to_le_bytes());
        }
    }
    println!("audio fingerprint {ha:#018x}, track fingerprint {ht:#018x}, {chars} characters");
    assert!(chars >= 40, "only {chars} characters decoded");
    assert_eq!(ha, 0xdbd0_db18_0f81_263a);
    // T70.6: the decoder as it is made, with the limit of the AFC, on a tone 20 Hz from the station: the text and where the AFC was
    let mut hl = SEED;
    let mut dec = TrackDecoder::new(model).unwrap();
    for c in audio(&iq, -61_254.5, 30.0).chunks(3001) {
        dec.push(c);
    }
    dec.finish();
    fnv_bytes(&mut hl, dec.text().as_bytes());
    for (t, f) in dec.freq_track() {
        assert!((f - TRACK_PITCH_HZ).abs() < 8.0 + 1e-6, "{f}");
        fnv_bytes(&mut hl, &t.to_bits().to_le_bytes());
        fnv_bytes(&mut hl, &f.to_bits().to_le_bytes());
    }
    println!("with the limit {hl:#018x}: {:?}", dec.text());
    assert_eq!(hl, WITH_THE_LIMIT);
    // The track fingerprint covers the neural readout (floating point inside tract), so its bits depend on the CPU
    // kernels: one fingerprint per recorded machine class (the first is the original recording, T44.25; the second is the
    // Ryzen 7 5800U of the development machine, recorded 2026-12-17). The audio fingerprint above is the same on both.
    const KNOWN_HT: [(&str, u64); 2] = [
        ("cloud Xeon, AVX2", 0xeebd_4dfa_4a4f_055a),
        ("Ryzen 7 5800U", 13_355_705_611_939_783_375),
    ];
    assert!(
        KNOWN_HT.iter().any(|(_, k)| *k == ht),
        "{ht:#x} is a fingerprint of no recorded machine: {KNOWN_HT:#x?}"
    );
}

/// The text and the frequencies of the AFC (T70.6); no confidences, so it does not depend on the kernels of the processor.
const WITH_THE_LIMIT: u64 = 0x1aac_1c76_f708_b0b6;
