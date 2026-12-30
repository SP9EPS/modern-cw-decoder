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
    // the same sound without the edge: the converter that heard the 48 000 frames before, restarted, as the reopened receiver goes on (T44.46b)
    let mut conv = SsbConverter::new(RATE, CENTER, CENTER - 300.0, false, 1.0).unwrap();
    let heard = |n: usize| {
        let mut device = SimDevice::new(scene(), SimFaults::default());
        device.start(&settings()).unwrap();
        let mut frames = vec![(0.0, 0.0); n];
        let mut got = 0;
        while got < n {
            got += device.read(&mut frames[got..]).unwrap();
        }
        frames
    };
    convert(&mut conv, &heard(48_000));
    conv.restart();
    let plain = convert(&mut conv, &heard(12_000));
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

/// Reads until `n` samples or 20 s; the holes with the index of the first sample after each (T44.43). A loss and the return after it can come in two
/// reads: two at one place are one, as the engine takes them.
fn read_with_holes(src: &mut SdrAudioSource, n: usize) -> (Vec<f32>, Vec<(usize, f64)>) {
    let (mut all, mut holes, mut buf) = (Vec::new(), Vec::new(), vec![0.0f32; 1024]);
    let t0 = Instant::now();
    while all.len() < n && t0.elapsed() < Duration::from_secs(20) {
        let got = src.read(&mut buf);
        if let Some(filled_s) = src.take_hole() {
            assert_eq!(src.take_hole(), None, "it is given out once");
            match holes.last_mut() {
                Some((at, f)) if *at == all.len() => *f = filled_s.max(*f),
                _ => holes.push((all.len(), filled_s)),
            }
        }
        if got == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        all.extend_from_slice(&buf[..got]);
    }
    (all, holes)
}

/// T44.43: the receiver that goes away and comes back is one hole, at the sample at which its silence begins.
#[test]
fn a_receiver_that_comes_back_tells_where_the_sound_has_its_hole() {
    let rx = Receiver::spawn(lost_and_back(), settings(), cfg()).unwrap();
    let mut src = SdrAudioSource::new(rx, CENTER - 300.0, false).unwrap();
    let (all, holes) = read_with_holes(&mut src, 40_000);
    let point = src.handle().clock_after(0)[0];
    assert_eq!(holes.len(), 1, "{holes:?}");
    let (at, filled_s) = holes[0];
    assert_eq!(filled_s, cw_sdr::rx::BACK_SILENCE_S);
    assert_eq!(at as u64 + 12_000, point.audio_index);
    assert!(all[at - 80..at].iter().any(|x| x.abs() > 1e-3));
    assert!(all[at + 80..at + 23_900].iter().all(|x| *x == 0.0));
}

/// T44.43: a loss of a known length is a hole of that length when it is longer than a dot; a stream without one has none.
#[test]
fn a_known_loss_is_a_hole_unless_it_is_as_short_as_a_dot() {
    for (lost, want) in [(None, None), (Some(2_400), None), (Some(9_600), Some(0.1))] {
        let faults = SimFaults {
            overflow_every: lost.map(|n| (48_000, n)),
            ..SimFaults::default()
        };
        let (_, holes) = read_with_holes(&mut source(faults), 6_000);
        let filled: Vec<f64> = holes.iter().map(|h| h.1).collect();
        assert_eq!(
            filled.len(),
            usize::from(want.is_some()),
            "{lost:?} {holes:?}"
        );
        if let Some(s) = want {
            assert!((filled[0] - s).abs() < 0.002, "{holes:?}");
            // 0.5 s, less what is still in the filters of the converter
            assert!((3_800..=4_000).contains(&holes[0].0), "{holes:?}");
        }
    }
}

/// What a scripted receiver does next.
#[derive(Clone, Copy)]
enum Step {
    /// A tone for so many frames.
    Tone(usize),
    /// It says that frames are lost, how many if it knows.
    Lost(Option<u64>),
    /// It says nothing for so long that it counts as not responding; what comes next is a return.
    Stall,
}

struct Scripted {
    steps: std::collections::VecDeque<Step>,
    at: usize,
    silent: u32,
}

impl IqDevice for Scripted {
    fn describe(&self) -> cw_sdr::DeviceInfo {
        cw_sdr::DeviceInfo {
            name: "a script".into(),
            sample_rates: vec![RATE],
            center_range_hz: (0.0, 30e6),
        }
    }
    fn start(&mut self, settings: &Settings) -> Result<Settings, cw_sdr::DeviceError> {
        Ok(settings.clone())
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, cw_sdr::DeviceError> {
        if self.silent > 0 {
            self.silent -= 1;
            return Err(cw_sdr::DeviceError::Timeout);
        }
        match self.steps.pop_front() {
            Some(Step::Tone(left)) => {
                let n = out.len().min(left);
                let x = tone(RATE, 400.0, self.at + n, 0.3);
                out[..n].copy_from_slice(&x[self.at..]);
                self.at += n;
                if left > n {
                    self.steps.push_front(Step::Tone(left - n));
                }
                Ok(n)
            }
            Some(Step::Lost(lost)) => Err(cw_sdr::DeviceError::Overflow { lost }),
            Some(Step::Stall) => {
                self.silent = cw_sdr::TIMEOUT_LIMIT + 5;
                Ok(0)
            }
            None => Err(cw_sdr::DeviceError::EndOfStream),
        }
    }
    fn apply(&mut self, _: &cw_sdr::Command) -> Result<Settings, cw_sdr::DeviceError> {
        Err(cw_sdr::DeviceError::Refused("a script".into()))
    }
    fn stop(&mut self) {}
}

/// The holes of the audio of a script, the points of its clock, and its longest stretch of exact zeros (start, length).
type Played = (
    Vec<(usize, f64)>,
    Vec<cw_sdr::rx::ClockPoint>,
    (usize, usize),
);

fn play(steps: &[Step]) -> Played {
    let steps = steps.to_vec();
    let factory: DeviceFactory = Box::new(move || {
        Ok(Box::new(Scripted {
            steps: steps.iter().copied().collect(),
            at: 0,
            silent: 0,
        }))
    });
    let cfg = ReceiverConfig {
        lossless: true,
        ..cfg()
    };
    let rx = Receiver::spawn(factory, settings(), cfg).unwrap();
    let mut src = SdrAudioSource::new(rx, CENTER - 300.0, false).unwrap();
    let (mut all, mut holes, mut buf) = (Vec::new(), Vec::new(), vec![0.0f32; 1024]);
    let t0 = Instant::now();
    while !src.is_finished() && t0.elapsed() < Duration::from_secs(20) {
        let got = src.read(&mut buf);
        holes.extend(src.take_hole().map(|s| (all.len(), s)));
        if got == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        all.extend_from_slice(&buf[..got]);
    }
    let (mut best, mut from) = ((0, 0), 0);
    for (k, x) in all.iter().enumerate() {
        if *x != 0.0 {
            from = k + 1;
        } else if k + 1 - from > best.1 {
            best = (from, k + 1 - from);
        }
    }
    (holes, src.handle().clock_after(0), best)
}

/// T44.43c: lost frames and the return right after them are one silence of [`cw_sdr::rx::BACK_SILENCE_S`], not the sum; the hour stands in its middle.
#[test]
fn lost_frames_right_before_a_return_count_into_its_silence() {
    let second = RATE as usize;
    for (lost, filled) in [(Some(3 * RATE), 3.0), (Some(RATE / 2), 0.5), (None, 0.0)] {
        let begun = unix();
        let lost = lost.map(u64::from);
        let (holes, points, zeros) = play(&[
            Step::Tone(second),
            Step::Lost(lost),
            Step::Stall,
            Step::Tone(second),
        ]);
        // two pieces at one place, or two that touch, are one hole for the engine
        let mut holes = holes;
        holes.dedup_by(|b, a| {
            let same = a.0 == b.0;
            if same {
                a.1 = a.1.max(b.1);
            }
            same
        });
        let first = holes[0].0;
        let mut end = first;
        for (at, s) in &holes {
            assert_eq!(*at, end, "{lost:?}: {holes:?}");
            end += (s * f64::from(AUDIO_RATE)) as usize;
        }
        assert_eq!(end - first, 24_000, "{lost:?}: {holes:?}");
        assert!(
            (holes[0].1 - if filled > 0.0 { filled } else { 3.0 }).abs() < 1e-9,
            "{lost:?}: {holes:?}"
        );
        assert!((23_900..24_100).contains(&zeros.1), "{lost:?}: {zeros:?}");
        assert_eq!(points.len(), 1, "{lost:?}: {points:?}");
        assert_eq!(points[0].audio_index, first as u64 + 12_000, "{lost:?}");
        let at_return = points[0].unix_s + 1.5;
        assert!(at_return >= begun && at_return <= unix(), "{at_return}");
    }
}

/// T44.43c: the return keeps its own 3 s when nothing was filled right before it: alone, or with sound after the lost frames.
#[test]
fn a_return_with_no_lost_frames_right_before_it_brings_its_whole_silence() {
    let second = RATE as usize;
    let (holes, points, zeros) = play(&[Step::Tone(second), Step::Stall, Step::Tone(second)]);
    assert_eq!(holes.len(), 1, "{holes:?}");
    assert_eq!(holes[0].1, cw_sdr::rx::BACK_SILENCE_S);
    assert_eq!(points[0].audio_index, holes[0].0 as u64 + 12_000);
    assert!((23_900..24_100).contains(&zeros.1), "{zeros:?}");

    let lost = Step::Lost(Some(u64::from(RATE / 2)));
    let steps = [Step::Tone(second), lost, Step::Tone(second), Step::Stall];
    let (holes, points, zeros) = play(&[&steps[..], &[Step::Tone(second)]].concat());
    let filled: Vec<f64> = holes.iter().map(|h| h.1).collect();
    assert_eq!(filled, [0.5, cw_sdr::rx::BACK_SILENCE_S], "{holes:?}");
    assert_eq!(points[0].audio_index, holes[1].0 as u64 + 12_000);
    assert!((23_900..24_100).contains(&zeros.1), "{zeros:?}");
}

/// What a receiver that may be lost and opened again hears, in seconds.
#[derive(Clone, Copy)]
enum Part {
    /// Noise alone.
    Noise(f64),
    /// Noise and a station that is keyed (60 ms down, 60 ms up).
    Station(f64),
}

/// One opening of the receiver: its rate, how many times the level of the first one it hears everything, and what.
#[derive(Clone, Copy)]
struct Opening {
    rate: u32,
    level: f64,
    parts: &'static [Part],
}

/// The frames of an opening: white noise of 0.001 in 96 kHz (the same power for each hertz at another rate) and the station 40 dB over it.
fn frames(o: Opening, seed: u64) -> Vec<Frame> {
    let mut rng = cw_core::rng::Rng::from_seed(seed);
    let sigma = 0.001 * o.level * (f64::from(o.rate) / f64::from(RATE)).sqrt();
    let mut out = Vec::new();
    for part in o.parts {
        let (s, keyed) = match *part {
            Part::Noise(s) => (s, false),
            Part::Station(s) => (s, true),
        };
        for k in 0..(s * f64::from(o.rate)) as usize {
            let t = k as f64 / f64::from(o.rate);
            let a = if keyed && ((t / 0.06) as u64).is_multiple_of(2) {
                0.1 * o.level
            } else {
                0.0
            };
            let ph = TAU * ((400.0 * t).fract());
            out.push((
                (a * ph.cos() + sigma * rng.normal()) as f32,
                (a * ph.sin() + sigma * rng.normal()) as f32,
            ));
        }
    }
    out
}

struct Opened {
    rate: u32,
    frames: Vec<Frame>,
    next: usize,
    /// Whether it is lost at its end, or the sound is over.
    lost: bool,
}

impl IqDevice for Opened {
    fn describe(&self) -> cw_sdr::DeviceInfo {
        cw_sdr::DeviceInfo {
            name: "a script".into(),
            sample_rates: vec![self.rate],
            center_range_hz: (0.0, 30e6),
        }
    }
    fn start(&mut self, settings: &Settings) -> Result<Settings, cw_sdr::DeviceError> {
        Ok(Settings {
            sample_rate: self.rate,
            ..settings.clone()
        })
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, cw_sdr::DeviceError> {
        let n = out.len().min(self.frames.len() - self.next);
        if n == 0 {
            return Err(match self.lost {
                true => cw_sdr::DeviceError::Disconnected,
                false => cw_sdr::DeviceError::EndOfStream,
            });
        }
        out[..n].copy_from_slice(&self.frames[self.next..self.next + n]);
        self.next += n;
        Ok(n)
    }
    fn apply(&mut self, _: &cw_sdr::Command) -> Result<Settings, cw_sdr::DeviceError> {
        Err(cw_sdr::DeviceError::Refused("a script".into()))
    }
    fn stop(&mut self) {}
}

/// The audio with the automatic gain of a receiver that is opened as `openings` say, its holes and the points of its clock.
fn openings(all: &[Opening]) -> (Vec<f32>, Vec<(usize, f64)>, Vec<u64>) {
    let script: Vec<(u32, Vec<Frame>)> = (all.iter().enumerate())
        .map(|(k, o)| (o.rate, frames(*o, 7 + k as u64)))
        .collect();
    let mut opened = 0;
    let factory: DeviceFactory = Box::new(move || {
        let (rate, frames) = script[opened.min(script.len() - 1)].clone();
        opened += 1;
        Ok(Box::new(Opened {
            rate,
            frames,
            next: 0,
            lost: opened < script.len(),
        }))
    });
    let cfg = ReceiverConfig {
        reconnect_min: Duration::from_millis(1),
        reconnect_max: Duration::from_millis(1),
        lossless: true,
        ..cfg()
    };
    let rx = Receiver::spawn(factory, settings(), cfg).unwrap();
    let mut src = SdrAudioSource::new(rx, CENTER - 300.0, true).unwrap();
    let (mut audio, mut holes, mut buf) = (Vec::new(), Vec::new(), vec![0.0f32; 1024]);
    let t0 = Instant::now();
    while !src.is_finished() && t0.elapsed() < Duration::from_secs(20) {
        let got = src.read(&mut buf);
        holes.extend(src.take_hole().map(|s| (audio.len(), s)));
        if got == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        audio.extend_from_slice(&buf[..got]);
    }
    // two holes at one place are one for the engine; a read may give them as one or as two
    holes.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 = a.1.max(b.1);
        }
        same
    });
    let clock = src.handle().clock_after(0);
    (audio, holes, clock.iter().map(|c| c.audio_index).collect())
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// The audio index of `s` seconds.
fn secs(s: f64) -> usize {
    (s * f64::from(AUDIO_RATE)) as usize
}

const BEFORE: &[Part] = &[Part::Noise(2.0), Part::Station(3.0), Part::Noise(1.0)];

/// How much louder the noise after the return is than before the outage, dB, and the loudest sample of its first 0.25 s over the loudest one
/// before. The receiver is lost 1 s after the station stops and opened again with `rate`.
fn after_a_reopening(rate: u32) -> (f64, f64) {
    let back = Opening {
        rate,
        level: 1.0,
        parts: &[Part::Noise(2.0)],
    };
    let first = Opening {
        rate: RATE,
        level: 1.0,
        parts: BEFORE,
    };
    let (audio, holes, clock) = openings(&[first, back]);
    // the holes and the clock are those of the return: 3 s of silence after all that was heard, the hour in its middle
    let (at, filled) = holes[0];
    assert!(at.abs_diff(secs(6.0)) < 200 && filled > 2.9, "{holes:?}");
    assert_eq!(clock.last(), Some(&((at + secs(1.5)) as u64)), "{clock:?}");
    let after = at + secs(3.0);
    let before = &audio[at - secs(1.0)..at - 100];
    let noise_db = 20.0 * (rms(&audio[after + secs(0.1)..after + secs(1.0)]) / rms(before)).log10();
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let burst = f64::from(peak(&audio[after..after + secs(0.25)]) / peak(before));
    (noise_db, burst)
}

/// T44.46b: a reopened receiver goes on with its gain: the noise is as loud as before, and no burst.
#[test]
fn the_gain_goes_on_over_a_reopened_receiver() {
    let (noise_db, burst) = after_a_reopening(RATE);
    assert!(noise_db.abs() < 3.0, "{noise_db} dB");
    assert!(burst < 3.0, "{burst}");
}

#[test]
fn the_gain_goes_on_over_a_change_of_the_rate() {
    let (noise_db, burst) = after_a_reopening(2 * RATE);
    assert!(noise_db.abs() < 3.0, "{noise_db} dB");
    assert!(burst < 3.0, "{burst}");
}

/// T44.46b: a much louder or weaker band after the return: after 3 s the level is that of a new gain control.
#[test]
fn a_kept_gain_comes_to_another_level_as_a_new_one_does() {
    for level in [31.6, 1.0 / 31.6] {
        let back = Opening {
            rate: RATE,
            level,
            parts: &[Part::Noise(2.0), Part::Station(2.0), Part::Noise(1.0)],
        };
        let first = Opening {
            rate: RATE,
            level: 1.0,
            parts: BEFORE,
        };
        let (audio, holes, _) = openings(&[first, back]);
        let after = holes[0].0 + secs(3.0);
        let mut new = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
        let fresh = convert(&mut new, &frames(back, 8));
        // the station and the noise after it, from 3 s on
        for (from, to) in [(3.0, 4.0), (4.0, 4.9)] {
            let kept = rms(&audio[after + secs(from)..after + secs(to)]);
            let db = 20.0 * (kept / rms(&fresh[secs(from)..secs(to)])).log10();
            assert!(db.abs() < 3.0, "level {level}, {from}..{to} s: {db} dB");
        }
    }
}

/// T44.46d: everything stronger or weaker after a reopening, also with another rate: from the end of the soft edge on the audio is that of
/// the same level, and the holes and the clock stay where they were.
#[test]
fn another_level_after_a_reopening_sounds_as_the_same_one() {
    let first = Opening {
        rate: RATE,
        level: 1.0,
        parts: BEFORE,
    };
    for rate in [RATE, 2 * RATE] {
        let back = |level: f64| Opening {
            rate,
            level,
            parts: &[Part::Noise(1.0), Part::Station(3.0), Part::Noise(1.0)],
        };
        let same = openings(&[first, back(1.0)]);
        for level in [10.0, 3.16, 0.1] {
            let other = openings(&[first, back(level)]);
            assert_eq!(
                (&other.1, &other.2, other.0.len()),
                (&same.1, &same.2, same.0.len())
            );
            let from = same.1[0].0 + secs(3.0) + 80;
            let windows = same.0[from..].chunks_exact(secs(0.02));
            for (k, (a, b)) in windows
                .zip(other.0[from..].chunks_exact(secs(0.02)))
                .enumerate()
            {
                let db = 20.0 * (rms(b) / rms(a)).log10();
                assert!(
                    db.abs() < 1.0,
                    "rate {rate}, level {level}, window {k}: {db} dB"
                );
            }
        }
    }
}

/// T44.46d: lost frames and a change of the frequency are not a return: the gain goes on as before, so a louder sound stays too loud for 3 s.
#[test]
fn lost_frames_and_a_change_of_the_frequency_are_no_return() {
    let quiet = frames(
        Opening {
            rate: RATE,
            level: 1.0,
            parts: &[Part::Noise(6.0)],
        },
        7,
    );
    let loud = Opening {
        rate: RATE,
        level: 10.0,
        parts: &[Part::Noise(3.0)],
    };
    let mut new = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
    let fresh = convert(&mut new, &frames(loud, 8));
    for retune in [false, true] {
        let mut c = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
        convert(&mut c, &quiet);
        match retune {
            true => c.set_center(CENTER + 100.0).unwrap(),
            false => c.restart(),
        }
        let kept = convert(&mut c, &frames(loud, 8));
        let db =
            20.0 * (rms(&kept[secs(1.1)..secs(2.5)]) / rms(&fresh[secs(1.1)..secs(2.5)])).log10();
        assert!(db > 10.0, "retune {retune}: {db} dB");
    }
}
