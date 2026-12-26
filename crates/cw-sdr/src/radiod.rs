//! One channel of `radiod` (ka9q-radio) as an [`IqDevice`] (FUNC1.3, SPEC §24a): RTP from a multicast group, read
//! beside the recorder that listens to the same port. The socket works only on Linux; elsewhere `start` refuses.
//!
//! A thread of its own empties the socket (the kernel buffer holds only about 70 ms of the nine channels) and never
//! waits for the consumer: what does not fit in its queue is reported as a gap. Receive only; nothing is sent.

use crate::rtp::ssrc_for_center;
use crate::{Command, DeviceError, DeviceInfo, Frame, IqDevice, Settings};
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// Lowest sample rate accepted (frames per second).
pub const MIN_RATE: u32 = 8_000;
/// Highest sample rate accepted: it bounds the memory of the queue (about 80 MB).
pub const MAX_RATE: u32 = 1_000_000;
/// Length of the queue between the socket and the device, in seconds of the channel.
pub const QUEUE_SECONDS: u32 = 10;
/// Why centre, rate, gain and antenna cannot be changed.
pub const NO_CHANGES: &str = "radiod sets the centre, the sample rate and the gain in its own configuration file; \
                              they cannot be changed from here (close and open the channel you want)";

/// How long `read` waits for frames before it reports a time-out.
const READ_WAIT: Duration = Duration::from_millis(100);

/// Where the channel comes from.
#[derive(Clone, Debug)]
pub struct RadiodConfig {
    /// Multicast group of the data.
    pub group: Ipv4Addr,
    /// UDP port.
    pub port: u16,
    /// Address of the interface on which the group is joined (`radiod` with `ttl = 0` stays on the loopback).
    pub interface: Ipv4Addr,
    /// The only source address whose packets are accepted.
    pub source: Ipv4Addr,
    /// SSRC of the channel; `None`: from the centre frequency ([`ssrc_for_center`]).
    pub ssrc: Option<u32>,
    /// Where diagnostic lines go.
    pub log: fn(&str),
}

impl Default for RadiodConfig {
    fn default() -> Self {
        RadiodConfig {
            group: Ipv4Addr::new(239, 28, 0, 2),
            port: 5004,
            interface: Ipv4Addr::LOCALHOST,
            source: Ipv4Addr::LOCALHOST,
            ssrc: None,
            log: |_| {},
        }
    }
}

/// Frames and gaps between the socket thread and the device, at most `capacity` frames.
// only the socket thread fills it, and there is none off Linux
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Queue {
    frames: VecDeque<Frame>,
    capacity: usize,
    /// Gaps: (number of the frame before which the gap is, missing frames). At most one per position.
    gaps: VecDeque<(u64, Option<u64>)>,
    pushed: u64,
    popped: u64,
    /// The socket thread ended with this error.
    failed: Option<String>,
}

/// What [`Queue::pop`] gives.
#[derive(Debug, PartialEq)]
enum Popped {
    Gap(Option<u64>),
    Frames(usize),
    Empty,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Queue {
    fn new(capacity: usize) -> Self {
        Queue {
            frames: VecDeque::with_capacity(capacity),
            capacity,
            gaps: VecDeque::new(),
            pushed: 0,
            popped: 0,
            failed: None,
        }
    }

    fn gap(&mut self, lost: Option<u64>) {
        match self.gaps.back_mut() {
            Some((at, n)) if *at == self.pushed => {
                *n = n.zip(lost).map(|(a, b)| a.saturating_add(b))
            }
            _ => self.gaps.push_back((self.pushed, lost)),
        }
    }

    /// The whole block, or (no room) a gap of its length.
    fn push(&mut self, block: &[Frame]) {
        if block.len() > self.capacity - self.frames.len() {
            self.gap(Some(block.len() as u64));
            return;
        }
        self.frames.extend(block.iter().copied());
        self.pushed += block.len() as u64;
    }

    fn pop(&mut self, out: &mut [Frame]) -> Popped {
        let mut limit = out.len();
        if let Some(&(at, lost)) = self.gaps.front() {
            if at <= self.popped {
                self.gaps.pop_front();
                return Popped::Gap(lost);
            }
            limit = limit.min(usize::try_from(at - self.popped).unwrap_or(usize::MAX));
        }
        let n = limit.min(self.frames.len());
        if n == 0 {
            return Popped::Empty;
        }
        for (slot, f) in out.iter_mut().zip(self.frames.drain(..n)) {
            *slot = f;
        }
        self.popped += n as u64;
        Popped::Frames(n)
    }
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    stop: AtomicBool,
}

impl Shared {
    /// A poisoned lock still holds a consistent queue (no operation on it can panic half way).
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|p| p.into_inner())
    }
}

struct Stream {
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

/// One `radiod` channel.
pub struct RadiodDevice {
    config: RadiodConfig,
    stream: Option<Stream>,
}

impl RadiodDevice {
    /// Checks the configuration; the socket is made by `start`. The group must be a multicast address.
    pub fn new(config: RadiodConfig) -> Result<Self, DeviceError> {
        if !config.group.is_multicast() {
            return Err(DeviceError::Refused(format!(
                "{} is not a multicast group",
                config.group
            )));
        }
        if config.port == 0 {
            return Err(DeviceError::Refused("port 0".to_string()));
        }
        Ok(RadiodDevice {
            config,
            stream: None,
        })
    }

    /// The label under which the helper lists this source.
    pub fn label(config: &RadiodConfig) -> String {
        format!("radiod:{}:{}", config.group, config.port)
    }
}

impl IqDevice for RadiodDevice {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: format!(
                "radiod channel, group {} port {} (SSRC {})",
                self.config.group,
                self.config.port,
                self.config
                    .ssrc
                    .map_or("from the centre".to_string(), |s| s.to_string())
            ),
            sample_rates: Vec::new(),
            center_range_hz: (0.0, crate::proto::MAX_CENTER_HZ),
        }
    }

    fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError> {
        self.stop();
        let rate = settings.sample_rate;
        if !(MIN_RATE..=MAX_RATE).contains(&rate) {
            return Err(DeviceError::Refused(format!(
                "sample rate {rate} Hz is not between {MIN_RATE} and {MAX_RATE}"
            )));
        }
        if !(settings.center_hz.is_finite() && settings.center_hz >= 0.0) {
            return Err(DeviceError::Refused(format!(
                "centre frequency {}",
                settings.center_hz
            )));
        }
        let ssrc = self
            .config
            .ssrc
            .unwrap_or_else(|| ssrc_for_center(settings.center_hz));
        if settings.gain_db.is_some() || settings.agc || settings.antenna.is_some() {
            (self.config.log)(
                "gain, AGC and antenna are ignored: radiod sets them in its own file",
            );
        }
        // what is really in force
        let actual = Settings {
            gain_db: None,
            agc: false,
            antenna: None,
            ..settings.clone()
        };
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::new(rate as usize * QUEUE_SECONDS as usize)),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let join = spawn_reader(&self.config, ssrc, rate, shared.clone())?;
        self.stream = Some(Stream {
            shared,
            join: Some(join),
        });
        Ok(actual)
    }

    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let Some(stream) = self.stream.as_ref() else {
            return Err(DeviceError::Other("the stream is not open".to_string()));
        };
        let mut q = stream.shared.lock();
        let mut waited = false;
        loop {
            match q.pop(out) {
                Popped::Gap(lost) => return Err(DeviceError::Overflow { lost }),
                Popped::Frames(n) => return Ok(n),
                Popped::Empty => {}
            }
            if let Some(e) = &q.failed {
                return Err(DeviceError::Other(e.clone()));
            }
            if waited {
                return Err(DeviceError::Timeout);
            }
            waited = true;
            q = stream
                .shared
                .ready
                .wait_timeout_while(q, READ_WAIT, |q| {
                    q.frames.is_empty() && q.gaps.is_empty() && q.failed.is_none()
                })
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    fn apply(&mut self, _command: &Command) -> Result<Settings, DeviceError> {
        if self.stream.is_none() {
            return Err(DeviceError::Other("the stream is not open".to_string()));
        }
        Err(DeviceError::Refused(NO_CHANGES.to_string()))
    }

    fn stop(&mut self) {
        if let Some(mut s) = self.stream.take() {
            s.shared.stop.store(true, Ordering::Relaxed);
            if let Some(j) = s.join.take() {
                let _ = j.join();
            }
        }
    }
}

impl Drop for RadiodDevice {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(target_os = "linux"))]
fn spawn_reader(
    _config: &RadiodConfig,
    _ssrc: u32,
    _rate: u32,
    _shared: Arc<Shared>,
) -> Result<JoinHandle<()>, DeviceError> {
    Err(DeviceError::Unsupported(
        "reading radiod's multicast works only on Linux".to_string(),
    ))
}

#[cfg(target_os = "linux")]
use linux::spawn_reader;

#[cfg(target_os = "linux")]
mod linux {
    use super::{RadiodConfig, Shared};
    use crate::rtp::{Depacketizer, RtpStats, MAX_PACKET};
    use crate::DeviceError;
    use rustix::net::{bind, socket_with, sockopt, AddressFamily, SocketFlags, SocketType};
    use std::io::ErrorKind;
    use std::net::{IpAddr, SocketAddrV4, UdpSocket};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    /// Receive buffer asked for; the kernel caps it at `net.core.rmem_max` (and reports twice the value it took).
    const RECEIVE_BUFFER: usize = 4 << 20;
    /// How often the thread looks at the stop flag when nothing arrives.
    const POLL: Duration = Duration::from_millis(100);
    /// Silence of the channel after which a line is logged.
    const QUIET: Duration = Duration::from_secs(3);

    fn open_socket(config: &RadiodConfig) -> std::io::Result<(UdpSocket, usize)> {
        let fd = socket_with(
            AddressFamily::INET,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC,
            None,
        )?;
        // before bind: the recorder already holds the port, and both must get every packet
        sockopt::set_socket_reuseaddr(&fd, true)?;
        sockopt::set_socket_reuseport(&fd, true)?;
        bind(&fd, &SocketAddrV4::new(config.group, config.port))?;
        sockopt::set_ip_add_membership(&fd, &config.group, &config.interface)?;
        // a smaller buffer than asked for is not an error
        let _ = sockopt::set_socket_recv_buffer_size(&fd, RECEIVE_BUFFER);
        let got = sockopt::socket_recv_buffer_size(&fd)?;
        let socket = UdpSocket::from(fd);
        socket.set_read_timeout(Some(POLL))?;
        Ok((socket, got))
    }

    pub(super) fn spawn_reader(
        config: &RadiodConfig,
        ssrc: u32,
        rate: u32,
        shared: Arc<Shared>,
    ) -> Result<JoinHandle<()>, DeviceError> {
        let (socket, buffer) = open_socket(config).map_err(|e| {
            DeviceError::Other(format!(
                "cannot join {} port {} on the interface {}: {e}",
                config.group, config.port, config.interface
            ))
        })?;
        let log = config.log;
        log(&format!(
            "listening on {} port {} (interface {}, source {}), SSRC {ssrc}, {rate} frames/s, receive buffer {buffer} bytes",
            config.group, config.port, config.interface, config.source
        ));
        let source = IpAddr::V4(config.source);
        std::thread::Builder::new()
            .name("radiod-socket".to_string())
            .spawn(move || {
                read_socket(&socket, source, Depacketizer::new(ssrc, rate), &shared, log)
            })
            .map_err(|e| DeviceError::Other(format!("cannot start the socket thread: {e}")))
    }

    fn summary(s: &RtpStats, foreign: u64) -> String {
        format!(
            "packets {} delivered {} other channels {} dropped {} truncated {} oversize {} bad header {} bad payload {} \
             other source {foreign}; gaps {} ({} frames) resyncs {}",
            s.packets,
            s.delivered,
            s.other,
            s.dropped,
            s.truncated,
            s.oversize,
            s.bad_header,
            s.bad_payload,
            s.gaps,
            s.lost_frames,
            s.resyncs
        )
    }

    fn read_socket(
        socket: &UdpSocket,
        source: IpAddr,
        mut rtp: Depacketizer,
        shared: &Shared,
        log: fn(&str),
    ) {
        // one byte more than the largest packet, so that a longer (cut) datagram is seen as too long
        let mut buf = vec![0u8; MAX_PACKET + 1];
        let mut foreign = 0u64;
        let mut last = Instant::now();
        let mut quiet = false;
        while !shared.stop.load(Ordering::Relaxed) {
            match socket.recv_from(&mut buf) {
                Ok((n, from)) if from.ip() == source => {
                    if let Some(block) = rtp.push(&buf[..n.min(buf.len())]) {
                        let mut q = shared.lock();
                        if let Some(lost) = block.gap {
                            q.gap(lost);
                        }
                        q.push(block.frames);
                        drop(q);
                        shared.ready.notify_one();
                        last = Instant::now();
                        if quiet {
                            quiet = false;
                            log("packets of the channel are back");
                        }
                    }
                }
                Ok(_) => foreign += 1,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(e) => {
                    shared.lock().failed = Some(format!("socket: {e}"));
                    shared.ready.notify_one();
                    break;
                }
            }
            if !quiet && last.elapsed() >= QUIET {
                quiet = true;
                log(&format!(
                    "no packets of the channel for {} s: {}",
                    QUIET.as_secs(),
                    summary(&rtp.stats(), foreign)
                ));
            }
        }
        log(&format!("closed: {}", summary(&rtp.stats(), foreign)));
    }
}

#[cfg(test)]
mod tests {
    // a failed unwrap or panic is a failed test
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn settings(rate: u32) -> Settings {
        Settings {
            center_hz: 7_020_000.0,
            sample_rate: rate,
            gain_db: None,
            agc: false,
            antenna: None,
        }
    }

    #[test]
    fn the_queue_keeps_order_and_reports_overflow_as_a_gap() {
        let mut q = Queue::new(5);
        let mut out = [(0.0, 0.0); 8];
        assert_eq!(q.pop(&mut out), Popped::Empty);
        q.push(&[(1.0, 0.0), (2.0, 0.0)]);
        q.gap(Some(7));
        q.push(&[(3.0, 0.0), (4.0, 0.0)]);
        q.push(&[(5.0, 0.0), (6.0, 0.0)]); // does not fit
        q.push(&[(7.0, 0.0), (8.0, 0.0)]); // nor this: one gap of 4
        assert_eq!(q.pop(&mut out), Popped::Frames(2));
        assert_eq!(out[1].0, 2.0);
        assert_eq!(q.pop(&mut out), Popped::Gap(Some(7)));
        assert_eq!(q.pop(&mut out), Popped::Frames(2));
        assert_eq!(out[0].0, 3.0);
        assert_eq!(q.pop(&mut out), Popped::Gap(Some(4)));
        assert_eq!(q.pop(&mut out), Popped::Empty);
        // an unknown length swallows a known one
        q.gap(Some(3));
        q.gap(None);
        q.gap(Some(2));
        assert_eq!(q.pop(&mut out), Popped::Gap(None));
        assert_eq!(q.pop(&mut out), Popped::Empty);
    }

    #[test]
    fn the_group_and_the_settings_are_checked() {
        let cfg = RadiodConfig {
            group: Ipv4Addr::new(127, 0, 0, 1),
            ..RadiodConfig::default()
        };
        assert!(RadiodDevice::new(cfg).is_err());
        let cfg = RadiodConfig {
            port: 0,
            ..RadiodConfig::default()
        };
        assert!(RadiodDevice::new(cfg).is_err());
        let mut d = RadiodDevice::new(RadiodConfig::default()).unwrap();
        for rate in [0, MIN_RATE - 1, MAX_RATE + 1] {
            assert!(
                matches!(d.start(&settings(rate)), Err(DeviceError::Refused(_))),
                "{rate}"
            );
        }
        let mut s = settings(48_000);
        s.center_hz = f64::NAN;
        assert!(matches!(d.start(&s), Err(DeviceError::Refused(_))));
        let mut out = [(0.0, 0.0); 4];
        assert!(d.read(&mut out).is_err());
        assert!(d.apply(&Command::Retune(1.0)).is_err());
        d.stop();
    }

    #[test]
    fn label_and_description_name_the_group() {
        let cfg = RadiodConfig::default();
        assert_eq!(RadiodDevice::label(&cfg), "radiod:239.28.0.2:5004");
        let d = RadiodDevice::new(cfg).unwrap();
        assert!(d.describe().name.contains("239.28.0.2"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn start_is_refused_off_linux() {
        let mut d = RadiodDevice::new(RadiodConfig::default()).unwrap();
        assert!(matches!(
            d.start(&settings(48_000)),
            Err(DeviceError::Unsupported(_))
        ));
    }
}
