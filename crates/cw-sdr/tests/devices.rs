#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The simulated and the file device (T44.2): determinism, the scene, the injected faults.

use cw_iq::iqfile::{header_bytes, IqHeader, IqReader, SampleFormat};
use cw_sdr::{
    morse_runs, Command, DeviceError, FileDevice, IqDevice, Settings, SimDevice, SimFaults,
    SimScene, SimTone,
};
use std::io::Cursor;

fn scene() -> SimScene {
    SimScene {
        seed: 7,
        noise: 0.01,
        tones: vec![SimTone {
            rf_hz: 7_010_600.0,
            amp: 0.5,
            on_frames: 0,
            off_frames: 0,
            runs: Vec::new(),
        }],
        rates: vec![48_000, 96_000],
    }
}

fn settings() -> Settings {
    Settings {
        center_hz: 7_010_000.0,
        sample_rate: 96_000,
        gain_db: None,
        agc: false,
        antenna: None,
    }
}

fn read_all(dev: &mut SimDevice, total: usize, sizes: &[usize]) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut k = 0;
    while out.len() < total {
        let want = sizes[k % sizes.len()].min(total - out.len());
        k += 1;
        let mut b = vec![(0.0, 0.0); want];
        match dev.read(&mut b) {
            Ok(n) => out.extend_from_slice(&b[..n]),
            Err(DeviceError::Overflow { .. } | DeviceError::Timeout) => {}
            Err(e) => panic!("{e}"),
        }
    }
    out
}

/// Amplitude of the component at `offset_hz` (mix down and average).
fn level_at(frames: &[(f32, f32)], rate: f64, offset_hz: f64) -> f64 {
    let (mut si, mut sq) = (0.0, 0.0);
    for (k, &(i, q)) in frames.iter().enumerate() {
        let ph = -std::f64::consts::TAU * offset_hz * k as f64 / rate;
        let (s, c) = ph.sin_cos();
        si += f64::from(i) * c - f64::from(q) * s;
        sq += f64::from(i) * s + f64::from(q) * c;
    }
    (si * si + sq * sq).sqrt() / frames.len() as f64
}

#[test]
fn the_same_frames_come_out_for_any_read_size() {
    let mut a = SimDevice::new(scene(), SimFaults::default());
    let mut b = SimDevice::new(scene(), SimFaults::default());
    a.start(&settings()).unwrap();
    b.start(&settings()).unwrap();
    assert_eq!(
        read_all(&mut a, 5000, &[5000]),
        read_all(&mut b, 5000, &[1, 7, 333, 64])
    );
}

#[test]
fn the_keying_of_a_text_has_exact_dits_dahs_and_gaps() {
    // 20 WPM: a dit is 60 ms, 60 frames at 1000 frames per second
    let runs = morse_runs("ET A", 20.0, 4.0, 1000).unwrap();
    assert_eq!(runs, [60, 180, 180, 420, 60, 60, 180, 4000]);
    // the lengths are rounded where they end, so that a long text keeps its speed: PARIS is 50 dits, here of 50 / 3 frames
    let word = morse_runs("PARIS PARIS PARIS PARIS PARIS E", 24.0, 0.0, 1000 / 3).unwrap();
    let dit = 0.05 * f64::from(1000 / 3);
    let all: u64 = word.iter().sum();
    assert!((all as f64 - 251.0 * dit).abs() <= 1.0, "{all}");
    // a prosign is one character; nothing to send; a character without a code
    assert_eq!(morse_runs("<SK>", 20.0, 1.0, 1000).unwrap().len(), 12);
    assert!(morse_runs("  ", 20.0, 1.0, 1000).unwrap().is_empty());
    assert!(morse_runs("A%", 20.0, 1.0, 1000).is_err());
    // no silence after the text is the least there can be
    assert_eq!(morse_runs("E", 20.0, -1.0, 1000).unwrap(), [60, 0]);
}

#[test]
fn a_station_sends_its_text_again_and_again_with_soft_edges() {
    // "A" at 20 WPM and 0.5 s of silence: dit 5760 frames, gap 5760, dah 17280, silence 48000
    let runs = morse_runs("A", 20.0, 0.5, 96_000).unwrap();
    assert_eq!(runs, [5760, 5760, 17_280, 48_000]);
    let text = || SimScene {
        noise: 0.0,
        tones: vec![SimTone {
            runs: runs.clone(),
            ..scene().tones.remove(0)
        }],
        ..scene()
    };
    let round = 76_800;
    let mut a = SimDevice::new(text(), SimFaults::default());
    let mut b = SimDevice::new(text(), SimFaults::default());
    a.start(&settings()).unwrap();
    b.start(&settings()).unwrap();
    let f = read_all(&mut a, 2 * round, &[4096]);
    assert_eq!(f, read_all(&mut b, 2 * round, &[1, 7, 333, 5000]));
    let amp = |k: usize| f64::from(f[k].0.hypot(f[k].1));
    for start in [0, round] {
        // down in the middle of the dit and of the dah, up between them and after the text
        for (at, want) in [(2880, 0.5), (8640, 0.0), (20_000, 0.5), (60_000, 0.0)] {
            assert!((amp(start + at) - want).abs() < 1e-3, "{start} {at}");
        }
        // 5 ms of rise and of fall, alike
        assert!(amp(start) < 0.01 && amp(start + 5759) < 0.01);
        assert!(
            (amp(start + 240) - 0.25).abs() < 0.01,
            "{}",
            amp(start + 240)
        );
        assert!((amp(start + 5519) - 0.25).abs() < 0.01);
    }
}

#[test]
fn the_carrier_sits_at_its_offset_and_follows_a_retune() {
    let mut d = SimDevice::new(scene(), SimFaults::default());
    d.start(&settings()).unwrap();
    let f = read_all(&mut d, 9600, &[1200]);
    assert!(level_at(&f, 96_000.0, 600.0) > 0.45);
    assert!(level_at(&f, 96_000.0, 1500.0) < 0.05);
    let now = d.apply(&Command::Retune(7_010_500.0)).unwrap();
    assert!((now.center_hz - 7_010_500.0).abs() < 1e-9);
    let g = read_all(&mut d, 9600, &[1200]);
    assert!(
        level_at(&g, 96_000.0, 100.0) > 0.45,
        "now the carrier is 100 Hz above the centre"
    );
    // a retune that puts the carrier outside the band removes it
    d.apply(&Command::Retune(7_100_000.0)).unwrap();
    let h = read_all(&mut d, 9600, &[1200]);
    assert!(level_at(&h, 96_000.0, 0.0) < 0.05);
}

#[test]
fn keying_switches_the_carrier_on_and_off() {
    let mut s = scene();
    s.noise = 0.0;
    s.tones[0].on_frames = 1000;
    s.tones[0].off_frames = 1000;
    let mut d = SimDevice::new(s, SimFaults::default());
    d.start(&settings()).unwrap();
    let f = read_all(&mut d, 2000, &[2000]);
    assert!(f[..1000].iter().all(|&(i, q)| i.abs() + q.abs() > 0.0));
    assert!(f[1000..].iter().all(|&(i, q)| i == 0.0 && q == 0.0));
}

#[test]
fn a_rate_the_device_does_not_offer_is_refused() {
    let mut d = SimDevice::new(scene(), SimFaults::default());
    let mut s = settings();
    s.sample_rate = 100_000;
    assert!(matches!(d.start(&s), Err(DeviceError::Refused(_))));
    d.start(&settings()).unwrap();
    assert!(matches!(
        d.apply(&Command::Rate(12_345)),
        Err(DeviceError::Refused(_))
    ));
    assert_eq!(d.apply(&Command::Rate(48_000)).unwrap().sample_rate, 48_000);
}

#[test]
fn faults_land_on_the_same_frame_for_any_read_size() {
    let faults = SimFaults {
        overflow_every: Some((1000, 40)),
        ..SimFaults::default()
    };
    for sizes in [&[4096usize][..], &[1, 999, 17, 2000]] {
        let mut d = SimDevice::new(scene(), faults.clone());
        d.start(&settings()).unwrap();
        let (mut got, mut overflows) = (0usize, Vec::new());
        while got < 5000 {
            let mut b = vec![(0.0, 0.0); sizes[overflows.len() % sizes.len()].min(5000 - got)];
            match d.read(&mut b) {
                Ok(n) => got += n,
                Err(DeviceError::Overflow { lost }) => overflows.push((got, lost)),
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(
            overflows,
            vec![
                (1000, Some(40)),
                (2000, Some(40)),
                (3000, Some(40)),
                (4000, Some(40))
            ]
        );
    }
}

#[test]
fn timeouts_a_disconnect_and_the_end_come_at_their_frames() {
    let faults = SimFaults {
        timeout_burst: Some((100, 3)),
        disconnect_at: Some(300),
        ..SimFaults::default()
    };
    let mut d = SimDevice::new(scene(), faults);
    d.start(&settings()).unwrap();
    let mut b = vec![(0.0, 0.0); 64];
    let (mut got, mut timeouts) = (0, 0);
    loop {
        match d.read(&mut b) {
            Ok(n) => got += n,
            Err(DeviceError::Timeout) => {
                timeouts += 1;
                assert!((100..=164).contains(&got));
            }
            Err(DeviceError::Disconnected) => break,
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!((got, timeouts), (300, 3));
    assert_eq!(
        d.read(&mut b),
        Err(DeviceError::Disconnected),
        "and it stays disconnected"
    );

    let mut e = SimDevice::new(
        scene(),
        SimFaults {
            end_at: Some(10),
            ..SimFaults::default()
        },
    );
    e.start(&settings()).unwrap();
    assert_eq!(e.read(&mut b).unwrap(), 10);
    assert_eq!(e.read(&mut b), Err(DeviceError::EndOfStream));
}

#[test]
fn start_can_fail_a_given_number_of_times() {
    let mut d = SimDevice::new(
        scene(),
        SimFaults {
            refuse_start: 2,
            ..SimFaults::default()
        },
    );
    assert!(d.start(&settings()).is_err());
    assert!(d.start(&settings()).is_err());
    assert!(d.start(&settings()).is_ok());
    assert!(d.describe().name.starts_with("sim:"));
}

fn iq_file(frames: usize) -> Vec<u8> {
    let spec = IqHeader {
        sample_rate: 48_000,
        format: SampleFormat::S16,
        center_hz: Some(14_030_000.0),
        start_unix: Some(1_700_000_000.0),
    };
    let mut v = header_bytes(&spec, Some(frames as u64)).to_vec();
    for k in 0..frames {
        v.extend_from_slice(&((k % 1000) as i16).to_le_bytes());
        v.extend_from_slice(&(-((k % 1000) as i16)).to_le_bytes());
    }
    v
}

#[test]
fn a_file_plays_as_a_device_with_a_fixed_centre_and_rate() {
    let bytes = iq_file(2500);
    let len = bytes.len() as u64;
    let r = IqReader::from_reader(Cursor::new(bytes), len, "t.wav", None).unwrap();
    let mut d = FileDevice::from_reader(r, false);
    let mut s = settings();
    s.sample_rate = 96_000;
    assert!(
        matches!(d.start(&s), Err(DeviceError::Refused(_))),
        "the file has 48 kHz"
    );
    s.sample_rate = 48_000;
    let got = d.start(&s).unwrap();
    assert_eq!((got.sample_rate, got.center_hz), (48_000, 14_030_000.0));
    assert!(matches!(
        d.apply(&Command::Retune(7e6)),
        Err(DeviceError::Refused(_))
    ));
    assert!(matches!(
        d.apply(&Command::Rate(96_000)),
        Err(DeviceError::Refused(_))
    ));
    assert!(d.apply(&Command::Gain(10.0)).is_ok());
    let mut all = Vec::new();
    let mut b = vec![(0.0, 0.0); 1000];
    loop {
        match d.read(&mut b) {
            Ok(n) => all.extend_from_slice(&b[..n]),
            Err(DeviceError::EndOfStream) => break,
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(all.len(), 2500);
    assert!((all[5].0 - 5.0 / 32768.0).abs() < 1e-7 && (all[5].1 + 5.0 / 32768.0).abs() < 1e-7);
    assert_eq!(d.describe().sample_rates, vec![48_000]);
}
