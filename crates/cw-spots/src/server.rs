//! A local telnet server for spots (M41, T41.4a): a logger connects to it like to a DX-cluster
//! node and receives the lines of [`crate::format_spot`]. Not for wasm.
//!
//! Everything about the server is bounded: at most [`ServerConfig::max_clients`] clients, a line
//! queue per client, a spots-per-minute limit (a line above it waits, at most [`WAITING_LINES`] of
//! them, see [`Outbox`]), limits on what a client may send (it is read through
//! [`Login`], so nothing it says is echoed, stored or acted on). One thread does all socket work
//! with non-blocking sockets in steps of [`ServerConfig::step`]; the sender ([`SpotServer::publish`])
//! never waits (a full channel drops the spot and counts it), and a client that does not take its
//! lines is disconnected, never waited for. The socket is on `127.0.0.1` only.

use crate::login::{Action, Login, PROMPT};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default port: the one N1MM and Win-Test document for a local skimmer.
pub const DEFAULT_PORT: u16 = 7300;
/// Longest line [`SpotServer::publish`] accepts, bytes (a spot line is under 100).
pub const MAX_PUBLISH_LINE: usize = 160;
/// Spots waiting for the server thread; the thread also takes at most this many in one step, so a
/// sender without a pause cannot hold it.
const CHANNEL_LINES: usize = 1024;
/// Spot lines that wait in the server thread for room in the minute or in the step; when there are
/// more, the oldest go and are counted in [`ServerStats::dropped_queue`].
pub const WAITING_LINES: usize = 1024;
/// What a client that arrives when the server is full gets.
const FULL: &[u8] = b"Too many connections.\r\n";
/// A client may send at most this many lines per second ...
const MAX_LINES_PER_S: u32 = 20;
/// ... and this many bytes per [`BYTES_WINDOW`].
const MAX_BYTES_PER_WINDOW: usize = 4096;
const BYTES_WINDOW: Duration = Duration::from_secs(10);
/// Bytes read from one client in one step.
const READ_CHUNK: usize = 512;

/// Settings of [`SpotServer::start`] (the defaults are the product's).
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// TCP port on `127.0.0.1` (0: any free port, for tests).
    pub port: u16,
    /// Clients at once; the next one gets one line and is closed.
    pub max_clients: usize,
    /// Spots passed to the clients per minute (a sliding minute); a line above it waits.
    pub spots_per_minute: u32,
    /// Lines waiting for one client; a full queue disconnects the client.
    pub client_queue_lines: usize,
    /// A client that takes no byte for this long while lines wait is disconnected.
    pub stall_timeout: Duration,
    /// An empty line is sent to a logged-in client after this much silence (loggers disconnect on
    /// silence; the period is provisional until T41.5).
    pub keepalive: Duration,
    /// A client that has not logged in this long after connecting is disconnected (it would hold one of the places for ever).
    pub login_timeout: Duration,
    /// Length of one step of the server thread.
    pub step: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            max_clients: 4,
            spots_per_minute: 300,
            client_queue_lines: 64,
            stall_timeout: Duration::from_secs(2),
            keepalive: Duration::from_secs(60),
            login_timeout: Duration::from_secs(30),
            step: Duration::from_millis(50),
        }
    }
}

/// Why the server did not start.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// The port could not be bound (in use, or not allowed).
    #[error("cannot listen on 127.0.0.1:{port}: {source}")]
    Bind {
        /// The port asked for.
        port: u16,
        /// The system error.
        source: std::io::Error,
    },
    /// The thread could not be started.
    #[error("cannot start the server thread: {0}")]
    Thread(std::io::Error),
}

/// Counters of a running server (all since the start).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// Clients connected now.
    pub clients: usize,
    /// ... of which logged in.
    pub logged_in: usize,
    /// Spot lines handed to clients (a line to two clients counts twice).
    pub sent: u64,
    /// Spots dropped because the channel to the server thread was full, or because more than
    /// [`WAITING_LINES`] were waiting in it (the oldest go).
    pub dropped_queue: u64,
    /// Spots refused by [`SpotServer::publish`] (not printable ASCII, too long).
    pub dropped_invalid: u64,
    /// Clients refused because the server was full.
    pub rejected: u64,
    /// Clients disconnected for not taking their lines.
    pub dropped_slow: u64,
    /// Clients disconnected for sending too much, or for failed logins.
    pub dropped_abusive: u64,
}

#[derive(Default)]
struct Shared {
    clients: AtomicUsize,
    logged_in: AtomicUsize,
    sent: AtomicU64,
    dropped_queue: AtomicU64,
    dropped_invalid: AtomicU64,
    rejected: AtomicU64,
    dropped_slow: AtomicU64,
    dropped_abusive: AtomicU64,
    stop: AtomicBool,
}

/// A running server.
pub struct SpotServer {
    port: u16,
    tx: SyncSender<Vec<u8>>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SpotServer {
    /// Binds `127.0.0.1:port` and starts the server thread. A port in use is an error, not a panic.
    pub fn start(cfg: ServerConfig) -> Result<Self, ServerError> {
        let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, cfg.port));
        let listener = TcpListener::bind(addr).map_err(|source| ServerError::Bind {
            port: cfg.port,
            source,
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|source| ServerError::Bind {
                port: cfg.port,
                source,
            })?;
        let port = listener.local_addr().map_or(cfg.port, |a| a.port());
        let (tx, rx) = sync_channel(CHANNEL_LINES);
        let shared = Arc::new(Shared::default());
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("cw-spots-server".into())
            .spawn(move || run(listener, rx, cfg, sh))
            .map_err(ServerError::Thread)?;
        Ok(Self {
            port,
            tx,
            shared,
            thread: Some(thread),
        })
    }

    /// The port the server listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Hands one spot line (as [`crate::format_spot`] made it: printable ASCII ending in `\r\n`) to
    /// the server. Never waits. `false` when the line was refused or dropped (counted in
    /// [`ServerStats`]).
    pub fn publish(&self, line: &str) -> bool {
        let b = line.as_bytes();
        let ok = b.len() <= MAX_PUBLISH_LINE
            && b.ends_with(b"\r\n")
            && b[..b.len() - 2].iter().all(|c| (0x20..0x7f).contains(c));
        if !ok {
            self.shared.dropped_invalid.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        match self.tx.try_send(b.to_vec()) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.shared.dropped_queue.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// A snapshot of the counters.
    pub fn stats(&self) -> ServerStats {
        let s = &self.shared;
        ServerStats {
            clients: s.clients.load(Ordering::Relaxed),
            logged_in: s.logged_in.load(Ordering::Relaxed),
            sent: s.sent.load(Ordering::Relaxed),
            dropped_queue: s.dropped_queue.load(Ordering::Relaxed),
            dropped_invalid: s.dropped_invalid.load(Ordering::Relaxed),
            rejected: s.rejected.load(Ordering::Relaxed),
            dropped_slow: s.dropped_slow.load(Ordering::Relaxed),
            dropped_abusive: s.dropped_abusive.load(Ordering::Relaxed),
        }
    }

    /// Stops the thread and closes the socket and all clients (the port is free again on return).
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for SpotServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The spot lines that wait to go to the clients, in their order. It has no socket and no clock of
/// its own: the caller says what time it is.
struct Outbox {
    waiting: VecDeque<Vec<u8>>,
    /// When each line of the last minute went out.
    sent_at: VecDeque<Instant>,
    per_minute: usize,
    /// Lines of one step: half of the queue of a client, so that a burst never fills the queue of a
    /// client that takes its lines.
    per_step: usize,
}

impl Outbox {
    fn new(cfg: &ServerConfig) -> Self {
        Self {
            waiting: VecDeque::new(),
            sent_at: VecDeque::new(),
            per_minute: cfg.spots_per_minute as usize,
            per_step: (cfg.client_queue_lines / 2).max(1),
        }
    }

    /// Takes a line in. `false` when the oldest waiting line had to go to make room.
    fn push(&mut self, line: Vec<u8>) -> bool {
        let room = self.waiting.len() < WAITING_LINES;
        if !room {
            self.waiting.pop_front();
        }
        self.waiting.push_back(line);
        room
    }

    /// The lines that go out in the step at `now`.
    fn take(&mut self, now: Instant) -> Vec<Vec<u8>> {
        while self
            .sent_at
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            self.sent_at.pop_front();
        }
        let n = self
            .per_minute
            .saturating_sub(self.sent_at.len())
            .min(self.per_step)
            .min(self.waiting.len());
        self.sent_at.extend(std::iter::repeat_n(now, n));
        self.waiting.drain(..n).collect()
    }

    /// Throws the waiting lines away (nobody is there to take them); they count neither as dropped
    /// nor against the minute.
    fn clear(&mut self) {
        self.waiting.clear();
    }
}

struct Client<S> {
    stream: S,
    login: Login,
    logged_in: bool,
    out: VecDeque<Vec<u8>>,
    offset: usize,
    connected_at: Instant,
    last_progress: Instant,
    last_send: Instant,
    line_window: (Instant, u32),
    byte_window: (Instant, usize),
}

#[derive(Debug, PartialEq, Eq)]
enum Fate {
    Keep,
    Closed,
    Slow,
    Abusive,
}

fn run(listener: TcpListener, rx: Receiver<Vec<u8>>, cfg: ServerConfig, sh: Arc<Shared>) {
    let mut clients: Vec<Client<TcpStream>> = Vec::new();
    let mut outbox = Outbox::new(&cfg);
    while !sh.stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        // new clients
        while let Ok((mut stream, _)) = listener.accept() {
            if clients.len() >= cfg.max_clients {
                let _ = stream.set_nonblocking(true);
                let _ = stream.write(FULL);
                sh.rejected.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let _ = stream.set_nodelay(true);
            let mut out = VecDeque::new();
            out.push_back(PROMPT.as_bytes().to_vec());
            clients.push(Client {
                stream,
                login: Login::new(),
                logged_in: false,
                out,
                offset: 0,
                connected_at: now,
                last_progress: now,
                last_send: now,
                line_window: (now, 0),
                byte_window: (now, 0),
            });
        }
        // spots: into the waiting lines, then what the minute and the step have room for goes to
        // every logged-in client's queue
        for line in rx.try_iter().take(CHANNEL_LINES) {
            if !outbox.push(line) {
                sh.dropped_queue.fetch_add(1, Ordering::Relaxed);
            }
        }
        if !clients.iter().any(|c| c.logged_in) {
            outbox.clear();
        }
        for line in outbox.take(now) {
            for c in clients.iter_mut().filter(|c| c.logged_in) {
                if c.out.len() >= cfg.client_queue_lines {
                    c.out.clear();
                    c.out.push_back(Vec::new()); // marks the client as slow below
                } else {
                    c.out.push_back(line.clone());
                    sh.sent.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        // each client: read, write, limits
        let mut keep: Vec<Client<TcpStream>> = Vec::with_capacity(clients.len());
        for mut c in clients.drain(..) {
            let overflowed = c.out.front().is_some_and(|l| l.is_empty());
            let fate = if overflowed {
                Fate::Slow
            } else {
                step_client(&mut c, &cfg, now)
            };
            match fate {
                Fate::Keep => keep.push(c),
                Fate::Closed => {}
                Fate::Slow => {
                    sh.dropped_slow.fetch_add(1, Ordering::Relaxed);
                }
                Fate::Abusive => {
                    sh.dropped_abusive.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        clients = keep;
        sh.clients.store(clients.len(), Ordering::Relaxed);
        sh.logged_in.store(
            clients.iter().filter(|c| c.logged_in).count(),
            Ordering::Relaxed,
        );
        std::thread::sleep(cfg.step);
    }
    sh.clients.store(0, Ordering::Relaxed);
    sh.logged_in.store(0, Ordering::Relaxed);
}

fn step_client<S: Read + Write>(c: &mut Client<S>, cfg: &ServerConfig, now: Instant) -> Fate {
    // read what the client sent: bounded, and handed to the login automaton
    let mut buf = [0u8; READ_CHUNK];
    match c.stream.read(&mut buf) {
        Ok(0) => return Fate::Closed,
        Ok(n) => {
            if now.duration_since(c.byte_window.0) > BYTES_WINDOW {
                c.byte_window = (now, 0);
            }
            c.byte_window.1 += n;
            if c.byte_window.1 > MAX_BYTES_PER_WINDOW {
                return Fate::Abusive;
            }
            for a in c.login.feed(&buf[..n]) {
                match a {
                    Action::Send(t) => c.out.push_back(t.as_bytes().to_vec()),
                    Action::LoggedIn(_) => c.logged_in = true,
                    Action::Command => {
                        if now.duration_since(c.line_window.0) > Duration::from_secs(1) {
                            c.line_window = (now, 0);
                        }
                        c.line_window.1 += 1;
                        if c.line_window.1 > MAX_LINES_PER_S {
                            return Fate::Abusive;
                        }
                    }
                    Action::Disconnect(_) => {
                        // the door line is best effort; the client is gone either way
                        let _ = c.stream.write(b"Too many failed logins.\r\n");
                        return Fate::Abusive;
                    }
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {}
        Err(_) => return Fate::Closed,
    }
    if c.logged_in && c.out.is_empty() && now.duration_since(c.last_send) > cfg.keepalive {
        c.out.push_back(b"\r\n".to_vec());
        c.last_send = now;
    }
    if !c.logged_in && now.duration_since(c.connected_at) > cfg.login_timeout {
        return Fate::Slow;
    }
    // write what is queued, never waiting
    while let Some(front) = c.out.front() {
        match c.stream.write(&front[c.offset..]) {
            Ok(0) => break,
            Ok(n) => {
                c.last_progress = now;
                c.last_send = now;
                c.offset += n;
                if c.offset >= front.len() {
                    c.out.pop_front();
                    c.offset = 0;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {
                break
            }
            Err(_) => return Fate::Closed,
        }
    }
    if c.out.is_empty() {
        c.last_progress = now;
    } else if now.duration_since(c.last_progress) > cfg.stall_timeout {
        return Fate::Slow;
    }
    Fate::Keep
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream that takes `room` bytes and then reports `WouldBlock` (a client that does not read),
    /// and delivers `incoming` once.
    struct Stalled {
        room: usize,
        incoming: Vec<u8>,
        written: Vec<u8>,
    }

    impl Read for Stalled {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.incoming.is_empty() {
                return Err(ErrorKind::WouldBlock.into());
            }
            let n = self.incoming.len().min(buf.len());
            buf[..n].copy_from_slice(&self.incoming[..n]);
            self.incoming.drain(..n);
            Ok(n)
        }
    }

    impl Write for Stalled {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.room == 0 {
                return Err(ErrorKind::WouldBlock.into());
            }
            let n = buf.len().min(self.room);
            self.room -= n;
            self.written.extend_from_slice(&buf[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn client(room: usize, incoming: &[u8], now: Instant) -> Client<Stalled> {
        let mut out = VecDeque::new();
        out.push_back(b"line one\r\n".to_vec());
        Client {
            stream: Stalled {
                room,
                incoming: incoming.to_vec(),
                written: Vec::new(),
            },
            login: Login::new(),
            logged_in: false,
            out,
            offset: 0,
            connected_at: now,
            last_progress: now,
            last_send: now,
            line_window: (now, 0),
            byte_window: (now, 0),
        }
    }

    fn outbox(per_minute: u32, client_queue_lines: usize) -> Outbox {
        Outbox::new(&ServerConfig {
            spots_per_minute: per_minute,
            client_queue_lines,
            ..ServerConfig::default()
        })
    }

    fn numbered(n: usize) -> Vec<u8> {
        format!("{n}\r\n").into_bytes()
    }

    #[test]
    fn lines_above_the_minute_wait_and_go_out_in_order_when_it_has_room() {
        let mut o = outbox(5, 64);
        for n in 0..12 {
            assert!(o.push(numbered(n)), "none has to go");
        }
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(o.take(at(0)), (0..5).map(numbered).collect::<Vec<_>>());
        for s in [1, 30, 60] {
            assert!(o.take(at(s)).is_empty(), "no room at {s} s");
        }
        assert_eq!(o.take(at(61)), (5..10).map(numbered).collect::<Vec<_>>());
        assert!(o.take(at(100)).is_empty());
        assert_eq!(o.take(at(122)), (10..12).map(numbered).collect::<Vec<_>>());
        assert!(o.waiting.is_empty());
    }

    #[test]
    fn a_step_gives_at_most_half_of_the_queue_of_a_client() {
        let mut o = outbox(1000, 8);
        for n in 0..10 {
            o.push(numbered(n));
        }
        let t0 = Instant::now();
        assert_eq!(o.take(t0).len(), 4);
        assert_eq!(o.take(t0).len(), 4);
        assert_eq!(o.take(t0).len(), 2);
        // a queue of one line still lets one through
        let mut o = outbox(1000, 1);
        o.push(numbered(0));
        o.push(numbered(1));
        assert_eq!(o.take(t0), [numbered(0)]);
    }

    #[test]
    fn the_line_after_the_last_waiting_place_pushes_the_oldest_out() {
        let mut o = outbox(10_000, 4096);
        for n in 0..WAITING_LINES {
            assert!(o.push(numbered(n)));
        }
        assert!(!o.push(numbered(WAITING_LINES)), "line 1025 pushes one out");
        let got = o.take(Instant::now());
        assert_eq!(got.len(), WAITING_LINES);
        assert_eq!(got.first(), Some(&numbered(1)));
        assert_eq!(got.last(), Some(&numbered(WAITING_LINES)));
    }

    #[test]
    fn lines_that_nobody_takes_are_thrown_away_and_leave_the_minute_empty() {
        let mut o = outbox(5, 64);
        for n in 0..12 {
            o.push(numbered(n));
        }
        o.clear();
        let t0 = Instant::now();
        assert!(o.take(t0).is_empty());
        for n in 20..27 {
            o.push(numbered(n));
        }
        assert_eq!(o.take(t0), (20..25).map(numbered).collect::<Vec<_>>());
    }

    #[test]
    fn a_client_that_takes_nothing_is_slow_only_after_the_stall_timeout() {
        let cfg = ServerConfig::default();
        let t0 = Instant::now();
        let mut c = client(0, b"", t0);
        assert_eq!(
            step_client(&mut c, &cfg, t0 + Duration::from_millis(1900)),
            Fate::Keep
        );
        assert_eq!(
            step_client(&mut c, &cfg, t0 + Duration::from_millis(2100)),
            Fate::Slow
        );
    }

    #[test]
    fn a_client_that_takes_some_bytes_keeps_its_place_and_gets_the_rest_later() {
        let cfg = ServerConfig::default();
        let t0 = Instant::now();
        let mut c = client(4, b"", t0);
        assert_eq!(
            step_client(&mut c, &cfg, t0 + Duration::from_millis(1900)),
            Fate::Keep
        );
        assert_eq!(c.stream.written, b"line");
        // progress at 1.9 s restarts the clock
        assert_eq!(
            step_client(&mut c, &cfg, t0 + Duration::from_millis(3000)),
            Fate::Keep
        );
        c.stream.room = 100;
        assert_eq!(
            step_client(&mut c, &cfg, t0 + Duration::from_millis(3100)),
            Fate::Keep
        );
        assert_eq!(c.stream.written, b"line one\r\n");
        assert!(c.out.is_empty());
    }

    #[test]
    fn a_closed_client_and_a_failing_stream_end_the_connection() {
        struct Closed;
        impl Read for Closed {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let t0 = Instant::now();
        let mut c = client(0, b"", t0);
        let mut d = Client {
            stream: Closed,
            login: Login::new(),
            logged_in: false,
            out: std::mem::take(&mut c.out),
            offset: 0,
            connected_at: t0,
            last_progress: t0,
            last_send: t0,
            line_window: (t0, 0),
            byte_window: (t0, 0),
        };
        assert_eq!(
            step_client(&mut d, &ServerConfig::default(), t0),
            Fate::Closed
        );
    }

    #[test]
    fn what_a_client_sends_is_limited_per_second_and_per_window() {
        let cfg = ServerConfig::default();
        let t0 = Instant::now();
        let mut c = client(1000, b"W1AW\r\n", t0);
        assert_eq!(step_client(&mut c, &cfg, t0), Fate::Keep);
        assert!(c.logged_in);
        c.stream.incoming = "x\r\n".repeat(21).into_bytes();
        // 21 lines in one second: one too many (reads come in chunks of READ_CHUNK bytes)
        let mut fate = Fate::Keep;
        for _ in 0..4 {
            fate = step_client(&mut c, &cfg, t0);
            if fate != Fate::Keep {
                break;
            }
        }
        assert_eq!(fate, Fate::Abusive);
    }
}
