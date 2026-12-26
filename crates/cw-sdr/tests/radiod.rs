//! `cw-sdr-radiod` end to end on the loopback: an invented sender with the packet format of
//! `docs/results/func1-3a-pakiety-radiod.md`, a second socket on the same port in the place of the recorder, and the
//! CWIQ/1 client of the program.
#![cfg(target_os = "linux")]
// a failed unwrap, expect or panic is a failed test
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sdr::proto::{read_frame, FrameKind, Reply, Request, SampleFormat};
use cw_sdr::{Command, DeviceError, Frame, IqDevice, Remote, RemoteDevice, Settings};
use rustix::net::{bind, socket_with, sockopt, AddressFamily, SocketFlags, SocketType};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::process::{Child, ChildStderr, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const PACKET: u32 = 360;
const SSRCS: [u32; 9] = [1825, 3530, 7020, 10115, 14030, 18082, 21030, 24902, 28030];

/// A UDP socket that shares its port, as `pcmrecord` and the helper do.
fn shared_socket(at: SocketAddrV4) -> std::io::Result<UdpSocket> {
    let fd = socket_with(
        AddressFamily::INET,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        None,
    )?;
    sockopt::set_socket_reuseaddr(&fd, true)?;
    sockopt::set_socket_reuseport(&fd, true)?;
    bind(&fd, &at)?;
    Ok(UdpSocket::from(fd))
}

/// A group and a port of this test run, or `None` when the loopback does not carry multicast here.
fn endpoint(salt: u8) -> Option<SocketAddrV4> {
    let id = std::process::id();
    let group = Ipv4Addr::new(239, 255, (id >> 8) as u8, (id as u8) ^ salt);
    let probe = || -> std::io::Result<SocketAddrV4> {
        // sharing: a child that another test is just starting holds a copy of this socket until its `exec`, so the
        // port may still be taken for a moment after the drop
        let rx = shared_socket(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))?;
        rx.join_multicast_v4(&group, &Ipv4Addr::LOCALHOST)?;
        rx.set_read_timeout(Some(Duration::from_secs(2)))?;
        let to = SocketAddrV4::new(group, rx.local_addr()?.port());
        UdpSocket::bind("127.0.0.1:0")?.send_to(b"probe", to)?;
        rx.recv_from(&mut [0u8; 16])?;
        Ok(to)
    };
    match probe() {
        Ok(to) => Some(to),
        Err(e) => {
            println!("SKIP: no multicast on the loopback here: {e}");
            None
        }
    }
}

/// The stand-in for `pcmrecord`: holds the port before the helper starts and counts every datagram.
struct Recorder {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<u64>,
}

impl Recorder {
    fn start(at: SocketAddrV4) -> Recorder {
        let socket = shared_socket(at).unwrap();
        sockopt::set_ip_add_membership(&socket, at.ip(), &Ipv4Addr::LOCALHOST).unwrap();
        sockopt::set_socket_recv_buffer_size(&socket, 4 << 20).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::spawn(move || {
            let (mut n, mut buf) = (0u64, vec![0u8; 16_000]);
            loop {
                match socket.recv_from(&mut buf) {
                    Ok(_) => n += 1,
                    Err(_) if stop2.load(Ordering::Relaxed) => return n,
                    Err(_) => {}
                }
            }
        });
        Recorder { stop, thread }
    }

    fn count(self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap()
    }
}

struct Helper {
    child: Child,
    stderr: BufReader<ChildStderr>,
}

impl Helper {
    fn start(at: SocketAddrV4) -> (Helper, ChildStdout) {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_cw-sdr-radiod"))
            .args(["--group", &at.ip().to_string()])
            .args(["--port", &at.port().to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        (Helper { child, stderr }, stdout)
    }

    /// Reads diagnostics up to the line that holds `what`.
    fn wait_log(&mut self, what: &str) -> String {
        loop {
            let mut line = String::new();
            assert_ne!(
                self.stderr.read_line(&mut line).unwrap(),
                0,
                "no `{what}` line"
            );
            if line.contains(what) {
                return line;
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn packet(ssrc: u32, seq: u16, timestamp: u32, frames: u32) -> Vec<u8> {
    let mut p = vec![0x80, 79];
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&timestamp.to_be_bytes());
    p.extend_from_slice(&ssrc.to_be_bytes());
    for k in 0..frames {
        // the value says which frame of the channel it is
        let n = (timestamp.wrapping_add(k) % 30_000) as i16;
        p.extend_from_slice(&n.to_le_bytes());
        p.extend_from_slice(&(-n).to_le_bytes());
    }
    p
}

struct Sender {
    socket: UdpSocket,
    other_source: UdpSocket,
    to: SocketAddrV4,
    sent: u64,
}

impl Sender {
    fn new(to: SocketAddrV4) -> Sender {
        Sender {
            socket: UdpSocket::bind("127.0.0.1:0").unwrap(),
            other_source: UdpSocket::bind("127.0.0.2:0").unwrap(),
            to,
            sent: 0,
        }
    }

    fn send(&mut self, data: &[u8]) {
        self.socket.send_to(data, self.to).unwrap();
        self.sent += 1;
    }

    /// One packet of each of the nine channels per round (the wanted one is 7020); rounds in `skip` leave 7020 out.
    fn rounds(&mut self, rounds: std::ops::Range<u32>, skip: std::ops::Range<u32>, offset: u32) {
        for r in rounds {
            for ssrc in SSRCS {
                if !(ssrc == 7020 && skip.contains(&r)) {
                    // the timestamp of the wanted channel wraps during the test
                    let ts = (u32::MAX - 5_000)
                        .wrapping_add(r * PACKET)
                        .wrapping_add(offset);
                    self.send(&packet(ssrc, r as u16, ts, PACKET));
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}

/// Reads until `want` frames came, collecting frames and the lengths of the gaps.
fn read_until(dev: &mut RemoteDevice, want: usize) -> (Vec<Frame>, Vec<Option<u64>>, u32) {
    let (mut frames, mut gaps, mut timeouts) = (Vec::new(), Vec::new(), 0);
    let mut buf = vec![(0.0, 0.0); 4096];
    let end = Instant::now() + Duration::from_secs(30);
    while frames.len() < want {
        assert!(
            Instant::now() < end,
            "{} of {want} frames, gaps {gaps:?}",
            frames.len()
        );
        match dev.read(&mut buf) {
            Ok(n) => frames.extend_from_slice(&buf[..n]),
            Err(DeviceError::Overflow { lost }) => gaps.push(lost),
            Err(DeviceError::Timeout) => timeouts += 1,
            Err(e) => panic!("{e}"),
        }
    }
    (frames, gaps, timeouts)
}

fn settings() -> Settings {
    Settings {
        center_hz: 7_020_000.0,
        sample_rate: RATE,
        gain_db: None,
        agc: false,
        antenna: None,
    }
}

fn index_of(f: Frame) -> u32 {
    (f.0 * 32768.0).round() as u32
}

fn expected_index(frame: u32) -> u32 {
    (u32::MAX - 5_000).wrapping_add(frame) % 30_000
}

#[test]
fn one_channel_reaches_the_client_beside_the_recorder() {
    let Some(at) = endpoint(1) else { return };
    let recorder = Recorder::start(at);
    let (mut helper, stdout) = Helper::start(at);
    let stdin = helper.child.stdin.take().unwrap();
    let mut remote = Remote::connect(stdout, stdin).unwrap();
    assert_eq!(remote.helper(), "cw-sdr-radiod");
    let list = remote.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].label, format!("radiod:{}:{}", at.ip(), at.port()));
    let mut dev = remote.into_device(&list[0].label, SampleFormat::Cs16);
    // `open` answers when the first packet has come, so it waits on a thread of its own
    let opening = std::thread::spawn(move || {
        let r = dev.start(&settings());
        (dev, r)
    });
    helper.wait_log("listening on");
    let mut tx = Sender::new(at);
    tx.rounds(0..20, 0..0, 0);
    // things that must not get into the stream
    tx.send(&[0x80, 79, 0, 1, 0]);
    tx.send(&packet(7020, 20, 0, 0));
    tx.send(&packet(1234, 0, 0, PACKET));
    let mut big = packet(7020, 20, 0, 0);
    big.resize(9_100, 0);
    tx.send(&big);
    tx.other_source
        .send_to(
            &packet(
                7020,
                20,
                (u32::MAX - 5_000).wrapping_add(20 * PACKET),
                PACKET,
            ),
            at,
        )
        .unwrap();
    tx.sent += 1;
    // three packets of the channel are lost
    tx.rounds(20..40, 25..28, 0);
    let (mut dev, opened) = opening.join().unwrap();
    assert_eq!(opened.unwrap(), settings());

    let (frames, gaps, _) = read_until(&mut dev, (37 * PACKET) as usize);
    assert_eq!(frames.len(), (37 * PACKET) as usize);
    assert_eq!(gaps, vec![Some(u64::from(3 * PACKET))]);
    let mut frame = 0;
    for (k, &f) in frames.iter().enumerate() {
        if k as u32 == 25 * PACKET {
            frame += 3 * PACKET;
        }
        assert_eq!(index_of(f), expected_index(frame), "frame {k}");
        assert!((f.0 + f.1).abs() < 1e-6, "I and Q");
        frame += 1;
    }

    // silence: the link is not responding, and it comes back by itself
    let t0 = Instant::now();
    let mut buf = vec![(0.0, 0.0); 4096];
    while t0.elapsed() < Duration::from_millis(2_600) {
        assert_eq!(dev.read(&mut buf), Err(DeviceError::Timeout));
    }
    tx.rounds(40..50, 0..0, 1_000);
    let (frames, gaps, _) = read_until(&mut dev, (10 * PACKET) as usize);
    assert_eq!(gaps, vec![Some(1_000)]);
    assert_eq!(index_of(frames[0]), expected_index(40 * PACKET + 1_000));
    // the client does not wait for the answer to a change; the next test reads it
    assert!(dev.apply(&Command::Retune(7_030_000.0)).is_ok());

    // the recorder got every datagram, also the ones the helper refused
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(recorder.count(), tx.sent);
    dev.stop();
    drop(dev);
    let summary = helper.wait_log("closed:");
    for part in [
        "delivered 47",
        "other channels 401",
        "truncated 1",
        "oversize 1",
        "bad payload 1",
        "other source 1",
        "gaps 2",
    ] {
        assert!(summary.contains(part), "{part} not in: {summary}");
    }
}

/// The next reply of the helper, skipping data and markers.
fn next_reply(out: &mut ChildStdout) -> Reply {
    let mut buf = Vec::new();
    loop {
        if read_frame(out, &mut buf).unwrap() == FrameKind::Reply {
            return Reply::parse(std::str::from_utf8(&buf).unwrap()).unwrap();
        }
    }
}

#[test]
fn changes_are_refused_with_the_reason_and_a_silent_channel_is_an_error_at_open() {
    let Some(at) = endpoint(2) else { return };
    let (mut helper, mut out) = Helper::start(at);
    let mut stdin = helper.child.stdin.take().unwrap();
    let mut ask = |r: &Request| {
        stdin.write_all(r.to_line().as_bytes()).unwrap();
        stdin.flush().unwrap();
    };
    let open = Request::Open {
        device: format!("radiod:{}:{}", at.ip(), at.port()),
        center_hz: 7_020_000.0,
        sample_rate: RATE,
        format: None,
        gain_db: None,
        agc: None,
        antenna: None,
    };
    // nobody sends: the open fails after the server's wait
    ask(&open);
    let Reply::Error { message } = next_reply(&mut out) else {
        panic!("open without packets worked")
    };
    assert!(message.contains("did not start"), "{message}");
    helper.wait_log("no packets of the channel");

    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let sending = std::thread::spawn(move || {
        let mut tx = Sender::new(at);
        let mut r = 0;
        while !stop2.load(Ordering::Relaxed) {
            tx.rounds(r..r + 1, 0..0, 0);
            r += 1;
        }
    });
    ask(&open);
    assert!(matches!(next_reply(&mut out), Reply::Opened { .. }));
    for (center_hz, sample_rate, gain_db) in [
        (Some(7_030_000.0), None, None),
        (None, Some(96_000), None),
        (None, None, Some(10.0)),
    ] {
        ask(&Request::Set {
            center_hz,
            sample_rate,
            gain_db,
            agc: None,
            antenna: None,
        });
        let Reply::Error { message } = next_reply(&mut out) else {
            panic!("the change was accepted")
        };
        assert!(message.contains("radiod"), "{message}");
    }
    stop.store(true, Ordering::Relaxed);
    sending.join().unwrap();
}

#[test]
fn a_group_that_is_not_multicast_is_refused() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cw-sdr-radiod"))
        .args(["--group", "127.0.0.1"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a multicast group"));
}
