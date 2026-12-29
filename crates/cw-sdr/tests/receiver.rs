#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The receiver thread (T44.2): order of frames and markers, gaps, time-outs, reconnecting, commands, a full ring.

use cw_iq::iqfile::{header_bytes, IqHeader, IqReader, SampleFormat};
use cw_sdr::{
    Backoff, Command, DeviceError, DeviceFactory, FileDevice, Frame, LinkState, Mark, MarkKind,
    Piece, Receiver, ReceiverConfig, Settings, SimDevice, SimFaults, SimScene, SimTone,
    TIMEOUT_LIMIT,
};
use std::io::Cursor;
use std::time::{Duration, Instant};

fn scene() -> SimScene {
    SimScene {
        seed: 3,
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

fn fast_cfg() -> ReceiverConfig {
    ReceiverConfig {
        ring_frames: 1 << 16,
        block_frames: 512,
        mark_capacity: 256,
        reconnect_min: Duration::from_millis(5),
        reconnect_max: Duration::from_millis(20),
        lossless: true,
    }
}

fn sim_factory(faults: Vec<SimFaults>) -> DeviceFactory {
    let mut n = 0usize;
    Box::new(move || {
        let f = faults.get(n).cloned().unwrap_or_default();
        n += 1;
        Ok(Box::new(SimDevice::new(scene(), f)))
    })
}

#[derive(Debug, Default)]
struct Got {
    frames: Vec<Frame>,
    /// (mark, frames drained before it)
    marks: Vec<(Mark, usize)>,
}

/// Drains until `done` says so or the time is up.
fn drain_until(
    rx: &mut Receiver,
    got: &mut Got,
    secs: u64,
    mut done: impl FnMut(&Receiver, &Got) -> bool,
) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        let mut marks = Vec::new();
        let mut frames = Vec::new();
        rx.drain(2048, |p| match p {
            Piece::Frames(f) => frames.extend_from_slice(f),
            Piece::Mark(m) => marks.push((m, got.frames.len() + frames.len())),
        });
        got.frames.extend(frames);
        got.marks.extend(marks);
        if done(rx, got) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn kinds(g: &Got) -> Vec<MarkKind> {
    g.marks.iter().map(|(m, _)| m.kind).collect()
}

#[test]
fn frames_arrive_in_order_and_equal_the_device_stream() {
    let mut rx = Receiver::spawn(sim_factory(vec![]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 20_000);
    let mut direct = SimDevice::new(scene(), SimFaults::default());
    cw_sdr::IqDevice::start(&mut direct, &settings()).unwrap();
    let mut want = Vec::new();
    while want.len() < got.frames.len() {
        let mut b = vec![(0.0, 0.0); 1000];
        let n = cw_sdr::IqDevice::read(&mut direct, &mut b).unwrap();
        want.extend_from_slice(&b[..n]);
    }
    assert_eq!(got.frames[..], want[..got.frames.len()]);
    assert_eq!(rx.link_state(), LinkState::Running);
    assert!(
        rx.counters().take_peak() > 0.4,
        "the peak shows the level of the carrier"
    );
    assert!(rx.counters().snapshot().frames as usize >= got.frames.len());
    // the first markers: connecting, rate, centre, running, all before the first frame
    let k = kinds(&got);
    assert_eq!(k[0], MarkKind::State(LinkState::Connecting));
    assert_eq!(
        k[1],
        MarkKind::Rate {
            sample_rate: 96_000
        }
    );
    assert_eq!(
        k[2],
        MarkKind::Retune {
            center_hz: 7_010_000.0
        }
    );
    assert!(got.marks[..3].iter().all(|(_, before)| *before == 0));
}

#[test]
fn an_overflow_is_a_gap_marker_at_the_exact_frame() {
    let f = SimFaults {
        overflow_every: Some((1000, 40)),
        ..SimFaults::default()
    };
    let mut rx = Receiver::spawn(sim_factory(vec![f]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 4500);
    let gaps: Vec<(u64, Option<u64>)> = got
        .marks
        .iter()
        .filter_map(|(m, _)| match m.kind {
            MarkKind::Gap { lost } => Some((m.at_frame, lost)),
            _ => None,
        })
        .collect();
    assert!(gaps.len() >= 4);
    for (k, (at, lost)) in gaps.iter().enumerate() {
        assert_eq!((*at, *lost), (1000 * (k as u64 + 1), Some(40)));
    }
    for (m, before) in &got.marks {
        if matches!(m.kind, MarkKind::Gap { .. }) {
            assert_eq!(
                m.at_frame as usize, *before,
                "the marker comes between exactly these frames"
            );
        }
    }
    let c = rx.counters().snapshot();
    assert!(c.overflows >= 4 && c.lost_frames >= 160);
}

#[test]
fn repeated_time_outs_make_the_link_not_responding_and_it_recovers() {
    let f = SimFaults {
        timeout_burst: Some((1000, TIMEOUT_LIMIT + 5)),
        ..SimFaults::default()
    };
    let mut rx = Receiver::spawn(sim_factory(vec![f]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 3000);
    let states: Vec<LinkState> = kinds(&got)
        .into_iter()
        .filter_map(|k| {
            if let MarkKind::State(s) = k {
                Some(s)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        states,
        vec![
            LinkState::Connecting,
            LinkState::Running,
            LinkState::NotResponding,
            LinkState::Running
        ]
    );
    assert_eq!(
        rx.counters().snapshot().timeouts,
        u64::from(TIMEOUT_LIMIT) + 5
    );
}

#[test]
fn a_lost_device_is_opened_again_and_the_stream_goes_on() {
    let first = SimFaults {
        disconnect_at: Some(700),
        ..SimFaults::default()
    };
    let mut rx = Receiver::spawn(sim_factory(vec![first]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |r, g| {
        r.counters().snapshot().reconnects == 1 && g.frames.len() >= 2000
    });
    let k = kinds(&got);
    let states: Vec<LinkState> = k
        .iter()
        .filter_map(|k| {
            if let MarkKind::State(s) = k {
                Some(*s)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        states,
        vec![
            LinkState::Connecting,
            LinkState::Running,
            LinkState::Reconnecting,
            LinkState::Connecting,
            LinkState::Running
        ]
    );
    assert!(k.contains(&MarkKind::Gap { lost: None }));
    // after the restart the rate and the centre are announced again
    let rates = k
        .iter()
        .filter(|m| matches!(m, MarkKind::Rate { .. }))
        .count();
    assert_eq!(rates, 2);
    assert!(rx.last_error().contains("disconnected"));
}

#[test]
fn a_device_that_will_not_start_is_tried_again_until_it_does() {
    let f = SimFaults {
        refuse_start: 3,
        ..SimFaults::default()
    };
    let mut rx = Receiver::spawn(sim_factory(vec![f]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    // the factory makes a new device each time, and only the first has the fault: the second works at once
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 1000);
    assert!(got.frames.len() >= 1000);
    assert!(rx.last_error().contains("simulated start failure"));
}

#[test]
fn a_factory_that_fails_does_not_stop_the_thread() {
    let mut tries = 0;
    let factory: DeviceFactory = Box::new(move || {
        tries += 1;
        if tries < 3 {
            Err(DeviceError::Other("no such device".to_string()))
        } else {
            Ok(Box::new(SimDevice::new(scene(), SimFaults::default())))
        }
    });
    let mut rx = Receiver::spawn(factory, settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 1000);
    assert!(got.frames.len() >= 1000);
}

#[test]
fn commands_retune_and_refusals_are_counted() {
    let mut rx = Receiver::spawn(sim_factory(vec![]), settings(), fast_cfg()).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| g.frames.len() >= 1000);
    rx.command(Command::Retune(7_020_000.0)).unwrap();
    rx.command(Command::Rate(12_345)).unwrap();
    rx.command(Command::Gain(20.0)).unwrap();
    drain_until(&mut rx, &mut got, 5, |r, _| {
        r.settings().center_hz == 7_020_000.0
            && r.settings().gain_db == Some(20.0)
            && r.counters().snapshot().command_errors == 1
    });
    assert_eq!(rx.settings().center_hz, 7_020_000.0);
    assert_eq!(
        rx.settings().sample_rate,
        96_000,
        "the refused rate changed nothing"
    );
    assert_eq!(rx.settings().gain_db, Some(20.0));
    assert!(rx.last_error().contains("12345"));
    drain_until(&mut rx, &mut got, 5, |_, g| {
        g.marks.iter().any(
            |(m, _)| matches!(m.kind, MarkKind::Retune { center_hz } if center_hz == 7_020_000.0),
        )
    });
    let (m, before) = got
        .marks
        .iter()
        .find(|(m, _)| matches!(m.kind, MarkKind::Retune { center_hz } if center_hz == 7_020_000.0))
        .unwrap();
    assert_eq!(m.at_frame as usize, *before);
    let mut rx2 = Receiver::spawn(sim_factory(vec![]), settings(), fast_cfg()).unwrap();
    for _ in 0..32 {
        let _ = rx2.command(Command::Gain(1.0));
    }
    assert!(matches!(
        rx2.command(Command::Gain(1.0)),
        Ok(_) | Err(cw_sdr::SdrError::QueueFull)
    ));
}

#[test]
fn a_full_ring_drops_frames_and_says_so() {
    let mut cfg = fast_cfg();
    cfg.ring_frames = 4096;
    cfg.lossless = false;
    let mut rx = Receiver::spawn(sim_factory(vec![]), settings(), cfg).unwrap();
    std::thread::sleep(Duration::from_millis(300)); // nobody reads
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 5, |_, g| {
        g.marks
            .iter()
            .filter(|(m, _)| matches!(m.kind, MarkKind::Gap { .. }))
            .count()
            >= 1
    });
    let c = rx.counters().snapshot();
    assert!(c.ring_drops > 0 && c.lost_frames > 0);
    assert!(kinds(&got)
        .iter()
        .any(|k| matches!(k, MarkKind::Gap { lost: Some(n) } if *n > 0)));
    assert!(c.frames >= 4096);
}

#[test]
fn a_file_plays_to_the_end_without_loss_and_the_link_ends() {
    let frames = 20_000usize;
    let spec = IqHeader {
        sample_rate: 48_000,
        format: SampleFormat::S16,
        center_hz: Some(14_030_000.0),
        start_unix: None,
    };
    let mut bytes = header_bytes(&spec, Some(frames as u64)).to_vec();
    for k in 0..frames {
        bytes.extend_from_slice(&((k % 30_000) as i16).to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
    }
    let len = bytes.len() as u64;
    let reader = IqReader::from_reader(Cursor::new(bytes), len, "f.wav", None).unwrap();
    let dev = FileDevice::from_reader(reader, false);
    let mut slot = Some(dev);
    let factory: DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn cw_sdr::IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let mut cfg = fast_cfg();
    cfg.ring_frames = 1024; // much smaller than the file: lossless waits for the consumer
    let s = Settings {
        center_hz: 14_030_000.0,
        sample_rate: 48_000,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let mut rx = Receiver::spawn(factory, s, cfg).unwrap();
    let mut got = Got::default();
    drain_until(&mut rx, &mut got, 10, |r, g| {
        r.link_state() == LinkState::Ended && g.frames.len() >= frames
    });
    assert_eq!(got.frames.len(), frames);
    assert!(got
        .frames
        .iter()
        .enumerate()
        .all(|(k, f)| (f.0 - (k % 30_000) as f32 / 32768.0).abs() < 1e-6));
    assert_eq!(rx.counters().snapshot().lost_frames, 0);
    assert_eq!(rx.link_state(), LinkState::Ended);
}

#[test]
fn dropping_the_receiver_stops_the_thread_quickly() {
    let rx = Receiver::spawn(sim_factory(vec![]), settings(), fast_cfg()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let t0 = Instant::now();
    drop(rx);
    assert!(t0.elapsed() < Duration::from_secs(2));
    let bad = Receiver::spawn(
        sim_factory(vec![]),
        settings(),
        ReceiverConfig {
            ring_frames: 0,
            ..fast_cfg()
        },
    );
    assert!(matches!(bad, Err(cw_sdr::SdrError::Config(_))));
}

/// T44.38: a receiver that opens a lost device again is closed without waiting for the driver. Who opens the next one can wait for it, and the
/// device that comes too late is not started.
#[test]
fn a_receiver_is_dropped_at_once_while_a_driver_holds_its_thread() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};

    struct Late(Arc<AtomicUsize>);
    impl cw_sdr::IqDevice for Late {
        fn describe(&self) -> cw_sdr::DeviceInfo {
            cw_sdr::DeviceInfo {
                name: "late".into(),
                sample_rates: Vec::new(),
                center_range_hz: (0.0, 1e9),
            }
        }
        fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(s.clone())
        }
        fn read(&mut self, _: &mut [Frame]) -> Result<usize, DeviceError> {
            Err(DeviceError::Timeout)
        }
        fn apply(&mut self, _: &Command) -> Result<Settings, DeviceError> {
            Err(DeviceError::Disconnected)
        }
        fn stop(&mut self) {}
    }

    let started = Arc::new(AtomicUsize::new(0));
    let (asks, asked) = mpsc::channel();
    let (let_go, held) = mpsc::channel::<()>();
    let count = Arc::clone(&started);
    let mut first = true;
    let factory: DeviceFactory = Box::new(move || {
        if std::mem::take(&mut first) {
            return Err(DeviceError::Disconnected);
        }
        asks.send(()).unwrap();
        held.recv().unwrap();
        Ok(Box::new(Late(Arc::clone(&count))))
    });
    let rx = Receiver::spawn(factory, settings(), fast_cfg()).unwrap();
    asked.recv_timeout(Duration::from_secs(20)).unwrap();
    // the driver is let go only after the drop: a drop that waited for it would never end
    drop(rx);
    assert!(!cw_sdr::wait_for_ended_helpers(Duration::from_millis(50)));
    let_go.send(()).unwrap();
    assert!(cw_sdr::wait_for_ended_helpers(Duration::from_secs(20)));
    assert_eq!(started.load(Ordering::SeqCst), 0);
}

#[test]
fn the_reconnect_delay_doubles_up_to_the_maximum_and_resets() {
    let mut b = Backoff::new(Duration::from_secs(2), Duration::from_secs(10));
    let seq: Vec<u64> = (0..5).map(|_| b.next_delay().as_secs()).collect();
    assert_eq!(seq, vec![2, 4, 8, 10, 10]);
    b.reset();
    assert_eq!(b.next_delay().as_secs(), 2);
}

#[test]
fn the_crate_has_no_unsafe_and_no_transmit_path() {
    for (name, text) in [
        ("lib", include_str!("../src/lib.rs")),
        ("device", include_str!("../src/device.rs")),
        ("error", include_str!("../src/error.rs")),
        ("file", include_str!("../src/file.rs")),
        ("receiver", include_str!("../src/receiver.rs")),
        ("sim", include_str!("../src/sim.rs")),
    ] {
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!code.contains("unsafe"), "{name}");
        assert!(!code.to_lowercase().contains("tx_stream"), "{name}");
    }
}

#[test]
fn the_runner_of_the_band_says_the_centre_of_the_frames_it_has_taken() {
    let rx = Receiver::spawn(sim_factory(vec![]), settings(), fast_cfg()).unwrap();
    let first = settings().center_hz;
    let model = cw_iq::trackdec::load_model(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
    )
    .unwrap();
    let cfg = cw_iq::live::LiveConfig::new(96_000, Some(first));
    let mut runner = cw_sdr::band::BandRunner::new(rx, cfg, model).unwrap();
    assert!((runner.center_hz() - first).abs() < 1e-6);
    runner
        .receiver()
        .command(Command::Retune(7_020_000.0))
        .unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut events = Vec::new();
    while (runner.center_hz() - 7_020_000.0).abs() > 1e-6 {
        assert!(std::time::Instant::now() < end, "{}", runner.center_hz());
        if runner.pump(4096, &mut events) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}
