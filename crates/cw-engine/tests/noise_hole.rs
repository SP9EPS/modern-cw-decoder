#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.46: the noise level goes on through a hole of the receiver. The channels hear noise of the level from before it in the place of its zeros
//! (SPEC §9.4a).

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;

const RATE: f64 = 8000.0;
/// The hole, seconds.
const HOLE_S: f64 = 3.0;

fn cfg() -> EngineConfig {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural {
            model_dir: root.join("models/cw-v1-s-v7"),
        },
        afc: true,
        emit_spectrum: true,
        capture_features: true,
        context: None,
    }
}

/// `text` at 25 WPM, with noise before and after it, and when its last element ends.
fn clip(text: &str, seed: u64, snr_db: f64, lead_in_s: f64, lead_out_s: f64) -> (Vec<f32>, f64) {
    let (audio, sent) = render(&Scenario {
        seed,
        lead_in_s,
        lead_out_s,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(25.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    });
    (audio, sent.marks.last().unwrap().t_off)
}

/// A sound with noise where the receiver will be away, and the same sound with zeros there.
struct Sound {
    noise: Vec<f32>,
    zeros: Vec<f32>,
    /// The first sample of the hole.
    at: usize,
}

impl Sound {
    fn new(noise: Vec<f32>, at_s: f64) -> Self {
        let at = (at_s * RATE) as usize;
        let mut zeros = noise.clone();
        zeros[at..at + (HOLE_S * RATE) as usize].fill(0.0);
        Sound { noise, zeros, at }
    }

    fn hole_end_s(&self) -> f64 {
        self.at as f64 / RATE + HOLE_S
    }
}

/// A CQ, and after a hole of 3 s a station that calls once, `after_s` seconds after its end.
fn once(call: &str, seed: u64, snr_db: f64, after_s: f64) -> Sound {
    let (mut audio, end_s) = clip("CQ TEST SP9XYZ TEST", seed, snr_db, 2.0, 4.0);
    let at_s = end_s + 0.6;
    audio.truncate(((at_s + HOLE_S) * RATE) as usize);
    let (second, _) = clip(call, seed + 1, snr_db, after_s, 3.0);
    audio.extend(second);
    Sound::new(audio, at_s)
}

/// The events of `audio` in blocks of `block` samples; `holes`: before which sample `sound_hole` is told of how many seconds.
fn read(audio: &[f32], holes: &[(usize, f64)], block: usize) -> (Vec<EngineEvent>, String) {
    let mut e = Engine::new(cfg()).unwrap();
    let mut ev = Vec::new();
    let mut at = 0;
    for &(to, filled_s) in holes {
        for b in audio[at..to].chunks(block) {
            e.push_audio(b, &mut ev);
        }
        e.sound_hole(filled_s);
        at = to;
    }
    for b in audio[at..].chunks(block) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    (ev, format!("{:?}", e.tracks()))
}

fn told(sound: &Sound) -> Vec<EngineEvent> {
    read(&sound.zeros, &[(sound.at, HOLE_S)], 800).0
}

/// The letters after `from_s`.
fn letters(ev: &[EngineEvent], from_s: f64) -> String {
    let of = |e: &EngineEvent| match e {
        EngineEvent::Char { ch, .. } if ch.time_s > from_s => cw_core::token::token_str(ch.token),
        _ => None,
    };
    ev.iter().filter_map(of).collect()
}

/// The features of the events: the level of each frame over the noise level of the sound (`4 * feature[1]`).
fn levels(ev: &[EngineEvent]) -> Vec<f32> {
    let frames = |e: &EngineEvent| match e {
        EngineEvent::Features { frames, .. } => frames.iter().map(|f| 4.0 * f[1]).collect(),
        _ => Vec::new(),
    };
    ev.iter().flat_map(frames).collect()
}

/// The mean level of the frames from `from_s` to `to_s`.
fn level(ev: &[EngineEvent], from_s: f64, to_s: f64) -> f32 {
    let all = levels(ev);
    let at = |t: f64| (0..all.len()).find(|&k| cw_core::timing::frame_time(k as u64) >= t);
    let part = &all[at(from_s).unwrap()..at(to_s).unwrap()];
    part.iter().sum::<f32>() / part.len() as f32
}

/// The events of one kind, in text.
fn only(ev: &[EngineEvent], kind: fn(&EngineEvent) -> bool) -> String {
    format!("{:?}", ev.iter().filter(|e| kind(e)).collect::<Vec<_>>())
}

#[test]
fn a_station_that_calls_after_the_hole_keeps_its_first_letter() {
    // (with zeros alone this one is read as S1ABY)
    let s = once("ES1ABY", 26, 12.0, 1.0);
    let from = s.hole_end_s();
    let want = letters(&read(&s.noise, &[], 800).0, from);
    assert_eq!(want.trim(), "ES1ABY");
    assert_eq!(letters(&told(&s), from), want);
}

#[test]
fn the_level_of_the_noise_after_the_hole_is_that_before_it() {
    let (audio, end_s) = clip("CQ TEST SP9XYZ TEST", 3, 15.0, 2.0, 12.0);
    let s = Sound::new(audio, end_s + 2.0);
    let ev = told(&s);
    let before = level(&ev, end_s + 0.5, end_s + 1.9);
    let after = level(&ev, s.hole_end_s() + 0.2, s.hole_end_s() + 3.0);
    assert!((after - before).abs() < 1.0, "{before} {after}");
    // (with zeros alone the noise after the hole looks like a key)
    let zeros = read(&s.zeros, &[], 800).0;
    assert!(level(&zeros, s.hole_end_s() + 0.2, s.hole_end_s() + 3.0) > before + 2.0);
}

#[test]
fn the_waterfall_and_the_detector_get_the_zeros() {
    let s = once("ES1ABY", 26, 12.0, 1.0);
    let spectrum = |e: &EngineEvent| matches!(e, EngineEvent::Spectrum { .. });
    let (ev, tracks) = read(&s.zeros, &[(s.at, HOLE_S)], 800);
    let (untold, untold_tracks) = read(&s.zeros, &[], 800);
    assert_eq!(only(&ev, spectrum), only(&untold, spectrum));
    assert_eq!(tracks, untold_tracks);
}

#[test]
fn the_events_do_not_depend_on_the_blocks() {
    let s = once("ES1ABY", 26, 12.0, 1.0);
    let of = |block: usize| {
        let ev = read(&s.zeros, &[(s.at, HOLE_S)], block).0;
        // (the frames come in as many events as there were chunks)
        let other = |e: &EngineEvent| !matches!(e, EngineEvent::Features { .. });
        // (where a callsign stands among the rows of the spectrum depends on the block, with and without a hole)
        let mut events: Vec<String> = ev
            .iter()
            .filter(|e| other(e))
            .map(|e| format!("{e:?}"))
            .collect();
        events.sort();
        (events, levels(&ev))
    };
    let whole = of(256);
    for block in [1, 160, 4000] {
        assert_eq!(of(block), whole, "{block}");
    }
}

#[test]
fn zeros_that_no_hole_announces_and_a_hole_at_the_start_change_nothing() {
    let s = once("ES1ABY", 26, 12.0, 1.0);
    // less than half a second was heard: nothing is filled
    let early = read(&s.zeros, &[(3000, HOLE_S)], 800).0;
    let untold = read(&s.zeros, &[], 800).0;
    assert_eq!(levels(&early), levels(&untold));
    // and zeros alone stay zeros: the noise after them looks like a key, as before
    let from = s.hole_end_s();
    assert_eq!(letters(&untold, from).trim(), "S1ABY");
}

#[test]
fn two_holes_that_touch_are_one_of_their_length() {
    let s = once("ES1ABY", 26, 12.0, 1.0);
    let part = (1.2 * RATE) as usize;
    let whole = told(&s);
    let two = read(&s.zeros, &[(s.at, 1.2), (s.at + part, HOLE_S - 1.2)], 800).0;
    assert_eq!(levels(&two), levels(&whole));
    assert_eq!(letters(&two, 0.0), letters(&whole, 0.0));
}
