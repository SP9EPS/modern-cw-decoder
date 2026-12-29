#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.10, threshold U1b: after every change of the dial the rows of the engine's spectrum that the axis log accepts lie on the
//! axis of their dial (the tone is where `RF - dial` says), and U1a: the overload indicator.

use cw_engine::{AudioSource, DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sdr::rx::{SdrAudioSource, AUDIO_RATE};
use cw_sdr::{
    Command, DeviceFactory, IqDevice, Receiver, ReceiverConfig, Settings, SimDevice, SimFaults,
    SimScene, SimTone,
};
use std::time::{Duration, Instant};

const RATE: u32 = 96_000;
const CENTER: f64 = 7_010_000.0;
const TONE_RF: f64 = CENTER + 1_000.0;

fn factory(scene: SimScene, faults: SimFaults) -> DeviceFactory {
    let mut dev: Option<Box<dyn IqDevice>> = Some(Box::new(SimDevice::new(scene, faults)));
    Box::new(move || dev.take().ok_or(cw_sdr::DeviceError::Disconnected))
}

fn settings() -> Settings {
    Settings {
        center_hz: CENTER,
        sample_rate: RATE,
        gain_db: None,
        agc: false,
        antenna: None,
    }
}

fn source(scene: SimScene, faults: SimFaults, dial: f64) -> SdrAudioSource {
    let cfg = ReceiverConfig {
        ring_frames: 1 << 20,
        lossless: true,
        ..ReceiverConfig::default()
    };
    let rx = Receiver::spawn(factory(scene, faults), settings(), cfg).unwrap();
    SdrAudioSource::new(rx, dial, false).unwrap()
}

fn one_tone(amp: f32) -> SimScene {
    SimScene {
        seed: 3,
        noise: 0.001,
        tones: vec![SimTone {
            rf_hz: TONE_RF,
            amp,
            on_frames: 0,
            off_frames: 0,
            runs: Vec::new(),
        }],
        rates: Vec::new(),
    }
}

fn engine() -> Engine {
    Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Multi { max_channels: 4 },
        decoder: DecoderKind::Classic,
        afc: false,
        emit_spectrum: true,
        capture_features: false,
        context: None,
    })
    .unwrap()
}

#[test]
fn rows_accepted_by_the_axis_log_lie_on_the_axis_of_their_dial() {
    let mut src = source(one_tone(0.4), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut e = engine();
    let mut ev = Vec::new();
    let mut buf = vec![0.0f32; 1024];
    let (mut changes, mut idle) = (0u32, 0u32);
    let mut chunks = 0u64;
    // the dial moves between 300 and 3700 Hz below the tone, 200 times
    while changes < 200 && idle < 2000 {
        let n = src.read(&mut buf);
        if n == 0 {
            idle += 1;
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        e.push_audio(&buf[..n], &mut ev);
        chunks += 1;
        if chunks.is_multiple_of(7) {
            changes += 1;
            let below = 400.0 + f64::from((changes * 977) % 3200);
            h.set_dial(TONE_RF - below);
        }
    }
    assert!(changes >= 200, "the stream ended early: {changes} changes");
    let (mut accepted, mut wrong, mut dropped, mut naive_wrong) = (0u32, 0u32, 0u32, 0u32);
    let log = h.axis_log();
    for x in &ev {
        let EngineEvent::Spectrum { time_s, power, .. } = x else {
            continue;
        };
        let (start, end) = (
            ((time_s - 0.064) * f64::from(AUDIO_RATE)).max(0.0) as u64,
            ((time_s + 0.064) * f64::from(AUDIO_RATE)) as u64,
        );
        let peak = power
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0 as f64
            * 7.8125;
        let at = |dial: f64| (peak - (TONE_RF - dial)).abs() > 12.0;
        // what a display would do without the log: the dial of the row's centre
        let centre = (time_s * f64::from(AUDIO_RATE)) as u64;
        if let Some(c) = log.iter().rev().find(|c| c.audio_index <= centre) {
            if at(c.dial_hz) {
                naive_wrong += 1;
            }
        }
        match h.axis_for(start, end) {
            Some(c) => {
                accepted += 1;
                if at(c.dial_hz) {
                    wrong += 1;
                }
            }
            None => dropped += 1,
        }
    }
    assert!(accepted > 200, "accepted {accepted}");
    assert!(
        dropped > 0,
        "no row straddled a change: the test does not test"
    );
    assert_eq!(wrong, 0, "rows on a wrong axis: {wrong} of {accepted}");
    eprintln!("U1b: accepted {accepted}, dropped {dropped}, wrong {wrong}; without the log {naive_wrong} wrong");
}

#[test]
fn a_full_scale_tone_lights_the_overload_within_a_second_and_it_holds_two() {
    let mut src = source(one_tone(0.95), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut buf = vec![0.0f32; 1024];
    let t0 = Instant::now();
    let mut lit = None;
    while t0.elapsed() < Duration::from_secs(1) {
        src.read(&mut buf);
        if h.status(Instant::now()).overload {
            lit = Some(t0.elapsed());
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let lit = lit.expect("the overload did not show within 1 s");
    assert!(lit < Duration::from_secs(1));
    eprintln!("U1a: overload lit {lit:?} after the first read");
    // 1.9 s after the last overdrive it is still on, 2.1 s after it is off (the tone is gone: a quiet scene)
    let now = Instant::now();
    let _ = h.status(now);
    assert!(h.status(now + Duration::from_millis(1900)).overload);
    assert!(!h.status(now + Duration::from_millis(2100)).overload);
}

#[test]
fn a_quiet_signal_does_not_light_the_overload() {
    let mut src = source(one_tone(0.2), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut buf = vec![0.0f32; 1024];
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(300) {
        src.read(&mut buf);
        let s = h.status(Instant::now());
        assert!(!s.overload);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn commands_given_to_the_handle_reach_the_device_and_move_the_axis() {
    let mut src = source(one_tone(0.4), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut buf = vec![0.0f32; 1024];
    for _ in 0..20 {
        src.read(&mut buf);
        std::thread::sleep(Duration::from_millis(2));
    }
    h.command(Command::Retune(CENTER + 20_000.0));
    let t0 = Instant::now();
    let mut moved = false;
    while t0.elapsed() < Duration::from_secs(2) && !moved {
        src.read(&mut buf);
        moved = h
            .axis_log()
            .iter()
            .any(|c| c.center_hz == CENTER + 20_000.0);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(moved, "the retune never reached the axis log");
    assert_eq!(
        h.status(Instant::now()).settings.center_hz,
        CENTER + 20_000.0
    );
}

#[test]
fn the_handle_records_the_iq_stream_and_a_retune_starts_a_new_file() {
    use cw_iq::iqfile::IqReader;
    use cw_sdr::record::RecorderConfig;
    let dir = cw_testkit::temp_dir().join(format!("cw-sdr-axis-rec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut src = source(one_tone(0.4), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let view = h
        .record_start(RecorderConfig {
            dir: dir.clone(),
            sample_rate: RATE,
            center_hz: CENTER,
            start_unix: Some(1_700_000_000.0),
            name: Box::new(|u, c| format!("{}_{}_iq.wav", u as u64, c as u64)),
            xattr: Default::default(),
        })
        .unwrap();
    let mut buf = vec![0.0f32; 1024];
    let mut read_for = |ms: u64| {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(ms) {
            src.read(&mut buf);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    read_for(150);
    h.command(Command::Retune(CENTER + 20_000.0));
    read_for(300);
    h.record_stop();
    read_for(50);
    let s = view.state();
    assert_eq!(s.files, 2, "{s:?}");
    assert!(s.frames > 10_000, "{s:?}");
    assert!(s.error.is_empty());
    let mut total = 0;
    let mut centres = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "wav") {
            let r = IqReader::open(&p).unwrap();
            total += r.meta().frames;
            centres.push(r.meta().center_hz.unwrap() as u64);
        }
    }
    centres.sort_unstable();
    assert_eq!(centres, vec![7_010_000, 7_030_000]);
    assert_eq!(total, s.frames);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dial_jump_wider_than_the_stream_retunes_and_does_not_end_the_source() {
    let mut src = source(one_tone(0.2), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut buf = vec![0.0f32; 1024];
    let read_for = |src: &mut SdrAudioSource, ms: u64, buf: &mut [f32]| {
        let t0 = Instant::now();
        let mut got = 0usize;
        while t0.elapsed() < Duration::from_millis(ms) {
            let n = src.read(buf);
            got += n;
            if n == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        got
    };
    assert!(read_for(&mut src, 300, &mut buf) > 0);
    // 7 MHz to 14 MHz in one move: the stream (96 kS/s) cannot cover both
    h.move_dial(14_030_000.0, RATE);
    assert!(read_for(&mut src, 1500, &mut buf) > 0);
    assert!(src.error().is_none(), "{:?}", src.error());
    assert!(!src.is_finished());
    let last = h.axis_log().last().copied().unwrap();
    assert!((last.dial_hz - 14_030_000.0).abs() < 1.0, "{last:?}");
    assert!((last.center_hz - 14_015_000.0).abs() < 1.0, "{last:?}");
}

#[test]
fn two_quick_jumps_in_a_row_do_not_end_the_source() {
    let mut src = source(one_tone(0.2), SimFaults::default(), TONE_RF - 1500.0);
    let h = src.handle();
    let mut buf = vec![0.0f32; 1024];
    let t0 = Instant::now();
    h.move_dial(14_030_000.0, RATE);
    h.move_dial(21_030_000.0, RATE);
    while t0.elapsed() < Duration::from_millis(1500) {
        if src.read(&mut buf) == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert!(src.error().is_none(), "{:?}", src.error());
    let last = h.axis_log().last().copied().unwrap();
    assert!((last.dial_hz - 21_030_000.0).abs() < 1.0, "{last:?}");
}
