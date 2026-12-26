#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The wire format of CWIQ/1 (T44.3): round trips, limits, hostile bytes, the cost of the codec (threshold K1a, K1c).

use cw_sdr::proto::*;
use cw_sdr::{LinkState, Mark, MarkKind, Settings};
use cw_testkit::hostile;
use std::io::Cursor;
use std::time::Instant;

fn frames(n: usize) -> Vec<(f32, f32)> {
    (0..n)
        .map(|k| {
            (
                ((k % 2000) as f32 - 1000.0) / 1100.0,
                ((k * 7 % 2000) as f32 - 1000.0) / 1100.0,
            )
        })
        .collect()
}

fn payload_of(wire: &[u8]) -> (FrameKind, Vec<u8>) {
    let mut buf = Vec::new();
    let kind = read_frame(&mut Cursor::new(wire), &mut buf).unwrap();
    (kind, buf)
}

#[test]
fn data_round_trips_in_both_formats() {
    let f = frames(1000);
    for fmt in [SampleFormat::Cs16, SampleFormat::Cf32] {
        let mut w = Vec::new();
        encode_data(&mut w, 123_456, fmt, &f);
        let (kind, p) = payload_of(&w);
        assert_eq!(kind, FrameKind::Data);
        let mut got = Vec::new();
        let h = decode_data(&p, &mut got).unwrap();
        assert_eq!((h.first_frame, h.format, h.count), (123_456, fmt, 1000));
        let tol = if fmt == SampleFormat::Cs16 {
            1.0 / 32768.0
        } else {
            0.0
        };
        assert!(
            f.iter()
                .zip(&got)
                .all(|(a, b)| (a.0 - b.0).abs() <= tol && (a.1 - b.1).abs() <= tol),
            "{fmt:?}"
        );
    }
    // out-of-range samples are clamped in cs16; not-a-number and infinity become 0 in cf32
    let mut w = Vec::new();
    encode_data(
        &mut w,
        0,
        SampleFormat::Cs16,
        &[(2.0, -2.0), (f32::NAN, 0.5)],
    );
    let (_, p) = payload_of(&w);
    let mut got = Vec::new();
    decode_data(&p, &mut got).unwrap();
    assert_eq!(got[0], (32767.0 / 32768.0, -1.0));
    assert_eq!(got[1].0, 0.0);
    let mut w = Vec::new();
    encode_data(&mut w, 0, SampleFormat::Cf32, &[(f32::NAN, f32::INFINITY)]);
    let (_, p) = payload_of(&w);
    decode_data(&p, &mut got).unwrap();
    assert_eq!(got, vec![(0.0, 0.0)]);
}

#[test]
fn data_longer_than_the_limit_is_cut_and_bad_payloads_are_refused() {
    let mut w = Vec::new();
    encode_data(&mut w, 0, SampleFormat::Cs16, &frames(MAX_DATA_FRAMES + 50));
    let (_, p) = payload_of(&w);
    let mut got = Vec::new();
    assert_eq!(decode_data(&p, &mut got).unwrap().count, MAX_DATA_FRAMES);
    assert!(
        decode_data(&p[..p.len() - 1], &mut got).is_err(),
        "length does not match the count"
    );
    assert!(decode_data(&p[..5], &mut got).is_err());
    let mut bad = p.clone();
    bad[8] = 9;
    assert!(decode_data(&bad, &mut got).is_err(), "unknown format");
    let mut huge = p[..13].to_vec();
    huge[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode_data(&huge, &mut got),
        Err(WireError::Invalid(_))
    ));
}

#[test]
fn every_marker_round_trips_and_wrong_ones_are_refused() {
    let marks = [
        MarkKind::Gap { lost: Some(40) },
        MarkKind::Gap { lost: None },
        MarkKind::Retune {
            center_hz: 7_010_000.5,
        },
        MarkKind::Rate {
            sample_rate: 96_000,
        },
        MarkKind::State(LinkState::NotResponding),
        MarkKind::State(LinkState::Ended),
    ];
    for (k, kind) in marks.into_iter().enumerate() {
        let m = Mark {
            at_frame: 1000 + k as u64,
            kind,
        };
        let mut w = Vec::new();
        encode_mark(&mut w, &m);
        let (fk, p) = payload_of(&w);
        assert_eq!(fk, FrameKind::Mark);
        assert_eq!(decode_mark(&p).unwrap(), m);
    }
    let mut w = Vec::new();
    encode_mark(
        &mut w,
        &Mark {
            at_frame: 0,
            kind: MarkKind::Retune { center_hz: 1.0 },
        },
    );
    let (_, mut p) = payload_of(&w);
    p[9..17].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(decode_mark(&p).is_err());
    p[9..17].copy_from_slice(&1.0e12f64.to_le_bytes());
    assert!(decode_mark(&p).is_err());
    assert!(decode_mark(&[]).is_err());
    assert!(decode_mark(&[0; 9]).is_err());
}

#[test]
fn frames_over_the_size_limit_are_refused_before_any_allocation() {
    let mut hdr = vec![2u8];
    hdr.extend_from_slice(&u32::MAX.to_le_bytes());
    let mut buf = Vec::new();
    assert!(matches!(
        read_frame(&mut Cursor::new(&hdr), &mut buf),
        Err(WireError::Oversize(_))
    ));
    assert_eq!(buf.capacity(), 0);
    assert!(matches!(
        read_frame(&mut Cursor::new(vec![99u8, 0, 0, 0, 0]), &mut buf),
        Err(WireError::BadKind(99))
    ));
    assert!(matches!(
        read_frame(&mut Cursor::new(Vec::<u8>::new()), &mut buf),
        Err(WireError::Eof)
    ));
    assert!(matches!(
        read_frame(&mut Cursor::new(vec![2u8, 5, 0]), &mut buf),
        Err(WireError::Io(_))
    ));
    let mut w = Vec::new();
    encode_text(&mut w, FrameKind::Log, "hello");
    w.pop();
    assert!(
        read_frame(&mut Cursor::new(w), &mut buf).is_err(),
        "cut in the payload"
    );
}

#[test]
fn text_frames_are_cut_at_a_character_boundary() {
    let long: String = "ł".repeat(MAX_PAYLOAD);
    let mut w = Vec::new();
    encode_text(&mut w, FrameKind::Log, &long);
    let (_, p) = payload_of(&w);
    assert!(p.len() <= MAX_PAYLOAD && std::str::from_utf8(&p).is_ok());
}

#[test]
fn requests_parse_and_are_range_checked() {
    let ok = r#"{"cmd":"open","device":"sim:1","center_hz":7010000.0,"sample_rate":96000,"format":"cf32","gain_db":20.0,"agc":false,"antenna":"RX"}"#;
    let r = Request::parse(ok).unwrap();
    assert_eq!(Request::parse(r.to_line().trim()).unwrap(), r);
    assert_eq!(Request::parse(r#"{"cmd":"list"}"#).unwrap(), Request::List);
    assert_eq!(
        Request::parse(r#"{"cmd":"close"}"#).unwrap(),
        Request::Close
    );
    assert!(Request::parse(r#"{"cmd":"set","center_hz":14030000.0}"#).is_ok());
    for bad in [
        r#"{"cmd":"open","device":"x","center_hz":-1.0,"sample_rate":96000}"#,
        r#"{"cmd":"open","device":"x","center_hz":1e12,"sample_rate":96000}"#,
        r#"{"cmd":"open","device":"x","center_hz":7e6,"sample_rate":0}"#,
        r#"{"cmd":"open","device":"x","center_hz":7e6,"sample_rate":4000000000}"#,
        r#"{"cmd":"open","device":"x","center_hz":7e6,"sample_rate":96000,"gain_db":1e9}"#,
        r#"{"cmd":"open","device":"a\nb","center_hz":7e6,"sample_rate":96000}"#,
        r#"{"cmd":"open","device":"x","center_hz":7e6,"sample_rate":96000,"extra":1}"#,
        r#"{"cmd":"set","antenna":"\u0000"}"#,
        r#"{"cmd":"fly"}"#,
        r#"[]"#,
        "",
    ] {
        assert!(Request::parse(bad).is_err(), "{bad}");
    }
    let long = format!(
        r#"{{"cmd":"open","device":"{}","center_hz":7e6,"sample_rate":96000}}"#,
        "d".repeat(MAX_TEXT + 1)
    );
    assert!(Request::parse(&long).is_err());
    assert!(Request::parse(&format!("{{\"cmd\":\"list\"}}{}", " ".repeat(MAX_LINE))).is_err());
}

#[test]
fn replies_and_the_hello_are_validated() {
    let s = Settings {
        center_hz: 7.01e6,
        sample_rate: 96_000,
        gain_db: Some(10.0),
        agc: false,
        antenna: None,
    };
    for r in [
        Reply::Ok { settings: None },
        Reply::Ok {
            settings: Some(Settings {
                center_hz: 7e6,
                sample_rate: 96_000,
                gain_db: Some(20.0),
                agc: true,
                antenna: None,
            }),
        },
        Reply::Error {
            message: "no".to_string(),
        },
        Reply::Opened {
            name: "sim".to_string(),
            settings: s.clone(),
        },
        Reply::List {
            devices: vec![DeviceEntry {
                label: "a".to_string(),
                name: "A".to_string(),
            }],
        },
    ] {
        assert_eq!(Reply::parse(&r.to_text()).unwrap(), r);
    }
    let many = Reply::List {
        devices: (0..=MAX_DEVICES)
            .map(|k| DeviceEntry {
                label: k.to_string(),
                name: "x".to_string(),
            })
            .collect(),
    };
    assert!(Reply::parse(&many.to_text()).is_err());
    let mut bad = s;
    bad.sample_rate = 0;
    assert!(Reply::parse(
        &Reply::Opened {
            name: "x".into(),
            settings: bad
        }
        .to_text()
    )
    .is_err());
    assert!(Hello::parse(r#"{"proto":"CWIQ/1","helper":"h"}"#).is_ok());
    assert!(Hello::parse(r#"{"proto":"CWIQ/2","helper":"h"}"#).is_err());
    assert!(Hello::parse(r#"{"proto":"CWIQ/1"}"#).is_err());
}

/// K1c: nothing from the hostile generators makes a parser panic or grow a buffer past its limit.
#[test]
fn hostile_bytes_never_panic_and_never_allocate_past_the_limits() {
    let mut w = Vec::new();
    encode_data(&mut w, 0, SampleFormat::Cs16, &frames(200));
    encode_mark(
        &mut w,
        &Mark {
            at_frame: 5,
            kind: MarkKind::Gap { lost: Some(3) },
        },
    );
    encode_text(
        &mut w,
        FrameKind::Reply,
        &Reply::Ok { settings: None }.to_text(),
    );
    let valid_line =
        br#"{"cmd":"open","device":"sim:1","center_hz":7010000.0,"sample_rate":96000}"#;
    let mut buf = Vec::new();
    let mut scratch = Vec::new();
    for (k, input) in hostile::all_for(&w, 11)
        .into_iter()
        .chain(hostile::all_for(valid_line, 12))
        .enumerate()
    {
        let mut cur = Cursor::new(&input);
        while let Ok(kind) = read_frame(&mut cur, &mut buf) {
            assert!(buf.len() <= MAX_PAYLOAD, "{k}");
            match kind {
                FrameKind::Data => {
                    let _ = decode_data(&buf, &mut scratch);
                    assert!(scratch.len() <= MAX_DATA_FRAMES);
                }
                FrameKind::Mark => {
                    let _ = decode_mark(&buf);
                }
                _ => {
                    if let Ok(t) = std::str::from_utf8(&buf) {
                        let _ = Reply::parse(t);
                        let _ = Hello::parse(t);
                    }
                }
            }
        }
        if let Ok(t) = std::str::from_utf8(&input) {
            for line in t.lines().take(50) {
                let _ = Request::parse(line);
                let _ = Reply::parse(line);
            }
        }
    }
    assert!(buf.capacity() <= 2 * MAX_PAYLOAD + 64);
}

/// K1a: one second of a 2.4 MS/s `cs16` stream is encoded and decoded in at most 100 ms (10 % of a core).
#[test]
fn the_codec_costs_at_most_a_tenth_of_a_core_at_2_4_msps() {
    let block = frames(MAX_DATA_FRAMES);
    let blocks = 2_400_000 / MAX_DATA_FRAMES + 1;
    let mut best = f64::MAX;
    for _ in 0..3 {
        let mut wire = Vec::with_capacity(MAX_DATA_FRAMES * 4 + 32);
        let mut out = Vec::with_capacity(MAX_DATA_FRAMES);
        let t0 = Instant::now();
        let mut sum = 0.0f32;
        for k in 0..blocks {
            wire.clear();
            encode_data(
                &mut wire,
                (k * MAX_DATA_FRAMES) as u64,
                SampleFormat::Cs16,
                &block,
            );
            decode_data(&wire[5..], &mut out).unwrap();
            sum += out[k % out.len()].0;
        }
        best = best.min(t0.elapsed().as_secs_f64());
        assert!(sum.is_finite());
    }
    assert!(
        best <= 0.100,
        "{:.1} ms for 1 s of the stream",
        best * 1000.0
    );
    println!(
        "K1a: {:.1} ms for {} frames",
        best * 1000.0,
        blocks * MAX_DATA_FRAMES
    );
}
