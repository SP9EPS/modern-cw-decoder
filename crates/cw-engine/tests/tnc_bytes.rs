#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security review S5: what can decoded-from-air text cause to be written to the serial port?
//! Whatever the sender keys, the decoder only produces vocabulary tokens, and the sink turns
//! them into printable ASCII (0x20..=0x7E) and `\r\n`: no control byte, no escape sequence, no
//! byte above 0x7F can reach the port.

use cw_core::consts::VOCAB;
use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_engine::{EngineEvent, TncWriter};

fn ch(token: u8, t: f64) -> EngineEvent {
    EngineEvent::Char {
        channel: 0,
        ch: DecodedChar::new(token, t, 1.0),
    }
}

fn only_safe(bytes: &[u8]) {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            0x20..=0x7e => i += 1,
            b'\r' => {
                assert_eq!(bytes.get(i + 1), Some(&b'\n'), "a lone CR at {i}");
                i += 2;
            }
            b => panic!("byte {b:#04x} at {i} must never reach the port"),
        }
    }
}

#[test]
fn every_token_of_the_vocabulary_gives_only_printable_ascii() {
    for token in 0..=255u8 {
        // ids outside the vocabulary (a damaged model cannot make one, but check anyway)
        let mut w = TncWriter::new(Vec::new());
        w.event(&ch(token, 1.0)).unwrap();
        w.event(&ch(token, 1.1)).unwrap();
        w.finish().unwrap();
        only_safe(w.get_ref());
        if usize::from(token) < VOCAB {
            assert!(
                w.get_ref().len() <= 2 * 8 + 2,
                "token {token} gave {} bytes",
                w.get_ref().len()
            );
        }
    }
}

#[test]
fn random_streams_with_odd_times_never_produce_a_control_byte() {
    let mut rng = Rng::from_seed(2026_1123);
    let times = [
        0.0,
        -5.0,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        12.5,
    ];
    for _ in 0..200 {
        let mut w = TncWriter::new(Vec::new());
        for k in 0..300 {
            let token = (rng.next_u64() % 256) as u8;
            let t = if rng.bool(0.1) {
                times[(rng.next_u64() % times.len() as u64) as usize]
            } else {
                f64::from(k) * 0.1
            };
            w.event(&ch(token, t)).unwrap();
            if rng.bool(0.05) {
                w.tick(t + 10.0).unwrap();
            }
            if rng.bool(0.02) {
                w.event(&EngineEvent::ChannelClosed {
                    channel: 0,
                    time_s: t,
                })
                .unwrap();
            }
        }
        w.finish().unwrap();
        only_safe(w.get_ref());
    }
}
