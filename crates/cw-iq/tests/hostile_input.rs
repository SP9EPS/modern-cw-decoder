#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2 (moved from `cw-wide` in T43.1a): IQ files and their text parsers from outside must give an
//! error or a sane value, never a panic, a hang or an allocation driven by a header field.

use cw_iq::iqfile::{header_bytes, parse_file_name, parse_xattr, IqHeader, IqReader, SampleFormat};
use cw_testkit::hostile;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-iq-hostile-{}-{name}", std::process::id()))
}

fn valid_iq(format: SampleFormat, frames: usize) -> Vec<u8> {
    let spec = IqHeader {
        sample_rate: 192_000,
        format,
        center_hz: Some(7_020_000.0),
        start_unix: Some(1_700_000_000.0),
    };
    let mut v = header_bytes(&spec, Some(frames as u64)).to_vec();
    v.extend(std::iter::repeat_n(0x11u8, frames * format.frame_bytes()));
    v
}

/// Opens the bytes as an IQ file and reads everything: errors are fine, panics are not.
fn exercise(bytes: &[u8], tag: &str) {
    let p = tmp(tag);
    std::fs::write(&p, bytes).unwrap();
    if let Ok(mut r) = IqReader::open(&p) {
        let frames = r.meta().frames;
        assert!(
            frames <= bytes.len() as u64,
            "frames {frames} from {} bytes",
            bytes.len()
        );
        let mut buf = Vec::new();
        let _ = r.read(&mut buf, 100_000);
        assert!(buf.len() <= bytes.len());
        let _ = r.seek(frames);
        let _ = r.seek(frames.saturating_add(1));
        let _ = r.seek(u64::MAX);
        let _ = r.read(&mut buf, usize::MAX);
    }
    std::fs::remove_file(&p).ok();
}

#[test]
fn iq_files_empty_truncated_random_and_mutated() {
    let valid = valid_iq(SampleFormat::S16, 200);
    exercise(&valid, "ok");
    for (i, c) in hostile::all_for(&valid, 51).iter().enumerate() {
        exercise(c, &format!("a{}", i % 4));
    }
    let valid_24 = valid_iq(SampleFormat::S24, 100);
    exercise(&valid_24, "ok24");
    for (i, c) in hostile::all_for(&valid_24, 53).iter().enumerate() {
        exercise(c, &format!("c{}", i % 4));
    }
    let valid_f = valid_iq(SampleFormat::F32, 50);
    for (i, c) in hostile::mutations(&valid_f, 52, 400).iter().enumerate() {
        exercise(c, &format!("b{}", i % 4));
    }
}

#[test]
fn iq_header_fields_at_extremes() {
    // RIFF + fmt + data assembled by hand; every field set to zero / maximum in turn
    let build = |tag: u16, ch: u16, rate: u32, bits: u16, fmt_len: u32, data_len: u32| {
        let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        v.extend_from_slice(&fmt_len.to_le_bytes());
        v.extend_from_slice(&tag.to_le_bytes());
        v.extend_from_slice(&ch.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&0u16.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.extend_from_slice(&[0u8; 64]);
        v
    };
    let mut n = 0;
    for &tag in &[0u16, 1, 3, 0xFFFE, u16::MAX] {
        for &ch in &[0u16, 1, 2, u16::MAX] {
            for &rate in &[0u32, 1, 192_000, u32::MAX] {
                for &bits in &[0u16, 16, 24, 32, u16::MAX] {
                    for &fl in &[0u32, 15, 16, 18, 40, u32::MAX] {
                        for &dl in &[0u32, 1, 63, 64, u32::MAX] {
                            n += 1;
                            if n % 5 == 0 {
                                exercise(&build(tag, ch, rate, bits, fl, dl), "ext");
                            }
                        }
                    }
                }
            }
        }
    }
    // chunks before `data` that claim 4 GB: skipped by seeking, never allocated
    let mut v = b"RIFF\0\0\0\0WAVE".to_vec();
    v.extend_from_slice(b"LIST");
    v.extend_from_slice(&u32::MAX.to_le_bytes());
    v.extend_from_slice(&[0u8; 32]);
    exercise(&v, "list");
    let mut v = b"RIFF\0\0\0\0WAVEauxi".to_vec();
    v.extend_from_slice(&u32::MAX.to_le_bytes());
    v.extend_from_slice(&[0u8; 32]);
    exercise(&v, "auxi");
    // endless chain of tiny chunks (the walk must end with the file)
    let mut v = b"RIFF\0\0\0\0WAVE".to_vec();
    for _ in 0..50_000 {
        v.extend_from_slice(b"JUNK\0\0\0\0");
    }
    exercise(&v, "junk");
}

#[test]
fn iq_sidecar_xattr_garbage_and_oversize() {
    let p = tmp("side.wav");
    std::fs::write(&p, valid_iq(SampleFormat::S16, 10)).unwrap();
    let mut x = p.as_os_str().to_owned();
    x.push(".xattr");
    let x = PathBuf::from(x);
    for c in hostile::all_for(
        b"user.frequency=\"7020000\"\nuser.samprate=\"192000\"\n",
        53,
    ) {
        std::fs::write(&x, &c).unwrap();
        let r = IqReader::open(&p);
        assert!(
            r.is_ok(),
            "a bad sidecar must not stop the file from opening"
        );
    }
    // over the limit: ignored, the file still opens
    std::fs::write(
        &x,
        vec![b'a'; (cw_iq::iqfile::MAX_XATTR_BYTES + 10) as usize],
    )
    .unwrap();
    assert!(IqReader::open(&p).unwrap().meta().xattr.is_empty());
    std::fs::remove_file(&x).ok();
    std::fs::remove_file(&p).ok();
}

#[test]
fn xattr_and_file_name_text_parsers() {
    for c in hostile::all_for(b"user.a=\"b\"\n", 54) {
        let _ = parse_xattr(&String::from_utf8_lossy(&c));
    }
    for c in hostile::all_for(b"20231114T221320Z_7020000_usb.wav", 55) {
        let _ = parse_file_name(&String::from_utf8_lossy(&c));
    }
    for n in [
        "",
        ".wav",
        ".tmp",
        "9",
        "k",
        "5k2023-11-14T22:13:20.5Z",
        "99999999999k9999-99-99T99:99:99.9Z",
        "99999999999999999999T999999Z_99999999999999999999999_usb",
        "ż_ż_ż",
        "20231114T221320Z_1e999_usb",
    ] {
        let _ = parse_file_name(n);
    }
    let _ = parse_file_name(&hostile::long_line('9', 1_000_000));
    let _ = parse_xattr(&hostile::long_line('u', 1_000_000));
}

/// T43.1b: the reader over memory with hostile bytes and a length that lies (shorter, longer, `u64::MAX`): an error or
/// a sane reader, never a panic or an allocation driven by the length.
#[test]
fn reader_over_memory_survives_hostile_bytes_and_a_lying_length() {
    let valid = valid_iq(SampleFormat::S16, 200);
    let mut inputs: Vec<Vec<u8>> = hostile::all_for(&valid, 81);
    inputs.extend(hostile::mutations(&valid, 82, 300));
    inputs.push(valid.clone());
    for bytes in inputs {
        for len in [
            0,
            bytes.len() as u64,
            bytes.len() as u64 / 2,
            bytes.len() as u64 + 1000,
            u64::MAX,
        ] {
            let r = IqReader::from_reader(
                std::io::Cursor::new(bytes.clone()),
                len,
                "mem.wav",
                Some("user.frequency=\"x\"\n"),
            );
            if let Ok(mut r) = r {
                let mut out = Vec::new();
                // reading past the real end is an error, not a panic
                let _ = r.read(&mut out, 100_000);
                let _ = r.seek(0);
                let _ = r.read(&mut out, usize::MAX);
            }
        }
    }
}

/// T43.1c: a valid `WAVE_FORMAT_EXTENSIBLE` file (24-bit PCM) mutated, truncated and filled with random bytes.
#[test]
fn extensible_header_survives_mutation() {
    let mut fmt = Vec::new();
    for v in [0xFFFEu16, 2] {
        fmt.extend_from_slice(&v.to_le_bytes());
    }
    fmt.extend_from_slice(&96_000u32.to_le_bytes());
    fmt.extend_from_slice(&(96_000u32 * 6).to_le_bytes());
    for v in [6u16, 24, 22, 24] {
        fmt.extend_from_slice(&v.to_le_bytes());
    }
    fmt.extend_from_slice(&3u32.to_le_bytes());
    fmt.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
    ]);
    let mut valid = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    valid.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    valid.extend_from_slice(&fmt);
    valid.extend_from_slice(b"data");
    valid.extend_from_slice(&600u32.to_le_bytes());
    valid.extend(std::iter::repeat_n(0x5Au8, 600));
    exercise(&valid, "ext-ok");
    let p = tmp("ext-valid");
    std::fs::write(&p, &valid).unwrap();
    let r = IqReader::open(&p).unwrap();
    assert_eq!((r.meta().format, r.meta().frames), (SampleFormat::S24, 100));
    std::fs::remove_file(&p).ok();
    for (i, c) in hostile::all_for(&valid, 91).iter().enumerate() {
        exercise(c, &format!("e{}", i % 4));
    }
    for (i, c) in hostile::mutations(&valid, 92, 500).iter().enumerate() {
        exercise(c, &format!("f{}", i % 4));
    }
}
