#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Mode "Receiver" (T44.5): the converter and the audio source for the engine.

use cw_engine::AudioSource;
use cw_sdr::rx::{RxError, SdrAudioSource, SsbConverter, AUDIO_RATE};
use cw_sdr::{
    DeviceFactory, Frame, IqDevice, LinkState, Receiver, ReceiverConfig, Settings, SimDevice,
    SimFaults, SimScene, SimTone,
};
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

const RATE: u32 = 96_000;
const CENTER: f64 = 7_010_000.0;

fn tone(rate: u32, off_hz: f64, n: usize, amp: f64) -> Vec<Frame> {
    (0..n)
        .map(|k| {
            let ph = TAU * ((off_hz * k as f64 / f64::from(rate)).fract());
            ((amp * ph.cos()) as f32, (amp * ph.sin()) as f32)
        })
        .collect()
}

fn convert(c: &mut SsbConverter, x: &[Frame]) -> Vec<f32> {
    let mut out = Vec::new();
    c.process(x, &mut out);
    out
}

/// Amplitude of the real tone `f` Hz in 8 kHz audio (after dropping the start-up part).
fn level(audio: &[f32], f: f64) -> f64 {
    let a = &audio[audio.len() / 4..];
    let (mut sr, mut si) = (0.0, 0.0);
    for (k, &v) in a.iter().enumerate() {
        let (s, c) = (TAU * (f * k as f64 / f64::from(AUDIO_RATE)).fract()).sin_cos();
        sr += f64::from(v) * c;
        si += f64::from(v) * s;
    }
    2.0 * (sr * sr + si * si).sqrt() / a.len() as f64
}

#[test]
fn a_signal_above_the_dial_is_a_tone_at_its_distance_from_it() {
    let tune = CENTER - 300.0;
    let mut c = SsbConverter::new(RATE, CENTER, tune, false, 1.0).unwrap();
    // RF = tune + 700 Hz is centre + 400 Hz
    let a = convert(&mut c, &tone(RATE, 400.0, 96_000, 0.5));
    assert!(
        (level(&a, 700.0) - 0.5).abs() < 0.01,
        "{}",
        level(&a, 700.0)
    );
    assert_eq!(c.rf_of_audio(700.0), CENTER + 400.0);
    // the passband is flat from near its low edge to near its high edge (audio tone f needs the input at f - 300 Hz)
    for f in [200.0, 1500.0, 3500.0] {
        let mut c = SsbConverter::new(RATE, CENTER, tune, false, 1.0).unwrap();
        let a = convert(&mut c, &tone(RATE, f - 300.0, 96_000, 0.5));
        let l = level(&a, f);
        assert!((l - 0.5).abs() < 0.03, "{f}: {l}");
    }
    // the mirror image (below the dial) is not heard: a signal at RF = tune - 700 gives no 700 Hz tone
    let mut c = SsbConverter::new(RATE, CENTER, tune, false, 1.0).unwrap();
    let a = convert(&mut c, &tone(RATE, -1000.0, 96_000, 0.5));
    assert!(level(&a, 700.0) < 0.001 && level(&a, 1300.0) < 0.001);
    // far outside the window, either side
    for f in [-20_000.0, 20_000.0, 40_000.0] {
        let mut c = SsbConverter::new(RATE, CENTER, tune, false, 1.0).unwrap();
        let a = convert(&mut c, &tone(RATE, f, 96_000, 0.5));
        let m = a[a.len() / 4..].iter().fold(0.0f32, |p, &v| p.max(v.abs()));
        assert!(m < 0.001, "{f}: {m}");
    }
}

#[test]
fn the_audio_is_the_same_for_any_cut_of_the_input() {
    let x = tone(RATE, 400.0, 100_000, 0.3);
    let want = convert(
        &mut SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap(),
        &x,
    );
    assert!(want.len() > 4000);
    for sizes in [&[1usize][..], &[13, 997, 4], &[8192]] {
        let mut c = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
        let (mut got, mut pos, mut k) = (Vec::new(), 0, 0);
        while pos < x.len() {
            let n = sizes[k % sizes.len()].min(x.len() - pos);
            c.process(&x[pos..pos + n], &mut got);
            pos += n;
            k += 1;
        }
        assert_eq!(got, want, "{sizes:?}");
    }
}

#[test]
fn retuning_the_dial_moves_the_tone_and_a_window_outside_the_band_is_refused() {
    let tune = CENTER - 300.0;
    let mut c = SsbConverter::new(RATE, CENTER, tune, false, 1.0).unwrap();
    let x = tone(RATE, 400.0, 96_000, 0.5);
    let _ = convert(&mut c, &x);
    c.set_tune(tune + 100.0).unwrap();
    assert_eq!(c.tune_hz(), tune + 100.0);
    let a = convert(&mut c, &x);
    assert!(
        (level(&a, 600.0) - 0.5).abs() < 0.02,
        "{}",
        level(&a, 600.0)
    );
    // the window must fit: the dial 100 kHz away is outside the 96 kHz stream
    assert!(matches!(
        c.set_tune(tune + 100_000.0),
        Err(RxError::OutOfBand { .. })
    ));
    assert_eq!(c.tune_hz(), tune + 100.0, "a refused tune changes nothing");
    assert!(SsbConverter::new(RATE, CENTER, CENTER + 60_000.0, false, 1.0).is_err());
    assert!(matches!(
        SsbConverter::new(44_100, CENTER, CENTER, false, 1.0),
        Err(RxError::Decimate(_))
    ));
    assert!(c.set_center(CENTER + 200_000.0).is_err());
    c.restart();
    assert_eq!(c.ratio(), 12);
    assert!(c.delay_frames() > 0.0);
}

#[test]
fn the_agc_lifts_a_weak_keyed_signal_and_a_fixed_gain_multiplies() {
    // a keyed tone (0.2 s on / 0.2 s off) with a little noise floor
    let mut x = tone(RATE, 400.0, 960_000, 0.002);
    for (k, f) in x.iter_mut().enumerate() {
        if (k / 19_200) % 2 == 1 {
            *f = (0.0, 0.0);
        }
        let n = ((k as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5;
        f.0 += n * 1e-5;
    }
    let peak = |a: &[f32]| a[a.len() / 2..].iter().fold(0.0f32, |p, &v| p.max(v.abs()));
    let mut with = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
    let mut without = SsbConverter::new(RATE, CENTER, CENTER - 300.0, false, 1.0).unwrap();
    let (p_agc, p_raw) = (
        peak(&convert(&mut with, &x)),
        peak(&convert(&mut without, &x)),
    );
    assert!(p_agc > 5.0 * p_raw && p_agc <= 1.5, "{p_agc} {p_raw}");
    let mut loud = SsbConverter::new(RATE, CENTER, CENTER - 300.0, false, 100.0).unwrap();
    let p_loud = peak(&convert(&mut loud, &x));
    assert!((p_loud / p_raw - 100.0).abs() < 0.5, "{p_loud} {p_raw}");
}

fn scene() -> SimScene {
    SimScene {
        seed: 4,
        noise: 0.0005,
        tones: vec![SimTone {
            rf_hz: CENTER + 400.0,
            amp: 0.3,
            on_frames: 0,
            off_frames: 0,
            runs: Vec::new(),
        }],
        rates: Vec::new(),
    }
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

fn cfg() -> ReceiverConfig {
    ReceiverConfig {
        ring_frames: 1 << 17,
        block_frames: 2048,
        mark_capacity: 256,
        reconnect_min: Duration::from_millis(5),
        reconnect_max: Duration::from_millis(20),
        lossless: true,
    }
}

fn source(faults: SimFaults) -> SdrAudioSource {
    let mut slot = Some(SimDevice::new(scene(), faults));
    let f: DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(cw_sdr::DeviceError::Disconnected)
    });
    let rx = Receiver::spawn(f, settings(), cfg()).unwrap();
    SdrAudioSource::new(rx, CENTER - 300.0, false).unwrap()
}

fn read_until(src: &mut SdrAudioSource, n: usize) -> Vec<f32> {
    let (mut out, t0) = (Vec::new(), Instant::now());
    let mut buf = vec![0.0f32; 1024];
    while out.len() < n && t0.elapsed() < Duration::from_secs(10) {
        let k = src.read(&mut buf);
        out.extend_from_slice(&buf[..k]);
        if k == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    out
}

#[test]
fn the_audio_source_gives_the_engine_the_tone_and_follows_the_dial() {
    let mut src = source(SimFaults::default());
    let a = read_until(&mut src, 24_000);
    assert!(a.len() >= 24_000);
    assert!(
        (level(&a, 700.0) - 0.3).abs() < 0.01,
        "{}",
        level(&a, 700.0)
    );
    assert!(!src.is_finished());
    src.tune_handle().set(CENTER - 200.0);
    let _ = read_until(&mut src, 8000);
    let b = read_until(&mut src, 24_000);
    assert!(
        (level(&b, 600.0) - 0.3).abs() < 0.02,
        "{}",
        level(&b, 600.0)
    );
    assert!(src.error().is_none());
    assert_eq!(src.receiver().link_state(), LinkState::Running);
}

#[test]
fn a_gap_of_known_length_is_silence_of_the_same_length_in_the_audio() {
    // 96 frames lost every 9600 delivered: 8 samples of silence each time
    let mut src = source(SimFaults {
        overflow_every: Some((9600, 96)),
        ..SimFaults::default()
    });
    let a = read_until(&mut src, 8000 * 5);
    // per 9600 frames 800 samples of audio plus 8 of silence (the restart of the filters costs a little at each gap)
    let zeros = a.windows(8).filter(|w| w.iter().all(|&v| v == 0.0)).count();
    assert!(zeros >= 3, "{zeros}");
}

#[test]
fn a_source_with_an_impossible_stream_stops_with_an_error() {
    let mut slot = Some(SimDevice::new(scene(), SimFaults::default()));
    let f: DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(cw_sdr::DeviceError::Disconnected)
    });
    let mut s = settings();
    s.sample_rate = 44_100;
    let rx = Receiver::spawn(f, s, cfg()).unwrap();
    assert!(SdrAudioSource::new(rx, CENTER, false).is_err());
}

#[test]
fn a_file_through_the_audio_source_equals_one_offline_conversion_bit_for_bit() {
    use cw_iq::iqfile::{header_bytes, IqHeader, IqReader, SampleFormat};
    use std::io::Cursor;
    let frames = 96_000usize;
    let spec = IqHeader {
        sample_rate: RATE,
        format: SampleFormat::S16,
        center_hz: Some(CENTER),
        start_unix: None,
    };
    let mut bytes = header_bytes(&spec, Some(frames as u64)).to_vec();
    let mut want_in = Vec::new();
    for k in 0..frames {
        let ph = TAU * (400.0 * k as f64 / f64::from(RATE)).fract();
        let (i, q) = ((8000.0 * ph.cos()) as i16, (8000.0 * ph.sin()) as i16);
        bytes.extend_from_slice(&i.to_le_bytes());
        bytes.extend_from_slice(&q.to_le_bytes());
        want_in.push((f32::from(i) / 32768.0, f32::from(q) / 32768.0));
    }
    let len = bytes.len() as u64;
    let reader = IqReader::from_reader(Cursor::new(bytes), len, "f.wav", None).unwrap();
    let mut slot = Some(cw_sdr::FileDevice::from_reader(reader, false));
    let f: DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(cw_sdr::DeviceError::Disconnected)
    });
    let rx = Receiver::spawn(f, settings(), cfg()).unwrap();
    let mut src = SdrAudioSource::new(rx, CENTER - 300.0, true).unwrap();
    let (mut got, t0) = (Vec::new(), Instant::now());
    let mut buf = vec![0.0f32; 777];
    while !src.is_finished() && t0.elapsed() < Duration::from_secs(10) {
        let k = src.read(&mut buf);
        got.extend_from_slice(&buf[..k]);
        if k == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let want = convert(
        &mut SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap(),
        &want_in,
    );
    assert!(want.len() > 5000);
    assert_eq!(got, want);
}

#[test]
fn the_conversion_delay_is_far_below_the_limit() {
    let c = SsbConverter::new(RATE, CENTER, CENTER, false, 1.0).unwrap();
    assert!(c.delay_frames() / f64::from(RATE) * 1000.0 < 100.0);
}

/// The Unix time now, seconds.
fn unix() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// A receiver that is lost after 0.5 s of its stream and comes back 0.5 s after it was opened first.
fn lost_and_back() -> DeviceFactory {
    let (mut opened, mut free) = (0, None);
    Box::new(move || {
        opened += 1;
        let at = *free.get_or_insert_with(|| Instant::now() + Duration::from_millis(500));
        if opened > 1 && Instant::now() < at {
            return Err(cw_sdr::DeviceError::Disconnected);
        }
        let faults = SimFaults {
            disconnect_at: (opened == 1).then_some(48_000),
            ..SimFaults::default()
        };
        Ok(Box::new(SimDevice::new(scene(), faults)))
    })
}

/// T44.41: a receiver that was away brings 3 s of silence and the hour of their middle; the sound before it has no point.
#[test]
fn a_receiver_that_comes_back_brings_silence_and_its_hour() {
    let begun = unix();
    let rx = Receiver::spawn(lost_and_back(), settings(), cfg()).unwrap();
    let mut src = SdrAudioSource::new(rx, CENTER - 300.0, false).unwrap();
    let handle = src.handle();
    let before = read_until(&mut src, 3_000);
    assert!(before.len() >= 3_000 && handle.clock_after(0).is_empty());
    let mut all = before;
    all.extend(read_until(&mut src, 40_000));
    let points = handle.clock_after(0);
    assert_eq!(points.len(), 1, "{points:?}");
    let at = points[0].audio_index as usize;
    assert!(all[at - 11_900..at + 11_900].iter().all(|x| *x == 0.0));
    assert!(all[at + 12_100..].iter().any(|x| x.abs() > 1e-3));
    // the sound dies away into the silence (its last 10 ms played backwards) and comes out of it over 10 ms
    let (gone, back) = (at - 12_000, at + 12_000);
    let part = |k: usize| 0.5 + 0.5 * (std::f64::consts::PI * (k as f64 + 0.5) / 80.0).cos() as f32;
    assert!(all[gone - 80..gone].iter().any(|x| x.abs() > 1e-3));
    for k in 0..80 {
        let want = all[gone - 1 - k] * part(k);
        assert!(
            (all[gone + k] - want).abs() < 1e-6,
            "{k}: {} {want}",
            all[gone + k]
        );
    }
    assert_eq!(all[gone + 80], 0.0);
    // the same sound without the edge: a receiver that starts there
    let plain = read_until(&mut source(SimFaults::default()), 200);
    for k in 0..200 {
        let want = plain[k] * if k < 80 { part(79 - k) } else { 1.0 };
        assert!(
            (all[back + k] - want).abs() < 1e-6,
            "{k}: {} {want}",
            all[back + k]
        );
    }
    assert!(points[0].unix_s + 1.5 >= begun + 0.4 && points[0].unix_s + 1.5 <= unix());
    assert!(handle.clock_after(points[0].audio_index).is_empty());
}

/// T44.41, the band mode: no silence, the clock of the runner goes on from the hour of the return, and what was before keeps its own.
#[test]
fn the_clock_of_the_band_mode_follows_a_receiver_that_comes_back() {
    let dir = std::path::Path::new("../../models/cw-v1-s-v7");
    let model = cw_iq::trackdec::load_model(dir).unwrap();
    let begun = unix();
    let rx = Receiver::spawn(lost_and_back(), settings(), cfg()).unwrap();
    let live = cw_iq::live::LiveConfig::new(settings().sample_rate, Some(CENTER));
    let mut run = cw_sdr::band::BandRunner::new(rx, live, model).unwrap();
    assert!(run.clock().is_none());
    run.set_start(begun);
    let (t0, mut out) = (Instant::now(), Vec::new());
    while run.clock().unwrap().next_break(0.0).is_none() {
        assert!(t0.elapsed() < Duration::from_secs(20));
        if run.pump(8192, &mut out) == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let clock = run.clock().unwrap();
    let back = clock.next_break(0.0).unwrap();
    assert!((clock.at(0.1) - begun - 0.1).abs() < 1e-6, "{clock:?}");
    assert!((0.1..=0.6).contains(&back), "{clock:?}");
    assert!(
        clock.at(back) >= begun + 0.4 && clock.at(back) <= unix(),
        "{clock:?}"
    );
}
