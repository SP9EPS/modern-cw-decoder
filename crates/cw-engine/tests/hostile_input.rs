#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2: files from outside must give an error or a sane value, never a panic, a
//! hang or an unbounded allocation. Parsers: WAV (`wav.rs`), event journal (`eventlog.rs`),
//! annotation (`annotation.rs`), UTC text (`utc.rs`).

use cw_engine::annotation::Annotation;
use cw_engine::eventlog::read_log;
use cw_engine::utc::utc_parse;
use cw_engine::wav::{for_each_block, read_wav, read_wav_frames, wav_info};
use cw_testkit::hostile;
use std::io::Cursor;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-engine-hostile-{}-{name}", std::process::id()))
}

/// A RIFF/WAVE file assembled by hand so that header fields can be set to anything.
fn wav_bytes(
    format: u16,
    channels: u16,
    rate: u32,
    bits: u16,
    block_align: u16,
    data_len: u32,
    body: &[u8],
) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36u32.wrapping_add(body.len() as u32)).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&format.to_le_bytes());
    v.extend_from_slice(&channels.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&rate.wrapping_mul(u32::from(block_align)).to_le_bytes());
    v.extend_from_slice(&block_align.to_le_bytes());
    v.extend_from_slice(&bits.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    v.extend_from_slice(body);
    v
}

fn valid_wav() -> Vec<u8> {
    let body: Vec<u8> = (0..400i16).flat_map(|i| (i * 50).to_le_bytes()).collect();
    wav_bytes(1, 1, 12000, 16, 2, body.len() as u32, &body)
}

/// Runs every WAV entry point on the bytes; none may panic.
fn exercise_wav(bytes: &[u8], tag: &str) {
    let p = tmp(tag);
    std::fs::write(&p, bytes).unwrap();
    let _ = read_wav(&p);
    let _ = wav_info(&p);
    let _ = read_wav_frames(&p, 0, 100);
    let _ = read_wav_frames(&p, u64::MAX, u64::MAX);
    let _ = read_wav_frames(&p, 10, u64::MAX);
    let _ = for_each_block(&p, 0, u64::MAX, 0, |_| {});
    let _ = for_each_block(&p, u64::MAX, 5, 64, |_| {});
    std::fs::remove_file(&p).ok();
}

#[test]
fn wav_empty_truncated_garbage_and_mutated() {
    let valid = valid_wav();
    assert!(read_wav_path(&valid).is_ok(), "the sample must be valid");
    let mut cases = hostile::all_for(&valid, 11);
    cases.truncate(400); // the long lines add nothing for a binary format
    for (i, c) in cases.iter().enumerate() {
        exercise_wav(c, &format!("a{}", i % 8));
    }
}

fn read_wav_path(bytes: &[u8]) -> Result<(Vec<f32>, u32), cw_engine::error::WavError> {
    // a file of its own for every call: the tests of this binary run in parallel, and on
    // Windows a file that another thread still has open cannot be replaced
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = tmp(&format!("v{n}.wav"));
    std::fs::write(&p, bytes).unwrap();
    let r = read_wav(&p);
    std::fs::remove_file(&p).ok();
    r
}

#[test]
fn wav_header_fields_at_extremes() {
    let body = vec![0u8; 64];
    let mut cases = Vec::new();
    for &fmt in &[0u16, 1, 3, 0xfffe, u16::MAX] {
        for &ch in &[0u16, 1, 2, 255, u16::MAX] {
            for &rate in &[0u32, 1, 12000, u32::MAX] {
                for &bits in &[0u16, 8, 16, 32, 64, u16::MAX] {
                    for &ba in &[0u16, 1, 2, u16::MAX] {
                        for &len in &[0u32, 1, 63, 64, u32::MAX] {
                            cases.push(wav_bytes(fmt, ch, rate, bits, ba, len, &body));
                        }
                    }
                }
            }
        }
    }
    // 5*5*4*6*4*5 = 12000 headers; sample them (the others are covered by the mutations)
    for (i, c) in cases.iter().enumerate().filter(|(i, _)| i % 7 == 0) {
        exercise_wav(c, &format!("h{}", i % 4));
    }
}

#[test]
fn wav_header_claims_four_gigabytes_but_the_body_is_tiny() {
    // the claimed length must not decide the allocation: only data that arrives is stored
    let b = wav_bytes(1, 1, 12000, 16, 2, u32::MAX, &[0u8; 32]);
    // 2^31 frames is over MAX_WAV_SAMPLES_IN_MEMORY: refused before anything is allocated
    assert!(read_wav_path(&b).is_err());
    // within the limit but still far more than the body holds: an error or only what is there
    let b = wav_bytes(1, 1, 12000, 16, 2, 400_000_000, &[0u8; 32]);
    if let Ok((x, _)) = read_wav_path(&b) {
        assert!(x.len() <= 16);
    }
    exercise_wav(&b, "claim");
}

#[test]
fn wav_with_sample_rate_zero_is_an_error() {
    let body = vec![0u8; 64];
    let b = wav_bytes(1, 1, 0, 16, 2, 64, &body);
    assert!(read_wav_path(&b).is_err());
}

#[test]
fn wav_with_zero_channels_is_an_error() {
    let body = vec![0u8; 64];
    let b = wav_bytes(1, 0, 12000, 16, 0, 64, &body);
    assert!(read_wav_path(&b).is_err());
}

fn valid_log() -> Vec<u8> {
    let lines = [
        r#"{"kind":"header","version":1,"sample_rate":12000,"source":"live","mode":"single","decoder":"neural"}"#,
        r#"{"kind":"anchor","t_stream":1.0,"unix_s":1700000000.0,"utc":"2023-11-14T22:13:20Z"}"#,
    ];
    lines.join("\n").into_bytes()
}

#[test]
fn event_log_hostile_input_never_panics() {
    let valid = valid_log();
    for (i, c) in hostile::all_for(&valid, 21).iter().enumerate() {
        let r = read_log(Cursor::new(c));
        if i == 0 {
            assert!(r.is_ok()); // empty input: an empty log
        }
    }
    // 100 000 nested brackets: serde_json's depth limit turns this into an error
    let deep = hostile::nested_json(100_000);
    assert!(read_log(Cursor::new(format!("{deep}\n{deep}\n"))).is_err());
    // header with an absurd version and with field extremes
    let big = r#"{"kind":"header","version":4294967295,"sample_rate":4294967295,"source":"x","mode":"m","decoder":"d"}"#;
    assert!(read_log(Cursor::new(format!("{big}\n"))).is_err());
}

#[test]
fn event_log_over_the_size_limit_is_an_error_not_an_allocation() {
    // an endless reader: the cap must stop it (this test would not finish otherwise)
    let r = std::io::BufReader::new(std::io::repeat(b'a'));
    assert!(read_log(r).is_err());
}

#[test]
fn annotation_hostile_input_never_panics() {
    let valid = br#"{"file":"a.wav","segments":[{"t_start":1.0,"t_end":2.0,"freq_hz":700.0,"text":"CQ DE X","status":"auto","wpm":20.0,"level":null}]}"#;
    let p = tmp("ann.json");
    std::fs::write(&p, valid).unwrap();
    let ok = Annotation::load(&p);
    std::fs::remove_file(&p).ok();
    if let Ok(a) = ok {
        let _ = a.check(10.0);
        let _ = a.counts();
    }
    for c in hostile::all_for(valid, 31) {
        std::fs::write(&p, &c).unwrap();
        if let Ok(a) = Annotation::load(&p) {
            let _ = a.check(10.0);
            let _ = a.check(f64::NAN);
            let _ = a.counts();
        }
    }
    std::fs::remove_file(&p).ok();
    assert!(Annotation::load(&p).is_err());
}

#[test]
fn annotation_with_extreme_numbers_is_checked_not_crashed() {
    let json = r#"{"file":"a.wav","segments":[
        {"t_start":1e308,"t_end":-1e308,"freq_hz":1e999,"text":"<","status":"x","wpm":null,"level":null},
        {"t_start":-1,"t_end":0,"freq_hz":-5,"text":"\u0000","status":"","wpm":1e308,"level":null}]}"#;
    let p = tmp("ann2.json");
    std::fs::write(&p, json).unwrap();
    if let Ok(a) = Annotation::load(&p) {
        assert!(!a.check(10.0).is_empty());
    }
    std::fs::remove_file(&p).ok();
}

#[test]
fn utc_parse_hostile_strings() {
    for s in [
        "",
        "Z",
        "2023-11-14T22:13:20Z",
        "9999-99-99T99:99:99Z",
        "0000-00-00T00:00:00Z",
        "2023-11-14T22:13:20ZZ",
        "２０２３-11-14T22:13:20Z",
        &hostile::long_line('9', 1_000_000),
    ] {
        let _ = utc_parse(s);
    }
    for c in hostile::random_bytes(41, 300, 40) {
        let _ = utc_parse(&String::from_utf8_lossy(&c));
    }
}
