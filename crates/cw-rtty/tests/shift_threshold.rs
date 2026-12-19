#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! K3 threshold of the decision of 2026-11-30: CER of the RTTY receiver at the
//! wide shifts 425 and 850 Hz against 170 Hz, in AWGN, 45.45 Bd, centre 2210 Hz.
//!
//! The threshold test (`k3_threshold`, slow, `#[ignore]`) asserts the threshold of the entry and fails when it is
//! exceeded; the fast test `wide_shifts_decode_in_noise` is a small regression guard that runs with every `cargo test`.
//!
//! Measurement: `cargo test --release -p cw-rtty --test shift_threshold -- --ignored --nocapture`.

use cw_core::rng::{mix, Rng};
use cw_core::score::CerAccum;
use cw_core::token;
use cw_rtty::{decode_clip, tokens_of, Decision, RttyConfig};
use cw_sim::rtty::{render, RttyScenario};

/// Transmissions per shift and SNR (threshold: 20 of about 40 characters).
const CLIPS: u64 = 20;
/// Seed of the texts and the noise.
const SEED: u64 = 0x4B33;

/// A text of 40 characters: words of five from letters and digits.
fn text(clip: u64) -> String {
    let mut rng = Rng::from_seed(mix(SEED ^ clip));
    (0..40)
        .map(|i| {
            if i % 6 == 5 {
                ' '
            } else {
                char::from(*rng.pick(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"))
            }
        })
        .collect()
}

/// CER [%] over (`None`: the receiver does not accept the shift) `clips` transmissions at `shift_hz` and `snr_db`, with the receiver at the same shift.
fn cer(shift_hz: f64, snr_db: f64, clips: u64) -> Option<f64> {
    let mut acc = CerAccum::default();
    for clip in 0..clips {
        let t = text(clip);
        let mut sc = RttyScenario::clean(&t, mix(SEED ^ clip ^ 0xABCD));
        sc.tx.shift_hz = shift_hz;
        sc.snr_db = Some(snr_db);
        let (audio, l) = render(&sc).unwrap();
        let cfg = RttyConfig {
            shift_hz,
            ..RttyConfig::default()
        };
        let (chars, _) = decode_clip(&audio, &cfg, Decision::Plain).ok()?;
        acc.add(
            &token::decode(&l.tokens),
            &token::decode(&tokens_of(&chars)),
        );
    }
    Some(100.0 * acc.cer())
}

/// The K3 table: CER at +10 and +3 dB for 170, 425 and 850 Hz and the verdict.
#[test]
#[ignore]
fn k3_threshold() {
    println!("shift_hz cer_+10 cer_+3");
    let mut rows = Vec::new();
    for shift in [170.0, 425.0, 850.0] {
        let (Some(a), Some(b)) = (cer(shift, 10.0, CLIPS), cer(shift, 3.0, CLIPS)) else {
            println!("{shift} not accepted");
            continue;
        };
        println!("{shift} {a:.3} {b:.3}");
        rows.push((shift, a, b));
    }
    // for information (not part of the threshold): the same CER at lower SNR
    println!("shift_hz cer_0 cer_-3 cer_-6 (information)");
    for shift in [170.0, 425.0, 850.0] {
        let v: Vec<String> = [0.0, -3.0, -6.0]
            .iter()
            .map(|&snr| cer(shift, snr, CLIPS).map_or("-".into(), |c| format!("{c:.3}")))
            .collect();
        println!("{shift} {}", v.join(" "));
    }
    assert_eq!(rows.len(), 3, "a shift of the table is not accepted");
    let ref3 = rows[0].2;
    for &(shift, a, b) in rows.iter().skip(1) {
        let ok10 = a <= 1.0;
        let ok3 = b <= 1.5 * ref3;
        println!(
            "{shift} Hz: +10 dB <= 1.0 %: {ok10}; +3 dB <= 1.5 x CER(170) = {:.3} %: {ok3}",
            1.5 * ref3
        );
        // the threshold of the entry of 2026-11-30 (unchanged): +10 dB at most 1.0 %, +3 dB at most 1.5 x the CER of 170 Hz
        assert!(ok10, "{shift} Hz at +10 dB: CER {a:.3} % > 1.0 %");
        assert!(
            ok3,
            "{shift} Hz at +3 dB: CER {b:.3} % > {:.3} %",
            1.5 * ref3
        );
    }
}

/// Four clips at +10 dB for 425 and 850 Hz: CER of at most 1 % (the same limit as the threshold), a few seconds.
#[test]
fn wide_shifts_decode_in_noise() {
    for shift in [425.0, 850.0] {
        let c = cer(shift, 10.0, 4).expect("the shift is accepted");
        assert!(c <= 1.0, "{shift} Hz at +10 dB: CER {c:.3} %");
    }
}
