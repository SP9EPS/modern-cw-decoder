//! A TNC port that never makes the caller wait (T12.6, SPEC §14).
//!
//! Opening a serial port (and writing to a full one) blocks while the other side of a virtual pair
//! (N1MM on COM15 for our COM16) is not open. The window thread and the engine callbacks must not
//! wait for that, so [`TncLink`] formats the text in the caller's thread (no I/O) and hands the
//! bytes to a helper thread through a queue of bounded length. The helper opens and writes the port.
//!
//! * Open and write have a time limit ([`TncTiming`]); past it the link reports
//!   [`TncNotice::NotAnswering`] once per outage. A write that stays blocked is given up: the helper
//!   thread is abandoned (what is still queued for it is discarded and counted, never sent late) and
//!   the open is tried again every [`TncTiming::retry`]. The chunk being written when the thread was
//!   given up may still reach the port when the other side unblocks it (it was already in the
//!   driver's call). An open that stays blocked cannot be
//!   interrupted and is waited for (no retry while the call is blocked; it ends when the other side
//!   appears or the program ends).
//! * Bytes that do not fit in the queue, or come while the port is not open, are dropped and counted
//!   ([`TncLink::dropped_bytes`]): the caller is never blocked. Text that comes while the first open
//!   is still within its time limit is kept and sent when the port opens (a start of the program, a
//!   file decoded in the first frame); text from a time when the other side was already reported as
//!   not answering is not sent late. After a drop, an abandoned thread or a failed write (anything
//!   that was in flight or in the queue, or a line left unended), the next text starts with CRLF, so
//!   N1MM does not glue two lines; it is one CRLF and never a blank line (a chunk that begins with
//!   CRLF gets none).
//! * A loss in the middle of a word (a dropped chunk, a discarded queue) cuts that word: its rest is
//!   not sent (at most [`SKIP_WORD_MAX`] bytes), so N1MM never reads a fragment such as `52AB` for
//!   `S52AB`; sending goes on at the next word or line, which starts on a clean line.
//! * After an open or write error the link tries again every [`TncTiming::retry`] by itself, so text
//!   starts flowing when the other side appears; [`TncNotice::Recovered`] tells that it did.
//! * Closing and changing the port never wait: the helper thread is given up. [`TncLink::close`]
//!   discards the queue behind a write that hangs for more than 100 ms (the window); the batch close
//!   [`TncLink::close_and_wait`] keeps it and waits up to its time limit (a slow serial port). Rust cannot interrupt a
//!   blocked system call (no `unsafe`, no `CancelIoEx`), so a thread blocked in open or write stays
//!   until the other side appears or the program ends, **and it keeps the port open** (a `File`).
//!   A COM port on Windows is exclusive, so a new link to the same port cannot open it meanwhile.
//!   The link knows its abandoned threads (a list of the process) and, instead of opening again and
//!   getting "access denied" (which looks like another program), waits and reports
//!   [`TncNotice::PreviousStillOpen`]. Access denied for any other reason stays an
//!   [`TncNotice::OpenFailed`] with the system's text.
//!
//! The bytes are the ones `write_event`, `write_tick` and `finish_line` of [`crate::text_sink`] give.

use crate::engine::EngineEvent;
use crate::text_sink::{
    finish_line, open_tnc_port, tnc_port_path, write_event, write_tick, AsciiLineSink,
};
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Waits up to `timeout` until no thread given up by a link of this program holds the port `name`
/// any more (it has written what was queued and ended). Returns whether that happened. For the end of
/// a program and for tests; the window never waits.
pub fn wait_port_released(name: &str, timeout: Duration) -> bool {
    let key = port_key(name);
    let t0 = Instant::now();
    while abandoned_alive(&key) {
        if t0.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// A write blocked this long (ms) when the link is closed by [`TncLink::close`] (the window) is taken
/// for a stalled one: the queue behind it is discarded (a local write takes microseconds). The batch
/// close [`TncLink::close_and_wait`] does not use it: a slow but working port (9600 or 1200 baud) must
/// get its whole queue within the time limit (SPEC section 14).
const STALL_HINT_MS: u64 = 100;

/// The most bytes of one word skipped after a loss in the middle of it (a callsign or an exchange
/// element is shorter); a stream with no word end resumes after this many bytes.
const SKIP_WORD_MAX: usize = 24;

/// Number of chunks the queue holds. A chunk is the bytes of one event (a few characters), so
/// 256 chunks are minutes of text; a full queue means the port has stopped taking bytes.
pub const TNC_QUEUE_LEN: usize = 256;

/// Limits of time of a [`TncLink`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TncTiming {
    /// Opening that lasts longer is reported as "not answering". 2 s: a local port opens in
    /// milliseconds; a longer wait means the other side of the pair is missing.
    pub open: Duration,
    /// A write that lasts longer is reported the same way (the driver buffer is full).
    pub write: Duration,
    /// Pause before the next open after an error. 3 s: quick enough that text starts soon after
    /// N1MM is opened, rare enough not to load the system.
    pub retry: Duration,
}

impl Default for TncTiming {
    fn default() -> Self {
        TncTiming {
            open: Duration::from_secs(2),
            write: Duration::from_secs(2),
            retry: Duration::from_secs(3),
        }
    }
}

/// What a [`TncLink`] tells the caller (once per outage, not at every retry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TncNotice {
    /// The port could not be opened (not found, in use, not a serial device); the system's text.
    OpenFailed(String),
    /// Writing failed; the system's text.
    WriteFailed(String),
    /// The port does not answer within the time limit: the other side is probably not open.
    NotAnswering,
    /// An earlier connection of this program to the same port is still blocked in a system call
    /// and holds the port; the new one waits for it (the other side, N1MM, must answer).
    PreviousStillOpen,
    /// The port answers again after a notice (not an error: for a "port is open again" line and to
    /// clear the earlier message).
    Recovered,
}

/// What the helper thread says.
enum Report {
    Opened,
    OpenFailed(String),
    WriteFailed(String),
}

/// State shared with the helper thread.
struct Shared {
    epoch: Instant,
    /// 0 = no write in progress, else 1 + milliseconds since `epoch` at which the write began.
    busy_since: AtomicU64,
    /// The helper thread has not ended yet (it holds the port while it runs).
    running: AtomicBool,
    /// The link gave the helper up after a stalled write: it writes nothing more.
    discard: AtomicBool,
    /// Bytes in the queue that the helper has not taken yet.
    queued: AtomicU64,
    /// The helper started at least one write (a failed one may have left part of a line).
    wrote: AtomicBool,
}

impl Shared {
    fn new() -> Arc<Shared> {
        Arc::new(Shared {
            epoch: Instant::now(),
            busy_since: AtomicU64::new(0),
            running: AtomicBool::new(true),
            discard: AtomicBool::new(false),
            queued: AtomicU64::new(0),
            wrote: AtomicBool::new(false),
        })
    }
}

/// Clears `Shared::running` when the helper thread ends, however it ends.
struct RunGuard(Arc<Shared>);

impl Drop for RunGuard {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::Release);
    }
}

/// Helper threads given up by a link, with the port they were opened on (the key of
/// [`port_key`]); entries whose thread has ended are removed when the list is read.
static ABANDONED: Mutex<Vec<(String, Arc<Shared>)>> = Mutex::new(Vec::new());

/// A claim on the port `name` held by a one-off probe thread (the check of the port name on
/// Windows). While it lives, a [`TncLink`] of this program waits instead of opening the port, so
/// a probe whose open completes late and holds the port for a moment cannot make the first open
/// fail with "access denied".
#[cfg_attr(unix, allow(dead_code))]
pub(crate) struct PortHold(#[allow(dead_code)] RunGuard);

/// Registers a probe of port `name`; drop the result when the probe has closed its handle.
#[cfg_attr(unix, allow(dead_code))]
pub(crate) fn hold_port(name: &str) -> PortHold {
    let shared = Shared::new();
    abandon(&port_key(name), shared.clone());
    PortHold(RunGuard(shared))
}

/// The same port under different spellings gives the same key.
fn port_key(name: &str) -> String {
    tnc_port_path(name.trim(), true)
        .to_string_lossy()
        .to_ascii_lowercase()
}

/// Ports whose line was left unended by a link that discarded its queue when it was closed (a hanging
/// write was cut off in the middle of a line). The next link to the same port starts with CRLF.
static DIRTY_PORTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn mark_dirty(key: &str) {
    let mut v = DIRTY_PORTS.lock().unwrap_or_else(|e| e.into_inner());
    if !v.iter().any(|k| k == key) {
        v.push(key.to_string());
    }
}

/// Whether the port was marked dirty; the mark is cleared.
fn take_dirty(key: &str) -> bool {
    let mut v = DIRTY_PORTS.lock().unwrap_or_else(|e| e.into_inner());
    let n = v.len();
    v.retain(|k| k != key);
    v.len() != n
}

fn abandon(key: &str, shared: Arc<Shared>) {
    let mut v = ABANDONED.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(_, s)| s.running.load(Ordering::Acquire));
    if shared.running.load(Ordering::Acquire) {
        v.push((key.to_string(), shared));
    }
}

fn abandoned_alive(key: &str) -> bool {
    let mut v = ABANDONED.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(_, s)| s.running.load(Ordering::Acquire));
    v.iter().any(|(k, _)| k == key)
}

enum State {
    /// No helper thread; the next [`TncLink::poll`] after `at` starts one.
    Retry { at: Instant },
    /// The helper opens the port; no retry while the open call is blocked.
    Opening { since: Instant },
    /// The port is open and takes bytes.
    Open,
}

struct Helper {
    tx: SyncSender<Vec<u8>>,
    reports: Receiver<Report>,
    shared: Arc<Shared>,
}

/// A TNC port written by a helper thread; see the module description.
pub struct TncLink {
    name: String,
    timing: TncTiming,
    state: State,
    helper: Option<Helper>,
    sink: AsciiLineSink,
    /// A notice was given for the present outage.
    reported: bool,
    /// Kind of the last notice of the present outage: `true` for a hard failure (the port cannot
    /// be opened), `false` for a soft one (the other side takes no text). A change of kind is
    /// reported again, so a hard failure is not hidden behind an earlier soft one.
    reported_hard: bool,
    dropped: u64,
    /// Text of the first open, kept while the open is within its time limit.
    pending: VecDeque<(Vec<u8>, bool)>,
    /// Bytes were queued after which the line on the port is not ended.
    line_sent: bool,
    /// A line on the port was left unended by a drop: the next text starts with CRLF.
    crlf_due: bool,
    /// Text was lost in the middle of a word: the rest of that word is not sent (N1MM would read a
    /// fragment such as `52AB` for `S52AB`); sending goes on from the next word or line.
    /// Counts the bytes still skipped (at most [`SKIP_WORD_MAX`]: no word is longer).
    skip_word: usize,
    /// Since when the link waits for an abandoned thread of the same port.
    waiting_since: Option<Instant>,
    /// How long a full queue may make the caller wait before the bytes are dropped (zero = never).
    backpressure: Duration,
}

fn helper_main(name: String, rx: Receiver<Vec<u8>>, reports: Sender<Report>, shared: Arc<Shared>) {
    let _running = RunGuard(shared.clone());
    let mut file = match open_tnc_port(&name) {
        Ok(f) => f,
        Err(e) => {
            reports.send(Report::OpenFailed(e.to_string())).ok();
            return;
        }
    };
    reports.send(Report::Opened).ok();
    // ends when the link is dropped or closed (the sender is gone and the queue empty)
    while let Ok(bytes) = rx.recv() {
        shared
            .queued
            .fetch_sub(bytes.len() as u64, Ordering::AcqRel);
        if shared.discard.load(Ordering::Acquire) {
            // given up after a stalled write: the text is old now
            return;
        }
        let began = shared.epoch.elapsed().as_millis() as u64 + 1;
        shared.busy_since.store(began, Ordering::Release);
        shared.wrote.store(true, Ordering::Release);
        let r = file.write_all(&bytes).and_then(|()| file.flush());
        shared.busy_since.store(0, Ordering::Release);
        if let Err(e) = r {
            reports.send(Report::WriteFailed(e.to_string())).ok();
            return;
        }
    }
}

impl TncLink {
    /// A link to port `name` with the default time limits. The first open starts at the first
    /// [`TncLink::poll`] or [`TncLink::event`].
    pub fn new(name: &str) -> Self {
        Self::with_timing(name, TncTiming::default())
    }

    /// Like [`TncLink::new`] with other time limits (tests).
    pub fn with_timing(name: &str, timing: TncTiming) -> Self {
        let dirty = take_dirty(&port_key(name));
        TncLink {
            name: name.to_string(),
            timing,
            state: State::Retry { at: Instant::now() },
            helper: None,
            sink: AsciiLineSink::new(),
            reported: false,
            reported_hard: false,
            dropped: 0,
            pending: VecDeque::new(),
            line_sent: false,
            // an earlier link to this port was closed in the middle of a line: do not glue to it
            crlf_due: dirty,
            skip_word: if dirty { SKIP_WORD_MAX } else { 0 },
            waiting_since: None,
            backpressure: Duration::ZERO,
        }
    }

    /// Whether a word is written only when it is over ([`AsciiLineSink::hold_words`]).
    pub fn hold_words(&mut self, on: bool) {
        self.sink.hold_words(on);
    }

    /// Lets a full queue make the caller wait up to `limit` before bytes are dropped. For a batch
    /// program (`cw-cli decode`), which decodes faster than real time and has no window to freeze;
    /// the window keeps the default, zero. The wait is bounded, so a stalled port still never holds
    /// the caller for long.
    pub fn set_backpressure(&mut self, limit: Duration) {
        self.backpressure = limit;
    }

    /// Polls until the port is open or `timeout` has passed; returns whether it is open, plus the
    /// notices seen. For a batch program that wants its first text to reach the port.
    pub fn wait_open(&mut self, timeout: Duration) -> (bool, Vec<TncNotice>) {
        let t0 = Instant::now();
        let mut all = self.poll();
        while !self.is_open() && t0.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(2));
            all.extend(self.poll());
        }
        (self.is_open(), all)
    }

    /// Stream time reached `now_s` (the line end after a pause), as [`TncLink::event`] does for a
    /// `Status` event. Returns the notices of [`TncLink::poll`].
    pub fn tick(&mut self, now_s: f64) -> Vec<TncNotice> {
        let notices = self.poll();
        let mid = !self.sink.at_line_start();
        let mut bytes = Vec::new();
        write_tick(&mut self.sink, now_s, &mut bytes).ok();
        self.queue(bytes, mid);
        notices
    }

    /// Whether the port is open and takes bytes now.
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open)
    }

    /// Number of bytes dropped because the queue was full or the port was not open.
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped
    }

    /// Looks at the helper thread and the clocks: starts an open when due, notes the result and
    /// the time limits. Never waits. Returns the notices for the caller to show.
    pub fn poll(&mut self) -> Vec<TncNotice> {
        let mut out = Vec::new();
        let now = Instant::now();
        while let Some(report) = self.helper.as_ref().and_then(|h| h.reports.try_recv().ok()) {
            match report {
                Report::Opened => self.opened(&mut out),
                Report::OpenFailed(m) => {
                    self.give_up_helper(now);
                    self.notice(&mut out, TncNotice::OpenFailed(m));
                }
                Report::WriteFailed(m) => {
                    self.give_up_helper(now);
                    self.notice(&mut out, TncNotice::WriteFailed(m));
                }
            }
        }
        match self.state {
            State::Retry { at } if now >= at => self.try_open(now, &mut out),
            State::Opening { since } if now.duration_since(since) > self.timing.open => {
                self.discard_pending();
                self.notice(&mut out, TncNotice::NotAnswering);
            }
            State::Open if self.write_blocked_for() > self.timing.write => {
                self.abandon_stalled(now);
                self.notice(&mut out, TncNotice::NotAnswering);
            }
            _ => {}
        }
        out
    }

    /// The helper reports the port open.
    fn opened(&mut self, out: &mut Vec<TncNotice>) {
        self.state = State::Open;
        if self.reported {
            // after an outage: text of the time before is not sent late, start a clean line
            self.reported = false;
            // (the sink is kept: it knows whether the next chunk goes on in a word)
            self.discard_pending();
            out.push(TncNotice::Recovered);
        } else {
            // the first open came within its limit: the text that waited goes first
            while let Some((b, boundary)) = self.pending.pop_front() {
                self.send_open(b, boundary);
            }
        }
    }

    /// Starts the helper, unless a thread given up earlier still holds the same port.
    fn try_open(&mut self, now: Instant, out: &mut Vec<TncNotice>) {
        if abandoned_alive(&port_key(&self.name)) {
            let since = *self.waiting_since.get_or_insert(now);
            self.state = State::Retry {
                at: now + self.timing.retry.min(Duration::from_millis(100)),
            };
            if now.duration_since(since) > self.timing.open {
                self.notice(out, TncNotice::PreviousStillOpen);
            }
            return;
        }
        self.waiting_since = None;
        if let Err(e) = self.start_helper(now) {
            self.state = State::Retry {
                at: now + self.timing.retry,
            };
            self.notice(out, TncNotice::OpenFailed(e.to_string()));
        }
    }

    /// Feeds one engine event (`Char`, `ChannelClosed`; `Status` gives the stream time for the
    /// line end after a pause): formats it and queues the bytes without waiting. Returns the notices
    /// of [`TncLink::poll`].
    pub fn event(&mut self, ev: &EngineEvent) -> Vec<TncNotice> {
        let notices = self.poll();
        let mid = !self.sink.at_line_start();
        let mut bytes = Vec::new();
        // writing to a Vec cannot fail
        match ev {
            EngineEvent::Status {
                stream_time_s,
                channels,
                ..
            } => {
                self.sink.set_speed(channels.iter().find_map(|c| c.wpm));
                write_tick(&mut self.sink, *stream_time_s, &mut bytes).ok()
            }
            _ => write_event(&mut self.sink, ev, &mut bytes).ok(),
        };
        self.queue(bytes, mid);
        notices
    }

    /// Ends the current line and gives the port up without waiting: what is queued is still
    /// written if the port answers. Called by `Drop` too.
    pub fn close(&mut self) {
        self.close_inner(true);
    }

    /// `drop_if_stalled`: a write blocked for more than `STALL_HINT_MS` makes the rest of the queue
    /// be discarded (the window's close); false keeps it (the batch close waits for it).
    fn close_inner(&mut self, drop_if_stalled: bool) -> Option<Receiver<Report>> {
        let mut bytes = Vec::new();
        finish_line(&mut self.sink, &mut bytes).ok();
        if matches!(self.state, State::Opening { .. }) && !self.reported {
            // the helper has not opened yet: what waited goes to its queue, which it writes if the port answers
            while let Some((b, boundary)) = self.pending.pop_front() {
                self.send_open(b, boundary);
            }
            if !bytes.is_empty() {
                self.send_open(bytes, true);
            }
        } else {
            self.queue(bytes, true);
        }
        // the sender is dropped: the helper writes the rest of the queue and ends
        self.state = State::Retry { at: Instant::now() };
        self.discard_pending();
        let h = self.helper.take()?;
        if drop_if_stalled
            && h.shared.busy_since.load(Ordering::Acquire) != 0
            && self.blocked_ms(&h.shared) > STALL_HINT_MS.min(self.timing.write.as_millis() as u64)
        {
            // closed while a write hangs (before the limit): the old queue must not go out late
            // when the port comes back
            h.shared.discard.store(true, Ordering::Release);
            self.dropped += h.shared.queued.swap(0, Ordering::AcqRel);
            // the chunk in the system call and the queue behind it may leave a line unended: the next
            // link to this port starts with CRLF
            mark_dirty(&port_key(&self.name));
        }
        abandon(&port_key(&self.name), h.shared);
        Some(h.reports)
    }

    /// Like [`TncLink::close`], then waits up to `timeout` until the helper thread has written the
    /// queue and ended (the queue is never discarded, even behind a slow write: SPEC section 14);
    /// returns whether it did without an error. With no helper (nothing was ever
    /// queued for it) it returns `true`. For the end of a program and for tests: a caller that
    /// must not wait uses `close`.
    pub fn close_and_wait(&mut self, timeout: Duration) -> bool {
        let reports = self.close_inner(false);
        let Some(rx) = reports else { return true };
        let t0 = Instant::now();
        let mut failed = false;
        loop {
            let left = timeout.saturating_sub(t0.elapsed());
            match rx.recv_timeout(left) {
                // the helper ends: its sender is dropped
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return !failed,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
                Ok(Report::OpenFailed(_) | Report::WriteFailed(_)) => failed = true,
                Ok(Report::Opened) => {}
            }
        }
    }

    fn notice(&mut self, out: &mut Vec<TncNotice>, n: TncNotice) {
        let hard = matches!(n, TncNotice::OpenFailed(_));
        if !self.reported || hard != self.reported_hard {
            self.reported = true;
            self.reported_hard = hard;
            out.push(n);
        }
    }

    /// The helper has ended after an error: what it had not taken from its queue is lost (counted),
    /// and a write that failed may have left a part of a line on the port.
    fn give_up_helper(&mut self, now: Instant) {
        let mut lost = false;
        if let Some(h) = self.helper.take() {
            let queued = h.shared.queued.swap(0, Ordering::AcqRel);
            self.dropped += queued;
            lost = queued > 0 || h.shared.wrote.load(Ordering::Acquire);
        }
        self.discard_pending();
        self.end_line_on_drop();
        if lost {
            self.crlf_due = true;
            self.skip_word = SKIP_WORD_MAX;
        }
        self.state = State::Retry {
            at: now + self.timing.retry,
        };
    }

    /// A write blocks for longer than the limit: the helper is given up (it writes nothing more
    /// when the write returns), what waits in its queue is counted as dropped, and the port is
    /// opened again later. The next text starts with CRLF whenever something was in flight or
    /// queued, whether or not the last chunk queued ended its line.
    fn abandon_stalled(&mut self, now: Instant) {
        let mut lost = false;
        if let Some(h) = self.helper.take() {
            h.shared.discard.store(true, Ordering::Release);
            let queued = h.shared.queued.swap(0, Ordering::AcqRel);
            self.dropped += queued;
            lost = queued > 0 || h.shared.busy_since.load(Ordering::Acquire) != 0;
            abandon(&port_key(&self.name), h.shared);
        }
        self.end_line_on_drop();
        if lost {
            self.crlf_due = true;
            self.skip_word = SKIP_WORD_MAX;
        }
        self.state = State::Retry {
            at: now + self.timing.retry,
        };
    }

    /// Text waiting for the first open is dropped (and counted).
    fn discard_pending(&mut self) {
        let n: usize = self.pending.drain(..).map(|(b, _)| b.len()).sum();
        self.dropped += n as u64;
        if n > 0 {
            self.skip_word = SKIP_WORD_MAX;
        }
    }

    /// Bytes were lost: a line left unended on the port is ended before the next text.
    fn end_line_on_drop(&mut self) {
        if self.line_sent {
            self.crlf_due = true;
            self.line_sent = false;
        }
    }

    /// Milliseconds the write of `shared` has been blocked (0 when none is in progress).
    fn blocked_ms(&self, shared: &Shared) -> u64 {
        match shared.busy_since.load(Ordering::Acquire) {
            0 => 0,
            began => (shared.epoch.elapsed().as_millis() as u64 + 1).saturating_sub(began),
        }
    }

    fn write_blocked_for(&self) -> Duration {
        let Some(h) = self.helper.as_ref() else {
            return Duration::ZERO;
        };
        match h.shared.busy_since.load(Ordering::Acquire) {
            0 => Duration::ZERO,
            began => {
                let now = h.shared.epoch.elapsed().as_millis() as u64 + 1;
                Duration::from_millis(now.saturating_sub(began))
            }
        }
    }

    fn start_helper(&mut self, now: Instant) -> std::io::Result<()> {
        let (tx, rx) = sync_channel(TNC_QUEUE_LEN);
        let (rtx, reports) = channel();
        let shared = Shared::new();
        let (name, sh) = (self.name.clone(), shared.clone());
        std::thread::Builder::new()
            .name("tnc-port".into())
            .spawn(move || helper_main(name, rx, rtx, sh))?;
        self.helper = Some(Helper {
            tx,
            reports,
            shared,
        });
        self.state = State::Opening { since: now };
        Ok(())
    }

    /// `mid_line`: the sink was inside a line when the bytes were made. The bytes then start a word
    /// or a line only when they begin with a space or CRLF.
    fn queue(&mut self, bytes: Vec<u8>, mid_line: bool) {
        if bytes.is_empty() {
            return;
        }
        let boundary = !mid_line || bytes.starts_with(b" ") || bytes.starts_with(b"\r\n");
        match self.state {
            State::Open => self.send_open(bytes, boundary),
            // the first open is under way, or waits for a thread of an earlier link of the same port
            // (a Stop and Start): text within the time limit is kept for it
            State::Opening { .. } | State::Retry { .. }
                if !self.reported && self.pending.len() < TNC_QUEUE_LEN =>
            {
                self.pending.push_back((bytes, boundary));
            }
            _ => self.drop_bytes(&bytes),
        }
    }

    /// Counts `bytes` as lost. Unless they ended a line, the word they were part of is cut: its rest is skipped.
    fn drop_bytes(&mut self, bytes: &[u8]) {
        self.dropped += bytes.len() as u64;
        self.end_line_on_drop();
        if !bytes.ends_with(b"\r\n") {
            self.skip_word = SKIP_WORD_MAX;
        }
    }

    /// Puts bytes in the queue of the open port; a full queue waits up to the back-pressure limit.
    fn send_open(&mut self, mut bytes: Vec<u8>, boundary: bool) {
        let Some((tx, shared)) = self
            .helper
            .as_ref()
            .map(|h| (h.tx.clone(), h.shared.clone()))
        else {
            self.drop_bytes(&bytes);
            return;
        };
        if self.skip_word > 0 {
            if boundary {
                self.skip_word = 0; // a new word or line: sending goes on
            } else {
                // the rest of a word whose beginning was lost (a stream with no word end is not
                // skipped for ever: the budget runs out)
                self.skip_word = self.skip_word.saturating_sub(bytes.len());
                self.dropped += bytes.len() as u64;
                return;
            }
        }
        if bytes.starts_with(b"\r\n") && !self.line_sent && !self.crlf_due {
            // nothing of a line is on the port: no blank line
            bytes.drain(..2);
            if bytes.is_empty() {
                return;
            }
        }
        if self.crlf_due && !bytes.starts_with(b"\r\n") {
            // the previous line was left unended by a drop; the CRLF replaces the space before a word
            if bytes.starts_with(b" ") {
                bytes.remove(0);
            }
            bytes.splice(0..0, *b"\r\n");
        }
        let total = bytes.len() as u64;
        let ends_line = bytes.ends_with(b"\r\n");
        let waited = Instant::now();
        // counted before the send, so the helper cannot take the chunk before it is counted
        shared.queued.fetch_add(total, Ordering::AcqRel);
        loop {
            match tx.try_send(bytes) {
                Ok(()) => {
                    self.crlf_due = false;
                    self.line_sent = !ends_line;
                    return;
                }
                Err(TrySendError::Full(back)) if waited.elapsed() < self.backpressure => {
                    bytes = back;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(TrySendError::Full(back) | TrySendError::Disconnected(back)) => {
                    shared.queued.fetch_sub(total, Ordering::AcqRel);
                    self.drop_bytes(&back);
                    return;
                }
            }
        }
    }
}

impl Drop for TncLink {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use cw_core::decoder::DecodedChar;
    #[cfg(target_os = "linux")]
    use cw_core::token::encode;

    #[cfg(target_os = "linux")]
    fn ch(c: &str, t: f64) -> EngineEvent {
        EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(encode(c).unwrap()[0], t, 1.0),
        }
    }

    #[cfg(target_os = "linux")]
    fn fast() -> TncTiming {
        TncTiming {
            open: Duration::from_millis(100),
            write: Duration::from_millis(100),
            retry: Duration::from_millis(50),
        }
    }

    #[cfg(target_os = "linux")]
    fn dir(name: &str) -> std::path::PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-tnclink-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(target_os = "linux")]
    fn mkfifo(p: &std::path::Path) {
        assert!(std::process::Command::new("mkfifo")
            .arg(p)
            .status()
            .unwrap()
            .success());
    }

    /// Sends a letter of an unended line and, when it has gone through, fills the pipe from the side, so that the next write of the link
    /// blocks in the middle of the line. Returns the bytes put in from the side. (Letters of the link alone do not always fill it: on a busy
    /// computer its thread takes them too slowly, the queue drops the rest, and no write ever blocks.)
    #[cfg(target_os = "linux")]
    fn fill(link: &mut TncLink, p: &std::path::Path) -> usize {
        use std::io::Write;
        link.event(&ch("E", 0.0));
        let written = |link: &TncLink| {
            let sh = &link.helper.as_ref().expect("the port is open").shared;
            sh.queued.load(Ordering::Acquire) == 0
                && sh.wrote.load(Ordering::Acquire)
                && sh.busy_since.load(Ordering::Acquire) == 0
        };
        let t0 = Instant::now();
        while !written(link) {
            assert!(t0.elapsed() < Duration::from_secs(20), "E is not written");
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut side = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags_nonblock()
            .open(p)
            .unwrap();
        let mut n = 0;
        for chunk in [&[b'.'; 4096][..], b"."] {
            while let Ok(k) = side.write(chunk) {
                n += k;
            }
        }
        n
    }

    /// Waits until the write of the link has hung for longer than the hint of the close, which is less than the limit of the write.
    #[cfg(target_os = "linux")]
    fn wait_for_hang(link: &TncLink) {
        let t0 = Instant::now();
        while link.write_blocked_for() <= Duration::from_millis(STALL_HINT_MS) {
            assert!(t0.elapsed() < Duration::from_secs(20), "no write hangs");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Polls until `f` holds or 5 s pass; returns all notices seen.
    #[cfg(target_os = "linux")]
    fn wait(link: &mut TncLink, f: impl Fn(&TncLink) -> bool) -> Vec<TncNotice> {
        let mut all = Vec::new();
        let t0 = Instant::now();
        while !f(link) && t0.elapsed() < Duration::from_secs(5) {
            all.extend(link.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        all.extend(link.poll());
        all
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn calls_return_at_once_while_the_other_side_is_missing_and_text_flows_when_it_appears() {
        let d = dir("late");
        let p = d.join("com15");
        mkfifo(&p);
        let name = p.to_str().unwrap().to_string();
        let mut link = TncLink::with_timing(&name, fast());
        let t0 = Instant::now();
        let mut notices = link.poll();
        notices.extend(link.event(&ch("A", 0.0)));
        assert!(t0.elapsed() < Duration::from_millis(50), "a call waited");
        notices.extend(wait(&mut link, |_| {
            t0.elapsed() > Duration::from_millis(300)
        }));
        assert_eq!(notices, vec![TncNotice::NotAnswering], "reported once");
        assert!(!link.is_open());
        // the other side appears: the pending open completes by itself
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
        link.event(&ch("B", 10.0)); // a pause: the line of the dropped A is ended, B starts a new one
        assert!(link.close_and_wait(Duration::from_secs(5)));
        drop(link);
        let mut got = Vec::new();
        let t1 = Instant::now();
        let mut buf = [0u8; 64];
        use std::io::Read;
        while !got.ends_with(b"\r\n") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, b"B\r\n", "text from before the open is not sent late");
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_pipe_never_blocks_the_caller_and_the_overflow_is_counted() {
        let d = dir("full");
        let p = d.join("com15");
        mkfifo(&p);
        // a reader that never reads: the pipe (64 KiB) fills up
        let _idle = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
        fill(&mut link, &p);
        let t0 = Instant::now();
        let mut notices = Vec::new();
        // 100 000 one-byte chunks into a full pipe
        for i in 0..100_000 {
            notices.extend(link.event(&ch("E", i as f64 * 0.01)));
            if i % 200 == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "the caller waited");
        notices.extend(wait(&mut link, |l| !l.is_open()));
        assert!(notices.contains(&TncNotice::NotAnswering), "{notices:?}");
        // from now on the caller is still not blocked and the bytes are counted
        let t1 = Instant::now();
        let before = link.dropped_bytes();
        for i in 0..1000 {
            link.event(&ch("E", 2000.0 + i as f64 * 0.01));
        }
        assert!(t1.elapsed() < Duration::from_secs(1));
        // the port may open again meanwhile (the retry), and then the queue takes 256 chunks
        assert!(link.dropped_bytes() >= before + 700);
        std::fs::remove_dir_all(&d).ok();
    }

    /// A change of the kind of failure inside one outage is reported again: a hard failure
    /// (cannot open) after a soft one (other side takes no text) and the other way round; the same
    /// kind is not repeated.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_change_between_soft_and_hard_failure_is_reported_again() {
        let d = dir("kinds");
        let p = d.join("missing");
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        let soft = || TncNotice::WriteFailed("broken pipe".into());
        let hard = || TncNotice::OpenFailed("access denied".into());
        let mut out = Vec::new();
        link.reported = false;
        for n in [soft(), soft(), hard(), hard()] {
            link.notice(&mut out, n);
        }
        assert_eq!(out, vec![soft(), hard()], "[WriteFailed, OpenFailed]");
        let mut out = Vec::new();
        link.reported = false;
        for n in [
            hard(),
            TncNotice::NotAnswering,
            TncNotice::NotAnswering,
            soft(),
        ] {
            link.notice(&mut out, n);
        }
        assert_eq!(
            out,
            vec![hard(), TncNotice::NotAnswering],
            "[OpenFailed, NotAnswering]"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_open_error_is_reported_once_and_retried() {
        let d = dir("nodev");
        let p = d.join("missing");
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        let t0 = Instant::now();
        let n = wait(&mut link, |_| t0.elapsed() > Duration::from_millis(400));
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(matches!(n[0], TncNotice::OpenFailed(_)));
        // the port appears later: the retry opens it
        let cap = cw_testkit::FifoCapture::new(&p);
        wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
        link.event(&ch("K", 0.0));
        assert!(link.close_and_wait(Duration::from_secs(5)));
        assert_eq!(cap.finish(), b"K\r\n");
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn close_does_not_wait_for_a_blocked_open() {
        let d = dir("closeblocked");
        let p = d.join("com15");
        mkfifo(&p);
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        link.poll();
        let t0 = Instant::now();
        link.close();
        drop(link);
        assert!(t0.elapsed() < Duration::from_millis(50));
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reader_that_goes_away_is_reported_and_the_caller_is_not_blocked() {
        // B7 (2026-12-07): N1MM closed while decoding
        let d = dir("gone");
        let p = d.join("com15");
        mkfifo(&p);
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        let (open, _) = link.wait_open(Duration::from_secs(5));
        assert!(open);
        drop(reader); // the other side closes
        let t0 = Instant::now();
        let mut notices = Vec::new();
        for i in 0..50 {
            notices.extend(link.event(&ch("E", i as f64)));
            std::thread::sleep(Duration::from_millis(5));
        }
        notices.extend(wait(&mut link, |_| {
            t0.elapsed() > Duration::from_millis(400)
        }));
        assert!(t0.elapsed() < Duration::from_secs(3), "the caller waited");
        assert_eq!(notices.len(), 1, "one notice per outage: {notices:?}");
        assert!(!link.is_open());
        assert!(link.dropped_bytes() > 0);
        // the reader comes back: the retry opens the port again by itself
        let _again = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let again_notices = wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
        assert!(
            again_notices.contains(&TncNotice::Recovered),
            "{again_notices:?}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stalled_write_is_given_up_the_old_text_is_not_sent_late_and_the_line_is_ended() {
        let d = dir("stall");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let mut link = TncLink::with_timing(&name, fast());
        wait(&mut link, TncLink::is_open);
        // the pipe is full, then the queue; the reader reads nothing
        let filled = fill(&mut link, &p) as u64;
        let mut notices = Vec::new();
        for i in 0..100_000 {
            notices.extend(link.event(&ch("E", i as f64 * 0.01)));
            if i % 200 == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        notices.extend(wait(&mut link, |l| !l.is_open()));
        assert!(notices.contains(&TncNotice::NotAnswering), "{notices:?}");
        let dropped = link.dropped_bytes();
        assert!(dropped > 0);
        // the reader comes to life: the blocked write ends, the old queue is not written
        let mut got = Vec::new();
        let mut buf = [0u8; 8192];
        use std::io::Read;
        let mut notices = Vec::new();
        let t0 = Instant::now();
        // the link opens the port again by itself once the old thread has let go of it
        while !link.is_open() && t0.elapsed() < Duration::from_secs(5) {
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            notices.extend(link.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(link.is_open(), "{notices:?}");
        assert!(notices.contains(&TncNotice::Recovered), "{notices:?}");
        link.event(&ch("K", 5000.0));
        assert!(link.close_and_wait(Duration::from_secs(5)));
        let t1 = Instant::now();
        while !got.ends_with(b"K\r\n") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert!(
            got.ends_with(b"E\r\nK\r\n"),
            "the line of E was ended first"
        );
        // what the old queue held was discarded: the reader got less than was written
        assert!(
            got.len() as u64 - filled + dropped >= 100_000,
            "{} + {dropped}",
            got.len()
        );
        assert!(wait_port_released(&name, Duration::from_secs(5)));
        std::fs::remove_dir_all(&d).ok();
    }

    /// A stalled write with a line left unended and a CRLF (from a tick) behind it in the queue:
    /// after the thread is given up the CRLF is gone, and the next text must still start with CRLF.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unended_line_in_flight_and_a_crlf_queued_behind_it_still_get_a_crlf_after_the_drop() {
        let d = dir("crlfq");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let mut link = TncLink::with_timing(&name, fast());
        wait(&mut link, TncLink::is_open);
        // the pipe is full in the middle of an unended line, so the next write blocks there
        fill(&mut link, &p);
        for i in 0..70_000 {
            link.event(&ch("E", i as f64 * 0.01));
            if i % 200 == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        link.event(&ch("A", 800.0));
        // a line end queued behind the blocked write (the pause tick), then nothing more
        link.tick(900.0);
        wait(&mut link, |l| !l.is_open());
        assert!(!link.is_open());
        // the reader comes back; the link opens the port again by itself
        let mut got = Vec::new();
        let mut buf = [0u8; 8192];
        use std::io::Read;
        let t0 = Instant::now();
        while !link.is_open() && t0.elapsed() < Duration::from_secs(5) {
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            link.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(link.is_open());
        link.event(&ch("K", 5000.0));
        assert!(link.close_and_wait(Duration::from_secs(5)));
        let t1 = Instant::now();
        while !got.ends_with(b"K\r\n") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert!(got.ends_with(b"\r\nK\r\n"), "K starts a line of its own");
        assert!(!got.ends_with(b"\r\n\r\nK\r\n"), "no blank line");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A chunk that begins with CRLF gets no second one in front of it after a drop.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_chunk_that_starts_with_crlf_gets_no_extra_crlf_after_a_drop() {
        let d = dir("crlfstart");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        wait(&mut link, TncLink::is_open);
        link.crlf_due = true;
        link.send_open(b"\r\nCQ".to_vec(), true);
        assert!(link.close_and_wait(Duration::from_secs(5)));
        let mut got = Vec::new();
        let mut buf = [0u8; 64];
        use std::io::Read;
        let t1 = Instant::now();
        while !got.ends_with(b"CQ") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, b"\r\nCQ");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A failed write loses the rest of the queue: it is counted and the next text starts a line.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_write_counts_the_lost_queue_and_ends_the_line() {
        let mut link = TncLink::with_timing("/dev/full", fast());
        wait(&mut link, TncLink::is_open);
        for i in 0..50 {
            link.event(&ch("E", i as f64 * 0.01));
        }
        wait(&mut link, |l| !l.is_open());
        assert!(!link.is_open());
        assert!(link.crlf_due, "the next text starts with CRLF");
        assert!(link.dropped_bytes() > 0, "the rest of the queue is counted");
    }

    /// Text that comes while a new link waits for an old thread of the same port (Stop, Start) is kept.
    #[cfg(target_os = "linux")]
    #[test]
    fn text_while_the_link_waits_for_an_old_thread_is_kept() {
        let d = dir("waitkeep");
        let p = d.join("com15");
        mkfifo(&p);
        let name = p.to_str().unwrap().to_string();
        let timing = TncTiming {
            open: Duration::from_secs(5),
            ..fast()
        };
        let mut a = TncLink::with_timing(&name, timing);
        a.poll();
        a.close(); // its helper blocks in the open
        let mut b = TncLink::with_timing(&name, timing);
        b.poll();
        b.event(&ch("A", 0.0));
        b.event(&ch("B", 0.1));
        assert_eq!(b.dropped_bytes(), 0, "kept, not dropped");
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        wait(&mut b, TncLink::is_open);
        assert!(b.close_and_wait(Duration::from_secs(5)));
        let mut got = Vec::new();
        let mut buf = [0u8; 64];
        use std::io::Read;
        let t1 = Instant::now();
        while !got.ends_with(b"\r\n") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, b"AB\r\n");
        std::fs::remove_dir_all(&d).ok();
    }

    /// Closing while a write hangs discards the old queue, so it is not written when the port returns.
    #[cfg(target_os = "linux")]
    #[test]
    fn closing_during_a_hanging_write_discards_the_old_queue() {
        let d = dir("closestall");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let timing = TncTiming {
            write: Duration::from_secs(30),
            ..fast()
        };
        let mut link = TncLink::with_timing(&name, timing);
        wait(&mut link, TncLink::is_open);
        let filled = fill(&mut link, &p);
        for i in 0..100_000 {
            link.event(&ch("E", i as f64 * 0.01));
            if i % 200 == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        // the write has hung for more than the hint, but not for the limit
        wait_for_hang(&link);
        link.poll();
        let before = link.dropped_bytes();
        link.close();
        let discarded = (link.dropped_bytes() - before) as usize;
        assert!(discarded > 0, "the queue was discarded");
        drop(link);
        let mut got = 0usize;
        let mut buf = [0u8; 8192];
        use std::io::Read;
        let t0 = Instant::now();
        while !wait_port_released(&name, Duration::from_millis(1))
            && t0.elapsed() < Duration::from_secs(5)
        {
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got += n;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(wait_port_released(&name, Duration::from_secs(5)));
        let got = got - filled;
        // one byte per event: what was discarded never reached the port (without the discard `got`
        // would be the whole 100 000 bytes)
        assert!(
            got + discarded <= 100_000 + 8,
            "got {got}, discarded {discarded}: the old queue went out"
        );
        assert!(got < 100_000, "got {got}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// `close_and_wait` gives a slow but working port its whole queue (SPEC section 14): a reader that
    /// takes a few hundred bytes per 50 ms receives everything within a second, nothing is discarded.
    #[cfg(target_os = "linux")]
    #[test]
    fn close_and_wait_does_not_discard_the_queue_of_a_slow_port() {
        let d = dir("slowclose");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let mut link = TncLink::with_timing(&name, fast());
        wait(&mut link, TncLink::is_open);
        // 65 700 bytes: more than the pipe holds (64 KiB). The reader is slow (512 bytes per few ms)
        // and the producer waits for room in the queue (backpressure), so the result does not
        // depend on how fast the threads run: nothing is dropped, however loaded the machine is.
        link.set_backpressure(Duration::from_secs(30));
        let reader_thread = std::thread::spawn(move || {
            use std::io::Read;
            let mut got = 0usize;
            let mut buf = [0u8; 512];
            // the write hangs on a full pipe for a while before the reader shows up
            std::thread::sleep(Duration::from_millis(300));
            let t0 = Instant::now();
            while got < 65_700 && t0.elapsed() < Duration::from_secs(30) {
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => got += n,
                    _ => {}
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            got
        });
        for i in 0..65_700 {
            link.event(&ch("E", i as f64 * 0.01));
        }
        assert_eq!(
            link.dropped_bytes(),
            0,
            "the producer waited for room, nothing was dropped"
        );
        let t0 = Instant::now();
        assert!(link.close_and_wait(Duration::from_secs(25)));
        assert!(t0.elapsed() < Duration::from_secs(25));
        let got = reader_thread.join().unwrap();
        assert!(got >= 65_700, "all of the queue arrived, got {got}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A line cut off by a close during a hanging write leaves the next link to the same port starting with CRLF.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_link_after_a_close_during_a_hanging_write_starts_with_crlf() {
        let d = dir("dirty");
        let p = d.join("com15");
        mkfifo(&p);
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let timing = TncTiming {
            write: Duration::from_secs(30),
            ..fast()
        };
        let mut link = TncLink::with_timing(&name, timing);
        wait(&mut link, TncLink::is_open);
        fill(&mut link, &p);
        for i in 0..100_000 {
            link.event(&ch("E", i as f64 * 0.01));
            if i % 200 == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        wait_for_hang(&link);
        link.poll();
        link.close();
        assert!(
            TncLink::with_timing(&name, timing).crlf_due,
            "the next link starts a clean line"
        );
        // the mark is taken once
        assert!(!TncLink::with_timing(&name, timing).crlf_due);
        std::fs::remove_dir_all(&d).ok();
    }

    /// After a loss in the middle of a word the rest of the word is not sent (`52AB` for `S52AB`): the
    /// port gets a clean line break and the next word.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_rest_of_a_cut_word_is_not_sent_and_the_next_word_starts_a_clean_line() {
        let d = dir("cutword");
        let p = d.join("com15");
        mkfifo(&p);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let name = p.to_str().unwrap().to_string();
        let mut link = TncLink::with_timing(&name, fast());
        wait(&mut link, TncLink::is_open);
        // a loss left a line unended and cut a word
        link.crlf_due = true;
        link.skip_word = SKIP_WORD_MAX;
        link.send_open(b"52AB".to_vec(), false);
        link.send_open(b" 5NN".to_vec(), true);
        assert_eq!(
            link.dropped_bytes(),
            4,
            "the skipped rest of the word is counted"
        );
        assert!(link.close_and_wait(Duration::from_secs(5)));
        let mut got = Vec::new();
        let mut buf = [0u8; 64];
        use std::io::Read;
        let t1 = Instant::now();
        while got.len() < 5 && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, b"\r\n5NN"); // (the sink itself was not fed here: no line end at the close)
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_new_link_waits_for_a_given_up_thread_that_still_holds_the_port() {
        let d = dir("prev");
        let p = d.join("com15");
        mkfifo(&p);
        let name = p.to_str().unwrap().to_string();
        let mut a = TncLink::with_timing(&name, fast());
        a.poll(); // the helper blocks in the open: the other side is missing
        a.close();
        let mut b = TncLink::with_timing(&name, fast());
        let t0 = Instant::now();
        let notices = wait(&mut b, |_| t0.elapsed() > Duration::from_millis(400));
        assert_eq!(notices, vec![TncNotice::PreviousStillOpen]);
        assert!(!b.is_open());
        // the other side appears: the old thread ends and the new link opens the port
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let after = wait(&mut b, TncLink::is_open);
        assert!(b.is_open());
        assert!(after.contains(&TncNotice::Recovered), "{after:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn text_during_the_first_open_is_kept_when_the_port_opens_within_the_limit() {
        let d = dir("pending");
        let p = d.join("com15");
        mkfifo(&p);
        let timing = TncTiming {
            open: Duration::from_secs(5),
            ..fast()
        };
        let mut link = TncLink::with_timing(p.to_str().unwrap(), timing);
        link.poll();
        link.event(&ch("A", 0.0));
        link.event(&ch("B", 0.1));
        assert_eq!(link.dropped_bytes(), 0);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        wait(&mut link, TncLink::is_open);
        assert!(link.close_and_wait(Duration::from_secs(5)));
        let mut got = Vec::new();
        let mut buf = [0u8; 64];
        use std::io::Read;
        let t1 = Instant::now();
        while !got.ends_with(b"\r\n") && t1.elapsed() < Duration::from_secs(5) {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, b"AB\r\n");
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn close_and_wait_says_false_when_the_write_failed() {
        // /dev/full takes the open and fails every write
        let mut link = TncLink::with_timing("/dev/full", fast());
        wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
        link.event(&ch("E", 0.0));
        assert!(!link.close_and_wait(Duration::from_secs(5)));
    }

    /// A link to a port that is held (a probe thread) does not open it until the hold is dropped.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_port_hold_makes_the_link_wait_until_it_is_dropped() {
        let hold = hold_port("/dev/null");
        let mut link = TncLink::with_timing("/dev/null", fast());
        for _ in 0..5 {
            link.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!link.is_open(), "no open while the port is held");
        assert!(
            link.helper.is_none(),
            "no helper thread while the port is held"
        );
        drop(hold);
        wait(&mut link, TncLink::is_open);
        assert!(link.is_open());
    }

    #[test]
    fn a_port_hold_is_alive_until_it_is_dropped() {
        let name = "COM77";
        let hold = hold_port(name);
        assert!(abandoned_alive(&port_key(name)));
        assert!(!wait_port_released(name, Duration::from_millis(30)));
        drop(hold);
        assert!(wait_port_released(name, Duration::from_millis(500)));
    }

    #[test]
    fn the_same_port_has_one_key_whatever_the_spelling() {
        assert_eq!(port_key("COM16"), port_key(" com16 "));
        assert_eq!(port_key("COM16"), port_key(r"\\.\COM16"));
        assert_ne!(port_key("COM16"), port_key("COM15"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_queue_waits_only_as_long_as_the_backpressure_allows() {
        let d = dir("bp");
        let p = d.join("com15");
        mkfifo(&p);
        let _idle = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags_nonblock()
            .open(&p)
            .unwrap();
        let mut link = TncLink::with_timing(p.to_str().unwrap(), fast());
        link.set_backpressure(Duration::from_millis(30));
        link.wait_open(Duration::from_secs(5));
        let t0 = Instant::now();
        for i in 0..100_000 {
            link.event(&ch("E", i as f64 * 0.01));
            if t0.elapsed() > Duration::from_secs(20) {
                break;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(20));
        assert!(link.dropped_bytes() > 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn default_timing_is_a_few_seconds() {
        let t = TncTiming::default();
        assert_eq!(t.open, Duration::from_secs(2));
        assert_eq!(t.write, Duration::from_secs(2));
        assert_eq!(t.retry, Duration::from_secs(3));
        assert_eq!(TNC_QUEUE_LEN, 256);
    }

    /// Non-blocking open of the read side of a pipe (std has no such flag by name).
    #[cfg(target_os = "linux")]
    trait NonBlock {
        fn custom_flags_nonblock(&mut self) -> &mut Self;
    }
    #[cfg(target_os = "linux")]
    impl NonBlock for std::fs::OpenOptions {
        fn custom_flags_nonblock(&mut self) -> &mut Self {
            use std::os::unix::fs::OpenOptionsExt;
            self.custom_flags(0o4000) // O_NONBLOCK on Linux
        }
    }
}
