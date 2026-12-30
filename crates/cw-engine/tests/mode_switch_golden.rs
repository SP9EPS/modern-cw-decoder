#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.25 E1: an engine that is not told to stop its own spectrum and detector behaves exactly as before the switch existed, also
//! when the mode changes away from `Fixed` in the middle of a clip. The fingerprints (FNV-1a of the `Debug` text of every event,
//! of the channels and of the detector tracks after every block) were taken from the code before the change
//! (`docs/QUESTIONS.md`, T44.25).
//! The second half: an engine whose spectrum and detector were stopped ([`Engine::stop_track_detection`]) reports in `Fixed`
//! mode exactly what an engine with them reports, and ignores a change to a mode that needs the detector.
//!   cargo test -p cw-engine --release --test mode_switch_golden

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;

const SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(h: &mut u64, text: &str) {
    for &b in text.as_bytes() {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

fn station(text: &str, wpm: f64, freq: f64) -> Station {
    Station {
        text: text.into(),
        fist: Fist::machine(wpm),
        tx: TxParams::clean(freq),
        fading: Fading::None,
    }
}

/// Three stations (600, 900 and 1300 Hz) in noise, a little over 30 s.
fn clip() -> Vec<f32> {
    let rep = |t: &str, n: usize| vec![t; n].join(" ");
    let sc = Scenario {
        seed: 4425,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 30.0,
        primary: station(&rep("CQ TEST SP9ABC SP9ABC", 8), 24.0, 600.0),
        callsigns: vec![],
        snr_db: 18.0,
        qrm: vec![
            QrmStation {
                station: station(&rep("DL1XYZ 5NN 14", 12), 30.0, 900.0),
                rel_db: -4.0,
                start_s: 0.5,
            },
            QrmStation {
                station: station(&rep("CQ CQ DE OH2BH K", 6), 18.0, 1300.0),
                rel_db: -8.0,
                start_s: 3.0,
            },
        ],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

/// The configuration of the tests: `Fixed` at 600 Hz at the start.
fn cfg(decoder: DecoderKind, emit_spectrum: bool) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder,
        afc: true,
        emit_spectrum,
        capture_features: false,
        context: None,
    }
}

/// The neural decoder with the default model.
fn neural() -> DecoderKind {
    DecoderKind::Neural {
        model_dir: PathBuf::from("../../models/cw-v1-s-v6"),
    }
}

/// The text of an event as it was when the fingerprints were taken: without the sound of a row of the spectrum, which came later (FUNC8.2), and
/// without the word that a channel begins in the middle of (T67.69): that event came later, so it leaves no text, and the old one has no `start`.
fn text(mut e: EngineEvent) -> String {
    if let EngineEvent::WordCut { start, .. } = &e {
        return match start {
            true => String::new(),
            false => format!("{e:?}").replace(", start: false", ""),
        };
    }
    if let EngineEvent::Spectrum { sound, .. } = &mut e {
        sound.clear();
        return format!("{e:?}").replace(", sound: []", "");
    }
    format!("{e:?}")
}

/// Runs the clip in blocks of 0.1 s; `at` gives the block before which the mode changes. Returns the fingerprint of everything
/// the engine reports, the number of characters and the number of channels opened.
fn run(cfg: EngineConfig, audio: &[f32], changes: &[(usize, Mode)]) -> (u64, usize, usize) {
    let mut e = Engine::new(cfg).unwrap();
    let mut h = SEED;
    let (mut chars, mut opened) = (0usize, 0usize);
    let mut ev = Vec::new();
    for (i, block) in audio.chunks(800).enumerate() {
        for (_, mode) in changes.iter().filter(|(at, _)| *at == i) {
            e.set_mode(mode.clone(), &mut ev);
        }
        e.push_audio(block, &mut ev);
        fnv(&mut h, &format!("{:?}", e.channels()));
        fnv(&mut h, &format!("{:?}", e.tracks()));
        for x in ev.drain(..) {
            chars += usize::from(matches!(x, EngineEvent::Char { .. }));
            opened += usize::from(matches!(x, EngineEvent::ChannelOpened { .. }));
            fnv(&mut h, &text(x));
        }
    }
    e.finish(&mut ev);
    for x in ev.drain(..) {
        chars += usize::from(matches!(x, EngineEvent::Char { .. }));
        fnv(&mut h, &text(x));
    }
    (h, chars, opened)
}

/// `Fixed` for 8 s, `Multi` for 9 s, `Single` for 7 s, then `Fixed` at another station.
fn changes() -> Vec<(usize, Mode)> {
    vec![
        (80, Mode::Multi { max_channels: 4 }),
        (
            170,
            Mode::Single {
                target_hz: 880.0,
                capture_hz: 150.0,
            },
        ),
        (240, Mode::Fixed { freq_hz: 1300.0 }),
    ]
}

#[test]
fn a_mode_change_out_of_fixed_gives_the_same_events_as_before_classic() {
    let audio = clip();
    assert!(audio.len() > 30 * 8000);
    let got = run(cfg(DecoderKind::Classic, true), &audio, &changes());
    assert_eq!(got, (0xbc2b_4dd8_9f5f_2fd0, 161, 7), "{got:#x?}");
}

#[test]
fn a_mode_change_out_of_fixed_gives_the_same_events_as_before_neural() {
    let audio = clip();
    let got = run(cfg(neural(), false), &audio, &changes());
    let plain = run(cfg(neural(), false), &audio, &[]);
    // The neural readout is floating point inside tract, so its bits depend on the CPU kernels: one fingerprint per
    // recorded machine class (the first is the original recording, T44.24; the second is the Ryzen 7 5800U of the
    // development machine, recorded 2026-12-17). The event structure (155 characters, 7 channels) is the same in both.
    const KNOWN_GOT: [(&str, (u64, usize, usize)); 2] = [
        ("cloud Xeon, AVX2", (0xe555_6c97_f08e_f49a, 155, 7)),
        ("Ryzen 7 5800U", (0xd58b_59b0_f3e7_2b6d, 155, 7)),
    ];
    assert!(
        KNOWN_GOT.iter().any(|(_, k)| *k == got),
        "{got:#x?} is a fingerprint of no recorded machine: {KNOWN_GOT:#x?}"
    );
    const KNOWN_PLAIN: [(&str, (u64, usize, usize)); 2] = [
        ("cloud Xeon, AVX2", (0xfbb6_670d_d3f1_c123, 175, 1)),
        ("Ryzen 7 5800U", (0x0f75_d45e_b4d2_4969, 175, 1)),
    ];
    assert!(
        KNOWN_PLAIN.iter().any(|(_, k)| *k == plain),
        "{plain:#x?} is a fingerprint of no recorded machine: {KNOWN_PLAIN:#x?}"
    );
}

/// Everything an engine reports on `audio` as text, one line per event and one per block for the channels; `stop` asks for
/// [`Engine::stop_track_detection`] first, `step` runs before block `at` (a retune, a shift).
fn report(
    cfg: EngineConfig,
    audio: &[f32],
    stop: bool,
    step: &dyn Fn(usize, &mut Engine, &mut Vec<EngineEvent>),
) -> Vec<String> {
    let mut e = Engine::new(cfg).unwrap();
    if stop {
        assert!(e.stop_track_detection());
        assert!(!e.track_detection());
    }
    let mut out = Vec::new();
    let mut ev = Vec::new();
    for (i, block) in audio.chunks(800).enumerate() {
        step(i, &mut e, &mut ev);
        e.push_audio(block, &mut ev);
        out.push(format!("{:?}", e.channels()));
        out.extend(ev.drain(..).map(|x| format!("{x:?}")));
        if stop {
            assert!(e.tracks().is_empty());
        }
    }
    e.finish(&mut ev);
    out.extend(ev.drain(..).map(|x| format!("{x:?}")));
    out
}

fn no_step(_: usize, _: &mut Engine, _: &mut Vec<EngineEvent>) {}

#[test]
fn without_its_detector_a_fixed_engine_reports_the_same() {
    let audio = clip();
    for (decoder, emit) in [
        (DecoderKind::Classic, false),
        (DecoderKind::Classic, true),
        (neural(), false),
    ] {
        let with = report(cfg(decoder.clone(), emit), &audio, false, &no_step);
        let without = report(cfg(decoder.clone(), emit), &audio, true, &no_step);
        assert!(with.iter().any(|x| x.starts_with("Char")), "{decoder:?}");
        assert_eq!(with.iter().any(|x| x.starts_with("Spectrum")), emit);
        assert_eq!(with, without, "{decoder:?} emit {emit}");
    }
}

#[test]
fn without_its_detector_a_retune_and_a_shift_give_the_same() {
    let audio = clip();
    let step = |i: usize, e: &mut Engine, ev: &mut Vec<EngineEvent>| match i {
        90 => e.set_mode(Mode::Fixed { freq_hz: 900.0 }, ev),
        180 => e.shift_tracks(400.0),
        _ => {}
    };
    let with = report(cfg(neural(), false), &audio, false, &step);
    let without = report(cfg(neural(), false), &audio, true, &step);
    assert_eq!(
        with.iter()
            .filter(|x| x.starts_with("ChannelOpened"))
            .count(),
        2
    );
    assert_eq!(with, without);
}

#[test]
fn without_its_detector_the_engine_stays_fixed() {
    let audio = clip();
    // a change to `Multi` or `Single` is ignored: no event, the channel stays open, the text is that of an engine left alone
    let step = |i: usize, e: &mut Engine, ev: &mut Vec<EngineEvent>| {
        let before = ev.len();
        match i {
            80 => e.set_mode(Mode::Multi { max_channels: 4 }, ev),
            170 => e.set_mode(
                Mode::Single {
                    target_hz: 880.0,
                    capture_hz: 150.0,
                },
                ev,
            ),
            _ => {}
        }
        assert_eq!(ev.len(), before);
    };
    let alone = report(cfg(DecoderKind::Classic, false), &audio, true, &no_step);
    let asked = report(cfg(DecoderKind::Classic, false), &audio, true, &step);
    assert_eq!(alone, asked);
}

#[test]
fn stopping_the_detector_is_refused_outside_fixed_and_after_audio() {
    let audio = clip();
    let mut ev = Vec::new();
    // not in `Single` or `Multi`
    for mode in [
        Mode::Multi { max_channels: 4 },
        Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        },
    ] {
        let mut e = Engine::new(EngineConfig {
            mode,
            ..cfg(DecoderKind::Classic, false)
        })
        .unwrap();
        assert!(!e.stop_track_detection());
        assert!(e.track_detection());
    }
    // not after the detector heard audio
    let mut e = Engine::new(cfg(DecoderKind::Classic, false)).unwrap();
    assert!(e.track_detection());
    e.push_audio(&audio[..8000], &mut ev);
    assert!(!e.stop_track_detection());
    assert!(e.track_detection());
    e.push_audio(&audio[8000..80_000], &mut ev);
    assert!(!e.tracks().is_empty());
    // accepted before the audio; a second call says the same
    let mut e = Engine::new(cfg(DecoderKind::Classic, false)).unwrap();
    assert!(e.stop_track_detection());
    assert!(e.stop_track_detection());
    e.push_audio(&audio[..80_000], &mut ev);
    assert!(e.tracks().is_empty());
}

#[test]
fn without_the_spectrum_the_rtty_receiver_reports_the_same() {
    let (audio, _) = cw_sim::rtty::render(&cw_sim::rtty::RttyScenario::clean(
        "CQ TEST DE SP9ABC SP9ABC K",
        1,
    ))
    .unwrap();
    let rtty = || EngineConfig {
        rtty: Some(cw_rtty::RttyConfig::default()),
        ..cfg(DecoderKind::Classic, false)
    };
    let with = report(rtty(), &audio, false, &no_step);
    let without = report(rtty(), &audio, true, &no_step);
    assert!(with.iter().any(|x| x.starts_with("Char")));
    assert_eq!(with, without);
}
