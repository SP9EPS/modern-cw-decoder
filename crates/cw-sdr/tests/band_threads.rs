#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.36, threshold P5: the band mode gives the same events with 0, 1 and 3 worker threads.

mod common;

use common::{receiver, texts, wait_ended, Step, CENTER};
use cw_core::{ita2, token};
use cw_engine::{ContextConfig, EngineEvent, SecondOpinion, DEFAULT_BEAM, DEFAULT_N_BEST};
use cw_iq::live::{LiveConfig, LiveEvent};
use cw_iq::trackdec::{load_model, TrackContext};
use cw_lang::{exchange::ExchangeFormat, profile::ContextProfile};
use cw_sdr::band::BandRunner;
use cw_sdr::Frame;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 96_000;
/// Frames of one `pump`: an odd number, not a whole step of 0.1 s.
const PUMP: usize = 5_003;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The context of a contest with a second opinion that waits for every reading (`at_once: 0`), so none is left out for want of time.
fn context() -> Arc<TrackContext> {
    let root = root();
    let config = ContextConfig {
        lm_path: root.join("models/lm-v1.json"),
        scp_path: Some(root.join("databases/MASTER.SCP")),
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::Contest {
            exchange: ExchangeFormat::RstZone,
        },
        cty_path: Some(root.join("databases/cty.dat")),
        active_path: None,
        length_bonus: 0.0,
        beam: DEFAULT_BEAM,
        n_best: DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: Some(SecondOpinion {
            lm_path: root.join("models/lm-v1.json"),
            at_once: 0,
            talk: false,
            in_parts: false,
            later_sound: false,
            one_station: false,
            foreign: None,
        }),
    };
    Arc::new(TrackContext::load(config).unwrap())
}

fn cw_scene() -> Vec<Frame> {
    let stations = ["SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "G4ABC"]
        .iter()
        .enumerate()
        .map(|(k, call)| IqStation {
            text: format!("CQ TEST {call} {call}"),
            wpm: 24.0 + 3.0 * k as f64,
            offset_hz: -20_000.0 + 9_000.0 * k as f64 + 137.0,
            snr_db: if k < 3 { 8.0 } else { 16.0 },
            start_s: 0.3 * k as f64,
            repeat_gap_s: Some(2.5),
            carrier: false,
        })
        .collect();
    render_iq(&IqScene {
        seed: 36,
        sample_rate: RATE,
        duration_s: 40.0,
        noise_dbfs: -40.0,
        stations,
    })
}

/// Three RTTY stations over noise.
fn rtty_scene() -> Vec<Frame> {
    let fs = f64::from(RATE);
    let mut frames = render_iq(&IqScene {
        seed: 36,
        sample_rate: RATE,
        duration_s: 30.0,
        noise_dbfs: -56.0,
        stations: Vec::new(),
    });
    for (k, call) in ["SP9ABC", "DL1XYZ", "K1ABC"].iter().enumerate() {
        let offset = -15_000.0 + 14_000.0 * k as f64;
        let amplitude = (10_f64.powf((20.0 - 56.0) / 10.0) * 2500.0 / fs).sqrt();
        let tones = [offset - 85.0, offset + 85.0].map(|hz| (TAU * hz / fs).sin_cos());
        let text = format!("CQ TEST DE {call} {call} CQ ");
        let codes = ita2::encode_lossy(&token::encode_lossy(&text), true);
        let mut runs = vec![(true, 10.0)];
        for code in codes {
            runs.push((false, 1.0));
            runs.extend((0..5).map(|bit| (code & (1 << bit) != 0, 1.0)));
            runs.push((true, 1.5));
        }
        let mut time = 0.4 * k as f64;
        let (mut i, mut q) = (amplitude, 0.0);
        while time * fs < frames.len() as f64 {
            for &(mark, bits) in &runs {
                let from = (time * fs).round() as usize;
                time += bits / 45.45;
                let to = ((time * fs).round() as usize).min(frames.len());
                if from >= to {
                    break;
                }
                let (sin, cos) = tones[usize::from(mark)];
                for frame in &mut frames[from..to] {
                    frame.0 += i as f32;
                    frame.1 += q as f32;
                    (i, q) = (i * cos - q * sin, i * sin + q * cos);
                }
            }
        }
    }
    frames
}

/// The scene with a loss and a retune in it, decoded with `workers` threads beside the calling one.
fn run(frames: &[Frame], rtty: bool, workers: usize) -> Vec<LiveEvent> {
    // the two marks fall inside a step of 0.1 s
    let (gap_at, retune_at) = (frames.len() / 2 + 1_234, frames.len() * 3 / 4 + 777);
    let steps = vec![
        Step::Frames(frames[..gap_at].to_vec()),
        Step::Gap(12_345),
        Step::Frames(frames[gap_at..retune_at].to_vec()),
        Step::Retune(CENTER + 500.0),
        Step::Frames(frames[retune_at..].to_vec()),
    ];
    let rx = receiver(steps, RATE, true, None);
    let mut cfg = LiveConfig::new(RATE, Some(CENTER));
    cfg.max_tracks = 16;
    cfg.rtty_only = rtty;
    let model = (!rtty).then(|| {
        cfg.context = Some(context());
        load_model(&root().join("models/cw-v1-s-v7")).unwrap()
    });
    let mut r = BandRunner::with_workers(rx, cfg, model, workers).unwrap();
    wait_ended(&mut r);
    let mut events = Vec::new();
    while r.pump(PUMP, &mut events) > 0 {}
    r.finish(&mut events).unwrap();
    assert_eq!(r.error(), None);
    events
}

fn same_with_every_number_of_threads(frames: &[Frame], rtty: bool) -> Vec<LiveEvent> {
    let alone = run(frames, rtty, 0);
    let text = texts(&alone);
    // once more with no worker: two runs on one machine are equal too
    for workers in [0, 1, 3] {
        let other = texts(&run(frames, rtty, workers));
        assert_eq!(text.len(), other.len(), "{workers} workers");
        for (k, (a, b)) in text.iter().zip(&other).enumerate() {
            assert_eq!(a, b, "{workers} workers, event {k}");
        }
    }
    alone
}

#[test]
fn cw_with_the_context_and_the_second_opinion_does_not_depend_on_the_threads() {
    let events = same_with_every_number_of_threads(&cw_scene(), false);
    let chars = events
        .iter()
        .filter(
            |e| matches!(e, LiveEvent::Engine(t) if matches!(t.event, EngineEvent::Char { .. })),
        )
        .count();
    let second = events
        .iter()
        .filter(|e| {
            matches!(e, LiveEvent::Engine(t)
                if matches!(t.event, EngineEvent::Revision { second: true, .. }))
        })
        .count();
    assert!(
        chars > 100 && second > 0,
        "{chars} letters, {second} second readings"
    );
}

#[test]
fn rtty_alone_does_not_depend_on_the_threads() {
    let events = same_with_every_number_of_threads(&rtty_scene(), true);
    let chars = events
        .iter()
        .filter(
            |e| matches!(e, LiveEvent::Engine(t) if matches!(t.event, EngineEvent::Char { .. })),
        )
        .count();
    assert!(chars > 100, "{chars}");
}
