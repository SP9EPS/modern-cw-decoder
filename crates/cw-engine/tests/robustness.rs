#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Robustness tests (Q5): bad input must not panic and decoding must recover.

use cw_core::decoder::chars_to_string;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_testkit::noise;

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";
const WANT: &str = "CQ TEST SP9ABC 5NN 14";

fn clean_clip() -> Vec<f32> {
    let sc = Scenario {
        seed: 3,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT.into(),
            fist: Fist::machine(20.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 20.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

fn new_engine() -> Engine {
    Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap()
}

/// Feeds `disturbance`, then 6 s of noise and the clean clip; asserts sane events and recovery.
fn recover_after(disturb: impl FnOnce(&mut Engine, &mut Vec<EngineEvent>)) -> Engine {
    let mut e = new_engine();
    let mut ev = Vec::new();
    disturb(&mut e, &mut ev);
    e.push_audio(&noise(0.1, 6 * 8000, 99), &mut ev);
    let mark = ev.len();
    e.push_audio(&clean_clip(), &mut ev);
    e.finish(&mut ev);
    for x in &ev {
        match x {
            EngineEvent::Char { ch, .. } => {
                assert!(ch.time_s.is_finite() && ch.confidence.is_finite());
            }
            EngineEvent::ChannelOpened {
                freq_hz, time_s, ..
            } => {
                assert!(freq_hz.is_finite() && time_s.is_finite());
            }
            EngineEvent::WordCut { time_s, .. } | EngineEvent::ChannelClosed { time_s, .. } => {
                assert!(time_s.is_finite());
            }
            EngineEvent::CallCandidate(c) => {
                assert!(c.t_first.is_finite() && c.t_last.is_finite() && c.mean_conf.is_finite());
            }
            EngineEvent::PileupWord(w) => assert!(w.offset_hz.is_finite()),
            EngineEvent::FinalText { .. } => panic!("no second opinion here"),
            EngineEvent::PileupReset
            | EngineEvent::DialTurned { .. }
            | EngineEvent::Spectrum { .. }
            | EngineEvent::Status { .. }
            | EngineEvent::RecordingStarted { .. }
            | EngineEvent::RecordingStopped
            | EngineEvent::Features { .. }
            | EngineEvent::Revision { .. }
            | EngineEvent::Settled { .. }
            | EngineEvent::KeyRun { .. }
            | EngineEvent::KeyDown { .. }
            | EngineEvent::ZoneWarnings { .. }
            | EngineEvent::DecoderStopped(_)
            | EngineEvent::Error(_) => {}
        }
    }
    let chars: Vec<_> = ev[mark..]
        .iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        })
        .collect();
    let text = chars_to_string(&chars);
    assert!(text.contains(WANT), "did not recover: {text:?}");
    e
}

fn push_n(e: &mut Engine, ev: &mut Vec<EngineEvent>, f: impl Fn(usize) -> f32, n: usize) {
    let x: Vec<f32> = (0..n).map(f).collect();
    e.push_audio(&x, ev);
}

#[test]
fn nan_for_one_second() {
    let e = recover_after(|e, ev| push_n(e, ev, |_| f32::NAN, 8000));
    assert_eq!(e.bad_samples(), 8000);
}

#[test]
fn alternating_infinities() {
    let e = recover_after(|e, ev| {
        push_n(
            e,
            ev,
            |i| {
                if i % 2 == 0 {
                    f32::INFINITY
                } else {
                    f32::NEG_INFINITY
                }
            },
            8000,
        );
    });
    assert_eq!(e.bad_samples(), 8000);
}

#[test]
fn overdriven_square_wave() {
    recover_after(|e, ev| push_n(e, ev, |i| if (i / 8) % 2 == 0 { 1.0 } else { -1.0 }, 16_000));
}

#[test]
fn dc_offset() {
    recover_after(|e, ev| push_n(e, ev, |_| 0.5, 5 * 8000));
}

#[test]
fn digital_silence() {
    recover_after(|e, ev| push_n(e, ev, |_| 0.0, 10 * 8000));
}

#[test]
fn huge_values() {
    let e = recover_after(|e, ev| push_n(e, ev, |_| 1e30, 8000));
    assert_eq!(e.bad_samples(), 8000);
}

#[test]
fn empty_blocks_interleaved() {
    recover_after(|e, ev| {
        let x = noise(0.1, 2 * 8000, 11);
        for b in x.chunks(500) {
            e.push_audio(&[], ev);
            e.push_audio(b, ev);
            e.push_audio(&[], ev);
        }
    });
}

#[test]
fn one_sample_blocks() {
    let e = recover_after(|e, ev| {
        let x = noise(0.1, 100_000, 5);
        for s in x.chunks(1) {
            e.push_audio(s, ev);
        }
    });
    assert!(e.stream_time_s() > 12.5);
}

#[test]
fn level_jumps_of_40_db() {
    // -40 dB -> +40 dB -> -40 dB around the normal level (the sanitiser limit of +-4 allows
    // the primary amplitude 0.1 * 40 = 4.0 at the top)
    recover_after(|e, ev| {
        let clip = clean_clip();
        let scaled = |g: f32| -> Vec<f32> { clip.iter().map(|v| v * g).collect() };
        e.push_audio(&scaled(0.04)[..8000], ev); // quiet
        e.push_audio(&scaled(4.0), ev); // +40 dB
        e.push_audio(&scaled(0.04), ev); // -40 dB
    });
}

#[test]
fn set_mode_every_50_ms() {
    recover_after(|e, ev| {
        let x = noise(0.1, 10 * 8000, 7);
        for (i, b) in x.chunks(400).enumerate() {
            e.push_audio(b, ev);
            let f = 500.0 + 10.0 * (i % 20) as f64;
            e.set_mode(Mode::Fixed { freq_hz: f }, ev);
        }
        e.set_mode(Mode::Fixed { freq_hz: 600.0 }, ev);
    });
}
