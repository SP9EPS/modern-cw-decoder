#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2: noise index and noise WAV files (training data tools) from outside.

use cw_sim::noise_lib::{read_8k, NoiseIndex};
use cw_testkit::hostile;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-sim-hostile-{}-{name}", std::process::id()))
}

fn wav(channels: u16, rate: u32, bits: u16, data_len: u32, body: &[u8]) -> Vec<u8> {
    let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&channels.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&rate.wrapping_mul(2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&bits.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    v.extend_from_slice(body);
    v
}

#[test]
fn noise_wav_hostile() {
    let body = vec![0u8; 400];
    let valid = wav(1, 8000, 16, 400, &body);
    let p = tmp("n.wav");
    std::fs::write(&p, &valid).unwrap();
    assert!(read_8k(&p).is_ok());
    for c in hostile::all_for(&valid, 95) {
        std::fs::write(&p, &c).unwrap();
        let _ = read_8k(&p);
    }
    for (ch, rate, bits, len) in [
        (0u16, 8000u32, 16u16, 400u32),
        (1, 0, 16, 400),
        (1, u32::MAX, 16, 400),
        (1, 1, 16, 400),
        (u16::MAX, 8000, 16, 400),
        (1, 8000, 0, 400),
        (1, 48000, 16, u32::MAX),
        (1, 8000, 16, u32::MAX),
    ] {
        std::fs::write(&p, wav(ch, rate, bits, len, &body)).unwrap();
        let _ = read_8k(&p);
    }
    std::fs::remove_file(&p).ok();
    assert!(read_8k(&p).is_err());
}

#[test]
fn noise_index_hostile() {
    let valid = br#"{"segments":[{"file":"a.wav","start_s":0.0,"len_s":1.0}]}"#;
    let p = tmp("idx.json");
    for c in hostile::all_for(valid, 96) {
        std::fs::write(&p, &c).unwrap();
        let _ = NoiseIndex::load(&p);
    }
    std::fs::remove_file(&p).ok();
    assert!(NoiseIndex::load(&p).is_err());
    assert!(NoiseIndex::cached("/nonexistent/index.json").is_none());
}
