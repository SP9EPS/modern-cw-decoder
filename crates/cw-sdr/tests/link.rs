#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// socket pairs (`std::os::unix`) and a helper child process: the test runs on Unix only
#![cfg(unix)]
//! Client and helper of CWIQ/1 talking to each other (T44.3): in one process over socket pairs, and with the helper
//! as a real child process over pipes (threshold K1b).

use cw_sdr::proto::{DeviceEntry, SampleFormat};
use cw_sdr::{
    serve, Command, DeviceError, Host, IqDevice, LinkState, MarkKind, Piece, Receiver,
    ReceiverConfig, Remote, Settings, SimDevice, SimFaults, SimScene, SimTone,
};
use std::io::{BufReader, Cursor};
use std::os::unix::net::UnixStream;
use std::process::{Command as Proc, Stdio};
use std::time::{Duration, Instant};

fn scene() -> SimScene {
    SimScene {
        seed: 1,
        noise: 0.01,
        tones: vec![SimTone {
            rf_hz: 7_010_600.0,
            amp: 0.5,
            on_frames: 0,
            off_frames: 0,
            runs: Vec::new(),
        }],
        rates: Vec::new(),
    }
}

struct TestHost {
    faults: SimFaults,
}

impl Host for TestHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        vec![DeviceEntry {
            label: "sim:1".into(),
            name: "Simulated".into(),
        }]
    }
    fn open(&mut self, label: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        if label != "sim:1" {
            return Err(DeviceError::Refused(format!("no device {label}")));
        }
        Ok(Box::new(SimDevice::new(scene(), self.faults.clone())))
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

fn cfg() -> ReceiverConfig {
    ReceiverConfig {
        ring_frames: 1 << 16,
        block_frames: 1024,
        mark_capacity: 256,
        reconnect_min: Duration::from_millis(5),
        reconnect_max: Duration::from_millis(20),
        lossless: true,
    }
}

/// A helper in a thread of this process, reached through a socket pair.
fn helper(faults: SimFaults) -> Remote {
    let (a, b) = UnixStream::pair().unwrap();
    let (b_read, b_write) = (b.try_clone().unwrap(), b);
    std::thread::spawn(move || {
        let _ = serve(
            BufReader::new(b_read),
            b_write,
            TestHost { faults },
            "test-helper",
            cfg(),
        );
    });
    Remote::connect(a.try_clone().unwrap(), a).unwrap()
}

type Marks = Vec<(u64, MarkKind)>;

/// How long a test waits for something that comes in a moment: only a hang reaches it, a busy computer does not.
const HANG: Duration = Duration::from_secs(120);

fn drain_until(
    rx: &mut Receiver,
    mut f: impl FnMut(&mut Receiver, &[(f32, f32)], &[(u64, MarkKind)]) -> bool,
) -> (Vec<(f32, f32)>, Marks) {
    let (mut frames, mut marks) = (Vec::new(), Vec::new());
    let t0 = Instant::now();
    while t0.elapsed() < HANG {
        rx.drain(4096, |p| match p {
            Piece::Frames(x) => frames.extend_from_slice(x),
            Piece::Mark(m) => marks.push((m.at_frame, m.kind)),
        });
        if f(rx, &frames, &marks) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    (frames, marks)
}

#[test]
fn the_client_lists_devices_and_streams_the_same_frames_as_the_device() {
    let mut remote = helper(SimFaults::default());
    assert_eq!(remote.helper(), "test-helper");
    assert_eq!(
        remote.list().unwrap(),
        vec![DeviceEntry {
            label: "sim:1".into(),
            name: "Simulated".into()
        }]
    );
    let dev = remote.into_device("sim:1", SampleFormat::Cf32);
    let mut dev_slot = Some(dev);
    let factory: cw_sdr::DeviceFactory = Box::new(move || {
        dev_slot
            .take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let mut rx = Receiver::spawn(factory, settings(), cfg()).unwrap();
    let (frames, marks) = drain_until(&mut rx, |_, f, _| f.len() >= 30_000);
    let mut direct = SimDevice::new(scene(), SimFaults::default());
    direct.start(&settings()).unwrap();
    let mut want = vec![(0.0, 0.0); 30_000];
    let mut got = 0;
    while got < want.len() {
        got += direct.read(&mut want[got..]).unwrap();
    }
    assert_eq!(frames[..30_000], want[..], "cf32 is exact");
    assert!(marks.iter().any(|(_, k)| *k
        == MarkKind::Rate {
            sample_rate: 96_000
        }));
    assert_eq!(rx.link_state(), LinkState::Running);
}

/// Counts up, as fast as it is read: frame `n` is `(n, 0)`.
struct Counting(u64);

impl IqDevice for Counting {
    fn describe(&self) -> cw_sdr::DeviceInfo {
        SimDevice::new(scene(), SimFaults::default()).describe()
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        Ok(s.clone())
    }
    fn read(&mut self, out: &mut [(f32, f32)]) -> Result<usize, DeviceError> {
        for f in out.iter_mut() {
            *f = (self.0 as f32, 0.0);
            self.0 += 1;
        }
        Ok(out.len())
    }
    fn apply(&mut self, _: &Command) -> Result<Settings, DeviceError> {
        Err(DeviceError::Refused("fixed".into()))
    }
    fn stop(&mut self) {}
}

struct CountingHost;

impl Host for CountingHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        Vec::new()
    }
    fn open(&mut self, _: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        Ok(Box::new(Counting(0)))
    }
}

/// A reader that falls behind: the ring of the helper is full and wraps inside a block of data again and again. No frame may get
/// lost on the way (a block longer than a data frame can carry was cut, and the client then gave the connection up).
#[test]
fn a_backlog_that_wraps_the_ring_of_the_helper_loses_nothing() {
    let (a, b) = UnixStream::pair().unwrap();
    let (b_read, b_write) = (b.try_clone().unwrap(), b);
    // not a multiple of the block, so the ring wraps at another place of a block each time
    let small = ReceiverConfig {
        ring_frames: 20_011,
        ..cfg()
    };
    std::thread::spawn(move || {
        let _ = serve(BufReader::new(b_read), b_write, CountingHost, "h", small);
    });
    let remote = Remote::connect(a.try_clone().unwrap(), a).unwrap();
    let mut slot = Some(remote.into_device("x", SampleFormat::Cf32));
    let factory: cw_sdr::DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let mut rx = Receiver::spawn(factory, settings(), cfg()).unwrap();
    // long enough for every buffer on the way to fill up
    std::thread::sleep(Duration::from_millis(300));
    let (frames, marks) = drain_until(&mut rx, |_, f, _| f.len() >= 1_000_000);
    assert!(
        frames.len() >= 1_000_000,
        "{} {} {marks:?}",
        frames.len(),
        rx.last_error()
    );
    assert!(frames.iter().enumerate().all(|(n, f)| f.0 == n as f32));
    assert_eq!(rx.link_state(), LinkState::Running, "{}", rx.last_error());
}

#[test]
fn a_gap_and_a_retune_of_the_helper_reach_the_client_at_the_same_frame() {
    let remote = helper(SimFaults {
        overflow_every: Some((5000, 100)),
        ..SimFaults::default()
    });
    let mut slot = Some(remote.into_device("sim:1", SampleFormat::Cs16));
    let factory: cw_sdr::DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let mut rx = Receiver::spawn(factory, settings(), cfg()).unwrap();
    let (_, marks) = drain_until(&mut rx, |_, f, _| f.len() >= 16_000);
    let gaps: Vec<(u64, Option<u64>)> = marks
        .iter()
        .filter_map(|(at, k)| {
            if let MarkKind::Gap { lost } = k {
                Some((*at, *lost))
            } else {
                None
            }
        })
        .collect();
    assert!(gaps.len() >= 3, "{gaps:?} {marks:?}");
    for (k, (at, lost)) in gaps.iter().enumerate() {
        assert_eq!((*at, *lost), (5000 * (k as u64 + 1), Some(100)));
    }
    rx.command(Command::Retune(7_020_000.0)).unwrap();
    let (_, marks) = drain_until(&mut rx, |r, _, _| r.settings().center_hz == 7_020_000.0);
    assert_eq!(rx.settings().center_hz, 7_020_000.0);
    let _ = marks;
}

#[test]
fn a_device_the_helper_cannot_open_is_an_error_not_a_hang() {
    let remote = helper(SimFaults::default());
    let mut dev = remote.into_device("no-such", SampleFormat::Cs16);
    let e = dev.start(&settings()).unwrap_err();
    assert!(e.to_string().contains("no-such"), "{e}");
    let mut again = helper(SimFaults::default()).into_device("sim:1", SampleFormat::Cs16);
    again.start(&settings()).unwrap();
    assert!(
        again.start(&settings()).is_err(),
        "a remote device is started once"
    );
    again.stop();
}

#[test]
fn a_helper_that_goes_away_is_a_disconnect() {
    let (a, b) = UnixStream::pair().unwrap();
    let b2 = b.try_clone().unwrap();
    std::thread::spawn(move || {
        let _ = serve(
            BufReader::new(b2),
            b,
            TestHost {
                faults: SimFaults::default(),
            },
            "h",
            cfg(),
        );
    });
    let mut dev = Remote::connect(a.try_clone().unwrap(), a.try_clone().unwrap())
        .unwrap()
        .into_device("sim:1", SampleFormat::Cs16);
    dev.start(&settings()).unwrap();
    let mut buf = vec![(0.0, 0.0); 256];
    assert!(dev.read(&mut buf).is_ok());
    a.shutdown(std::net::Shutdown::Both).unwrap();
    let t0 = Instant::now();
    loop {
        match dev.read(&mut buf) {
            Ok(_) | Err(DeviceError::Timeout) => assert!(t0.elapsed() < HANG),
            Err(e) => {
                assert_eq!(e, DeviceError::Disconnected);
                break;
            }
        }
    }
}

#[test]
fn hostile_requests_get_errors_and_the_helper_keeps_serving() {
    let mut input = Vec::new();
    input.extend_from_slice(b"not json\n");
    input.extend_from_slice(&vec![b'x'; 100_000]);
    input.extend_from_slice(
        b"\n\xff\xfe\n{\"cmd\":\"open\",\"device\":\"x\",\"center_hz\":-5,\"sample_rate\":1}\n\n",
    );
    input.extend_from_slice(b"{\"cmd\":\"set\",\"center_hz\":1.0}\n{\"cmd\":\"list\"}\n");
    let mut out = Vec::new();
    serve(
        Cursor::new(input),
        &mut out,
        TestHost {
            faults: SimFaults::default(),
        },
        "h",
        cfg(),
    )
    .unwrap();
    let text = String::from_utf8_lossy(&out);
    assert_eq!(text.matches("\"re\":\"error\"").count(), 5, "{text}");
    assert!(text.contains("\"re\":\"list\""));
    assert!(text.contains("request line is too long"));
    assert!(text.contains("no device is open"));
}

#[test]
fn helper_output_of_hostile_bytes_ends_the_connection_without_a_panic() {
    use cw_sdr::proto::{encode_data, encode_text, FrameKind};
    let mut hello = Vec::new();
    encode_text(
        &mut hello,
        FrameKind::Hello,
        r#"{"proto":"CWIQ/1","helper":"h"}"#,
    );
    let mut cases: Vec<Vec<u8>> = Vec::new();
    let mut gap = hello.clone();
    encode_data(&mut gap, 99, SampleFormat::Cs16, &[(0.0, 0.0)]);
    cases.push(gap); // data that does not start at frame 0
    let mut wrong = Vec::new();
    encode_text(&mut wrong, FrameKind::Log, "no hello first");
    cases.push(wrong);
    for junk in cw_testkit::hostile::random_bytes(5, 40, 400) {
        let mut v = hello.clone();
        v.extend_from_slice(&junk);
        cases.push(v);
    }
    for c in cases {
        match Remote::connect(Cursor::new(c), std::io::sink()) {
            Err(_) => {}
            Ok(r) => {
                let mut dev = r.into_device("x", SampleFormat::Cs16);
                // the reader thread stops on the bad input; start then fails or reports a disconnect
                let _ = dev.start(&settings());
                let mut b = vec![(0.0, 0.0); 64];
                let _ = dev.read(&mut b);
            }
        }
    }
}

/// K1b: 8 s of a 2.4 MS/s `cs16` stream from a helper process through real pipes: no loss. The seconds are those of the stream: the device
/// makes its frames no faster than that, and later on a busy computer. What is slower than the device on the way fills a ring and loses
/// frames, so the frames tell that the way keeps up, and the clock would tell only how much of the computer the test got.
#[test]
fn a_helper_process_streams_2_4_msps_without_loss() {
    let exe = env!("CARGO_BIN_EXE_cw-sdr-sim");
    let mut child = Proc::new(exe)
        .arg("--realtime")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let stdin = child.stdin.take().unwrap();
    let remote = Remote::connect(stdout, stdin).unwrap();
    assert_eq!(remote.helper(), "cw-sdr-sim");
    let mut slot = Some(remote.into_device("sim:1", SampleFormat::Cs16));
    let factory: cw_sdr::DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let mut config = cfg();
    config.ring_frames = 1 << 21;
    config.block_frames = 16_384;
    config.lossless = false;
    let s = Settings {
        center_hz: 7_010_000.0,
        sample_rate: 2_400_000,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let t0 = Instant::now();
    let mut rx = Receiver::spawn(factory, s.clone(), config).unwrap();
    let (mut total, mut gaps, mut first) = (0u64, 0usize, Vec::new());
    while total < 8 * 2_400_000 && t0.elapsed() < HANG {
        rx.drain(1 << 16, |p| match p {
            Piece::Frames(f) => {
                if first.len() < 50_000 {
                    first.extend_from_slice(f);
                }
                total += f.len() as u64;
            }
            Piece::Mark(m) => {
                if matches!(m.kind, MarkKind::Gap { .. }) {
                    gaps += 1;
                }
            }
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    let c = rx.counters().snapshot();
    println!(
        "K1b: {total} frames in {:.2} s, counters {c:?}",
        t0.elapsed().as_secs_f64()
    );
    drop(rx);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        (gaps, c.lost_frames, c.ring_drops, c.overflows),
        (0, 0, 0, 0)
    );
    assert!(total >= 8 * 2_400_000, "{total}: the stream stopped");
    assert!(t0.elapsed() > Duration::from_millis(7500), "not paced");
    // the beginning equals the simulated stream through the 16-bit quantisation
    let mut direct = SimDevice::new(scene(), SimFaults::default());
    direct.start(&s).unwrap();
    let mut want = vec![(0.0, 0.0); 50_000];
    let mut got = 0;
    while got < want.len() {
        got += direct.read(&mut want[got..]).unwrap();
    }
    assert!(first
        .iter()
        .zip(&want)
        .all(|(a, b)| (a.0 - b.0).abs() <= 1.0 / 32768.0 && (a.1 - b.1).abs() <= 1.0 / 32768.0));
}

/// T44.37: a helper started without a console answers like any other, and `close` comes back only when its process is gone.
#[test]
fn a_hidden_helper_lists_its_devices_and_is_gone_after_close() {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_cw-sdr-sim"));
    let mut remote = cw_sdr::spec::spawn_hidden(exe, &[], cw_sdr::REPLY_WAIT).unwrap();
    let list = remote.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].label, "sim:1");
    let id = remote.child_id().unwrap();
    let process = std::path::PathBuf::from(format!("/proc/{id}"));
    assert_eq!(process.exists(), cfg!(target_os = "linux"));
    remote.close();
    assert!(!process.exists());
}

/// A helper that starts and says nothing is not waited for longer than the limit, and it does not stay behind.
#[test]
fn a_helper_that_never_greets_is_given_up_after_the_limit() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let limit = Duration::from_millis(200);
    let t0 = Instant::now();
    let Err(e) = Remote::connect_within(ours.try_clone().unwrap(), ours, limit) else {
        panic!("connected to nobody");
    };
    assert!(t0.elapsed() >= limit && t0.elapsed() < cw_sdr::REPLY_WAIT);
    assert!(e.to_string().contains("no greeting in 0.2 s"), "{e}");
    drop(theirs);
    // a helper that ends at once is not waited for at all
    let (ours, theirs) = UnixStream::pair().unwrap();
    drop(theirs);
    assert!(Remote::connect(ours.try_clone().unwrap(), ours).is_err());

    // a program that reads and never writes: `cat` with nothing to read
    let Err(e) = cw_sdr::spec::spawn_hidden(std::path::Path::new("/bin/cat"), &[], limit) else {
        panic!("connected to cat");
    };
    assert!(e.0.starts_with("helper: "), "{e}");
}

/// The helpers that were told to end can be waited for: after that they are gone.
#[test]
fn the_helpers_that_end_can_be_waited_for() {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_cw-sdr-sim"));
    let remote = cw_sdr::spec::spawn_hidden(exe, &[], cw_sdr::REPLY_WAIT).unwrap();
    let t0 = Instant::now();
    drop(remote);
    assert!(cw_sdr::wait_for_ended_helpers(HANG));
    assert!(t0.elapsed() < HANG);
    assert!(cw_sdr::wait_for_ended_helpers(Duration::ZERO));
}
