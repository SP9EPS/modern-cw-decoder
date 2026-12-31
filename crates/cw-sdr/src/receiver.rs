//! The receiver: a thread that owns a device, keeps a ring of frames and reports what happened as markers placed at
//! exact frame positions (so a consumer can cut its processing where the stream has a gap or a new centre).
//!
//! The read loop does not allocate, lock or log: buffers are made before the first read, the ring is lock-free, the
//! counters are atomics. Locks and text are used only on the slow paths (start, reconnect, command).

use crate::client::Ending;
use crate::{Command, DeviceError, Frame, IqDevice, LateAnswer, SdrError, Settings};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Consecutive time-outs after which the link counts as "not responding" (2 s at a 100 ms time-out).
pub const TIMEOUT_LIMIT: u32 = 20;

/// Answers kept for [`Receiver::take_answer`]; more are dropped when nobody takes them.
const ANSWERS_KEPT: usize = 256;

/// What became of a change asked for with [`Receiver::command`].
#[derive(Clone, Debug, PartialEq)]
pub struct CommandAnswer {
    /// The number `command` returned.
    pub id: u64,
    /// The change.
    pub command: Command,
    /// Done, or why not (for the person); after a refusal the settings are as before.
    pub result: Result<(), String>,
}

/// Opens a device; called again after each loss of the device.
pub type DeviceFactory = Box<dyn FnMut() -> Result<Box<dyn IqDevice>, DeviceError> + Send>;

/// The state of the link to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// Opening the device.
    Connecting,
    /// Frames are coming.
    Running,
    /// [`TIMEOUT_LIMIT`] reads in a row timed out.
    NotResponding,
    /// The device was lost; waiting to open it again.
    Reconnecting,
    /// The source ended (a file) or the receiver was stopped.
    Ended,
}

impl LinkState {
    fn code(self) -> u8 {
        match self {
            LinkState::Connecting => 0,
            LinkState::Running => 1,
            LinkState::NotResponding => 2,
            LinkState::Reconnecting => 3,
            LinkState::Ended => 4,
        }
    }
    fn from_code(c: u8) -> LinkState {
        match c {
            1 => LinkState::Running,
            2 => LinkState::NotResponding,
            3 => LinkState::Reconnecting,
            4 => LinkState::Ended,
            _ => LinkState::Connecting,
        }
    }
}

/// What a marker says. Plain data (no heap), so the device thread can send it without allocating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkKind {
    /// Frames were lost here (`None`: an unknown number). A consumer closes what is open across the gap.
    Gap {
        /// Lost frames, when known.
        lost: Option<u64>,
    },
    /// A new centre frequency from the next frame on (also sent after every (re)start of the device).
    Retune {
        /// Centre frequency in Hz.
        center_hz: f64,
    },
    /// A new sample rate from the next frame on (also sent after every (re)start of the device).
    Rate {
        /// Frames per second.
        sample_rate: u32,
    },
    /// The link changed state.
    State(LinkState),
    /// The device delivers again after it had brought nothing: the next frame came at this hour (T44.41). It follows
    /// `State(Running)`. The host measures it itself, so a helper does not send it.
    Back {
        /// Unix time of the next frame, seconds.
        unix_s: f64,
    },
}

/// A marker at a position of the delivered stream: it applies before the frame number `at_frame` (counted from 0 over
/// the frames that reached the ring, so lost frames are not counted; their number is in [`MarkKind::Gap`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Delivered frames before this marker.
    pub at_frame: u64,
    /// The event.
    pub kind: MarkKind,
}

/// Counters, shared with the device thread. Read them with [`Counters::snapshot`].
#[derive(Debug, Default)]
pub struct Counters {
    frames: AtomicU64,
    lost_frames: AtomicU64,
    overflows: AtomicU64,
    ring_drops: AtomicU64,
    timeouts: AtomicU64,
    reconnects: AtomicU64,
    command_errors: AtomicU64,
    marks_dropped: AtomicU64,
    peak_bits: AtomicU32,
}

/// A copy of the counters at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CountersSnapshot {
    /// Frames delivered to the ring.
    pub frames: u64,
    /// Frames known to be lost (driver overflow with a count, ring full).
    pub lost_frames: u64,
    /// Overflow reports from the driver.
    pub overflows: u64,
    /// Times the ring was full and frames were dropped.
    pub ring_drops: u64,
    /// Read time-outs.
    pub timeouts: u64,
    /// Times the device was lost and opened again.
    pub reconnects: u64,
    /// Commands the device refused or failed.
    pub command_errors: u64,
    /// Markers that did not fit in the marker queue.
    pub marks_dropped: u64,
}

impl Counters {
    /// Reads all counters.
    pub fn snapshot(&self) -> CountersSnapshot {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        CountersSnapshot {
            frames: g(&self.frames),
            lost_frames: g(&self.lost_frames),
            overflows: g(&self.overflows),
            ring_drops: g(&self.ring_drops),
            timeouts: g(&self.timeouts),
            reconnects: g(&self.reconnects),
            command_errors: g(&self.command_errors),
            marks_dropped: g(&self.marks_dropped),
        }
    }

    /// The highest |I| or |Q| since the last call (full scale = 1.0): the over-drive indicator. Resets to 0.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.swap(0, Ordering::Relaxed))
    }

    fn note_peak(&self, p: f32) {
        // peaks are non-negative, and for non-negative floats the bit order is the numeric order
        self.peak_bits.fetch_max(p.to_bits(), Ordering::Relaxed);
    }
}

/// The delay before the next attempt to open a lost device: `min`, doubled each time, at most `max`.
#[derive(Clone, Debug, PartialEq)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    /// Creates the schedule.
    pub fn new(min: Duration, max: Duration) -> Self {
        Backoff {
            min,
            max: max.max(min),
            next: min,
        }
    }
    /// The delay to wait now; the following one is longer, up to the maximum.
    pub fn next_delay(&mut self) -> Duration {
        let d = self.next;
        self.next = (self.next * 2).min(self.max);
        d
    }
    /// Starts again from the minimum (after frames came).
    pub fn reset(&mut self) {
        self.next = self.min;
    }
}

/// Settings of the receiver thread.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceiverConfig {
    /// Capacity of the frame ring.
    pub ring_frames: usize,
    /// Frames per read (the buffer is made once).
    pub block_frames: usize,
    /// Capacity of the marker queue.
    pub mark_capacity: usize,
    /// First delay before opening a lost device again.
    pub reconnect_min: Duration,
    /// Longest such delay.
    pub reconnect_max: Duration,
    /// Wait for room in a full ring instead of dropping frames (for files: no real-time source to lose).
    pub lossless: bool,
}

impl Default for ReceiverConfig {
    fn default() -> Self {
        ReceiverConfig {
            ring_frames: 1 << 19,
            block_frames: 4096,
            mark_capacity: 256,
            reconnect_min: Duration::from_secs(2),
            reconnect_max: Duration::from_secs(10),
            lossless: false,
        }
    }
}

struct Shared {
    counters: Counters,
    stop: AtomicBool,
    state: AtomicU8,
    settings: Mutex<Settings>,
    last_error: Mutex<String>,
    /// The last error that was not a refused change.
    last_fault: Mutex<String>,
}

/// One piece of the stream, in order, for [`Receiver::drain`].
#[derive(Debug)]
pub enum Piece<'a> {
    /// Frames (up to two slices per call because of the ring's wrap).
    Frames(&'a [Frame]),
    /// A marker.
    Mark(Mark),
}

/// How long the drop of a [`Receiver`] waits for its thread. One that reads its device ends well within it.
const CLOSE_WAIT: Duration = Duration::from_millis(250);

/// The consumer side of a running receiver thread. Dropping it stops the thread. A thread that is held by a driver (it opens a lost
/// device again, which can take ten seconds) is waited for on a thread of its own, so the drop takes a quarter of a second at most;
/// [`crate::wait_for_ended_helpers`] waits for such a thread too.
pub struct Receiver {
    frames: rtrb::Consumer<Frame>,
    marks: rtrb::Consumer<Mark>,
    commands: rtrb::Producer<(u64, Command)>,
    answers: rtrb::Consumer<(u64, CommandAnswer)>,
    asked: u64,
    shared: Arc<Shared>,
    popped: u64,
    lossless: bool,
    join: Option<JoinHandle<()>>,
}

struct Out {
    frames: rtrb::Producer<Frame>,
    marks: rtrb::Producer<Mark>,
    answers: rtrb::Producer<(u64, CommandAnswer)>,
    pushed: u64,
    shared: Arc<Shared>,
    lossless: bool,
    last_state: Option<LinkState>,
    /// The device has delivered since the thread began.
    ran: bool,
    /// Frames lost while the ring was full, not yet written as one `Gap` mark: (the frame number it applies before, the count).
    /// A full ring would otherwise write a mark per refused block and fill the marker queue in seconds.
    gap: Option<(u64, u64)>,
}

impl Out {
    /// Writes the pending gap mark when the queue has room (it must come before any later mark).
    fn flush_gap(&mut self) {
        if let Some((at_frame, lost)) = self.gap {
            if self
                .marks
                .push(Mark {
                    at_frame,
                    kind: MarkKind::Gap { lost: Some(lost) },
                })
                .is_ok()
            {
                self.gap = None;
            }
        }
    }

    fn mark(&mut self, kind: MarkKind) {
        self.flush_gap();
        if self.gap.is_some() {
            // the queue is full and an older mark waits: this one cannot go first
            self.shared
                .counters
                .marks_dropped
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self
            .marks
            .push(Mark {
                at_frame: self.pushed,
                kind,
            })
            .is_err()
        {
            self.shared
                .counters
                .marks_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    fn state(&mut self, s: LinkState) {
        if self.last_state != Some(s) {
            self.last_state = Some(s);
            self.shared.state.store(s.code(), Ordering::Relaxed);
            self.mark(MarkKind::State(s));
        }
    }

    /// The device delivers: the state, and after an outage the hour at which it came back.
    fn delivers(&mut self) {
        let back = self.ran && self.last_state != Some(LinkState::Running);
        self.state(LinkState::Running);
        self.ran = true;
        if !back {
            return;
        }
        if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            let unix_s = d.as_secs_f64();
            self.mark(MarkKind::Back { unix_s });
        }
    }

    fn push(&mut self, mut block: &[Frame]) {
        self.flush_gap();
        let c = &self.shared.counters;
        loop {
            let (done, rest) = self.frames.push_partial_slice(block);
            self.pushed += done.len() as u64;
            c.frames.fetch_add(done.len() as u64, Ordering::Relaxed);
            if rest.is_empty() {
                return;
            }
            if self.lossless {
                if self.shared.stop.load(Ordering::Relaxed) {
                    return;
                }
                block = rest;
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            c.ring_drops.fetch_add(1, Ordering::Relaxed);
            c.lost_frames
                .fetch_add(rest.len() as u64, Ordering::Relaxed);
            let lost = rest.len() as u64;
            let at_frame = self.pushed;
            let acc = self.gap.get_or_insert((at_frame, 0));
            acc.1 += lost;
            self.flush_gap();
            return;
        }
    }

    /// Reports what became of a change; a refusal also counts and becomes the last error.
    fn answer(&mut self, id: u64, command: Command, result: Result<(), DeviceError>) {
        if let Err(e) = &result {
            self.shared
                .counters
                .command_errors
                .fetch_add(1, Ordering::Relaxed);
            // not a fault of the stream: it goes on as it was
            if let Ok(mut g) = self.shared.last_error.lock() {
                *g = e.to_string();
            }
        }
        // full only when the program takes no answers
        let answer = CommandAnswer {
            id,
            command,
            result: result.map_err(|e| e.reason()),
        };
        let _ = self.answers.push((self.pushed, answer));
    }

    /// The settings in force are `now`: marks for the centre and the rate when they changed, then the settings for the readers.
    fn in_force(&mut self, now: Settings, desired: &mut Settings) {
        if now.center_hz != desired.center_hz {
            self.mark(MarkKind::Retune {
                center_hz: now.center_hz,
            });
        }
        if now.sample_rate != desired.sample_rate {
            self.mark(MarkKind::Rate {
                sample_rate: now.sample_rate,
            });
        }
        *desired = now.clone();
        if let Ok(mut g) = self.shared.settings.lock() {
            *g = now;
        }
    }

    /// The device is gone: the changes it had not answered are not in force.
    fn unanswered(&mut self, waiting: &mut VecDeque<(u64, Command)>) {
        for (id, c) in waiting.drain(..) {
            let gone = DeviceError::Other("the receiver was lost before it answered".to_string());
            self.answer(id, c, Err(gone));
        }
    }

    fn started(&mut self, s: &Settings) {
        self.mark(MarkKind::Rate {
            sample_rate: s.sample_rate,
        });
        self.mark(MarkKind::Retune {
            center_hz: s.center_hz,
        });
    }
}

fn note_error(shared: &Shared, text: String) {
    if let Ok(mut g) = shared.last_fault.lock() {
        g.clone_from(&text);
    }
    if let Ok(mut g) = shared.last_error.lock() {
        *g = text;
    }
}

fn sleep_unless_stopped(shared: &Shared, total: Duration) {
    let step = Duration::from_millis(10);
    let mut left = total;
    while !left.is_zero() && !shared.stop.load(Ordering::Relaxed) {
        let d = left.min(step);
        std::thread::sleep(d);
        left -= d;
    }
}

fn run(
    mut factory: DeviceFactory,
    mut desired: Settings,
    cfg: ReceiverConfig,
    mut out: Out,
    mut cmds: rtrb::Consumer<(u64, Command)>,
) {
    let shared = out.shared.clone();
    let mut backoff = Backoff::new(cfg.reconnect_min, cfg.reconnect_max);
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); cfg.block_frames.max(1)];
    let mut first = true;
    // changes a device that answers late has not answered yet
    let mut waiting: VecDeque<(u64, Command)> = VecDeque::new();
    'outer: loop {
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if !first {
            sleep_unless_stopped(&shared, backoff.next_delay());
            if shared.stop.load(Ordering::Relaxed) {
                break;
            }
        }
        first = false;
        out.unanswered(&mut waiting);
        out.state(LinkState::Connecting);
        let mut dev = match factory() {
            // nobody wants it any more: it is not started, only closed
            Ok(_) if shared.stop.load(Ordering::Relaxed) => break,
            Ok(d) => d,
            Err(e) => {
                note_error(&shared, e.to_string());
                out.state(LinkState::Reconnecting);
                continue;
            }
        };
        match dev.start(&desired) {
            Ok(actual) => {
                desired = actual.clone();
                if let Ok(mut g) = shared.settings.lock() {
                    *g = actual.clone();
                }
                out.started(&actual);
            }
            Err(e) => {
                note_error(&shared, e.to_string());
                dev.stop();
                out.state(LinkState::Reconnecting);
                continue;
            }
        }
        let mut timeouts = 0u32;
        loop {
            if shared.stop.load(Ordering::Relaxed) {
                dev.stop();
                break 'outer;
            }
            while let Ok((id, cmd)) = cmds.pop() {
                match dev.apply(&cmd) {
                    Ok(now) => {
                        out.in_force(now, &mut desired);
                        if dev.answers_late() {
                            waiting.push_back((id, cmd));
                        } else {
                            out.answer(id, cmd, Ok(()));
                        }
                    }
                    Err(e) => out.answer(id, cmd, Err(e)),
                }
            }
            while let Some(late) = dev.late_answer() {
                let result = match late {
                    LateAnswer::Settings(now) => {
                        out.in_force(now, &mut desired);
                        continue;
                    }
                    LateAnswer::Applied(now) => {
                        out.in_force(now, &mut desired);
                        Ok(())
                    }
                    LateAnswer::Refused(e) => Err(e),
                };
                if let Some((id, cmd)) = waiting.pop_front() {
                    out.answer(id, cmd, result);
                }
            }
            match dev.read(&mut buf) {
                Ok(0) => std::thread::yield_now(), // an answer waits
                Ok(n) => {
                    timeouts = 0;
                    backoff.reset();
                    out.delivers();
                    let block = &buf[..n.min(buf.len())];
                    let peak = block
                        .iter()
                        .fold(0.0f32, |p, &(i, q)| p.max(i.abs()).max(q.abs()));
                    shared.counters.note_peak(peak);
                    out.push(block);
                }
                Err(DeviceError::Overflow { lost }) => {
                    shared.counters.overflows.fetch_add(1, Ordering::Relaxed);
                    shared
                        .counters
                        .lost_frames
                        .fetch_add(lost.unwrap_or(0), Ordering::Relaxed);
                    out.mark(MarkKind::Gap { lost });
                }
                Err(DeviceError::Timeout) => {
                    shared.counters.timeouts.fetch_add(1, Ordering::Relaxed);
                    timeouts += 1;
                    if timeouts >= TIMEOUT_LIMIT {
                        out.state(LinkState::NotResponding);
                    }
                    std::thread::yield_now();
                }
                Err(DeviceError::EndOfStream) => {
                    dev.stop();
                    out.state(LinkState::Ended);
                    break 'outer;
                }
                Err(e) => {
                    note_error(&shared, e.to_string());
                    dev.stop();
                    shared.counters.reconnects.fetch_add(1, Ordering::Relaxed);
                    out.mark(MarkKind::Gap { lost: None });
                    out.state(LinkState::Reconnecting);
                    continue 'outer;
                }
            }
        }
    }
    out.unanswered(&mut waiting);
    out.state(LinkState::Ended);
}

impl Receiver {
    /// Starts the device thread: `factory` opens the device (again after each loss), `settings` is what to ask for.
    pub fn spawn(
        factory: DeviceFactory,
        settings: Settings,
        cfg: ReceiverConfig,
    ) -> Result<Receiver, SdrError> {
        if cfg.ring_frames == 0 || cfg.block_frames == 0 || cfg.mark_capacity == 0 {
            return Err(SdrError::Config(
                "ring, block and marker queue sizes must be above 0".to_string(),
            ));
        }
        let lossless = cfg.lossless;
        let (fp, fc) = rtrb::RingBuffer::new(cfg.ring_frames);
        let (mp, mc) = rtrb::RingBuffer::new(cfg.mark_capacity);
        let (cp, cc) = rtrb::RingBuffer::new(32);
        let (ap, ac) = rtrb::RingBuffer::new(ANSWERS_KEPT);
        let shared = Arc::new(Shared {
            counters: Counters::default(),
            stop: AtomicBool::new(false),
            state: AtomicU8::new(LinkState::Connecting.code()),
            settings: Mutex::new(settings.clone()),
            last_error: Mutex::new(String::new()),
            last_fault: Mutex::new(String::new()),
        });
        let out = Out {
            frames: fp,
            marks: mp,
            answers: ap,
            pushed: 0,
            shared: shared.clone(),
            lossless,
            last_state: None,
            ran: false,
            gap: None,
        };
        let join = std::thread::Builder::new()
            .name("sdr-device".to_string())
            .spawn(move || run(factory, settings, cfg, out, cc))
            .map_err(|e| SdrError::Thread(e.to_string()))?;
        Ok(Receiver {
            frames: fc,
            marks: mc,
            commands: cp,
            answers: ac,
            asked: 0,
            shared,
            popped: 0,
            lossless,
            join: Some(join),
        })
    }

    /// Hands over what has arrived, in order: frames (at most `max_frames`) and the markers between them. Returns the
    /// number of frames given. A marker comes exactly before the frame it applies to.
    pub fn drain(&mut self, max_frames: usize, mut sink: impl FnMut(Piece<'_>)) -> usize {
        let mut given = 0usize;
        loop {
            // the frames that are there are counted BEFORE the markers are looked at: the device pushes a marker before the frames
            // it applies to, so a marker that comes later than this count cannot hide behind frames already counted
            let available = self.frames.slots();
            let next_mark = self.marks.peek().ok().copied();
            if let Some(m) = next_mark {
                if m.at_frame <= self.popped {
                    let _ = self.marks.pop();
                    sink(Piece::Mark(m));
                    continue;
                }
            }
            if given >= max_frames {
                return given;
            }
            let until_mark = next_mark.map_or(u64::MAX, |m| m.at_frame - self.popped);
            let n = (max_frames - given)
                .min(available)
                .min(usize::try_from(until_mark).unwrap_or(usize::MAX));
            if n == 0 {
                return given;
            }
            if let Ok(chunk) = self.frames.read_chunk(n) {
                let (a, b) = chunk.as_slices();
                if !a.is_empty() {
                    sink(Piece::Frames(a));
                }
                if !b.is_empty() {
                    sink(Piece::Frames(b));
                }
                chunk.commit_all();
            }
            self.popped += n as u64;
            given += n;
        }
    }

    /// Sends a change to the device thread (applied between reads). Returns the number its [`CommandAnswer`] will carry.
    pub fn command(&mut self, c: Command) -> Result<u64, SdrError> {
        if self.commands.is_abandoned() {
            return Err(SdrError::Stopped);
        }
        let id = self.asked + 1;
        self.commands
            .push((id, c))
            .map_err(|_| SdrError::QueueFull)?;
        self.asked = id;
        Ok(id)
    }

    /// The next answer to a change, in the order the device gave them. It has its place in the stream: it is held back until
    /// [`Self::drain`] has given the frames and the marks before it, so the mark of a retune always comes before its answer.
    pub fn take_answer(&mut self) -> Option<CommandAnswer> {
        let (at_frame, _) = self.answers.peek().ok()?;
        // looked at after the answer: the device pushes the marks before it, so none of them can be missed here
        let mark_waits = self.marks.peek().is_ok_and(|m| m.at_frame <= *at_frame);
        if *at_frame > self.popped || mark_waits {
            return None;
        }
        self.answers.pop().ok().map(|(_, a)| a)
    }

    /// Frames handed over so far.
    pub fn stream_frame(&self) -> u64 {
        self.popped
    }

    /// Frames in the ring that [`Self::drain`] has not taken yet.
    pub fn waiting_frames(&self) -> usize {
        self.frames.slots()
    }

    /// Whether the source waits for its reader and loses nothing (a file): such a receiver is never late in real time.
    pub fn is_lossless(&self) -> bool {
        self.lossless
    }

    /// The state of the link.
    pub fn link_state(&self) -> LinkState {
        LinkState::from_code(self.shared.state.load(Ordering::Relaxed))
    }

    /// The counters.
    pub fn counters(&self) -> &Counters {
        &self.shared.counters
    }

    /// The settings the device reported last.
    pub fn settings(&self) -> Settings {
        self.shared
            .settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// The text of the last error of the device (empty when none).
    pub fn last_error(&self) -> String {
        self.shared
            .last_error
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

/// A cloneable read-only view of a running [`Receiver`] (counters, link, settings, last error), for a display thread when the
/// receiver itself has moved into the engine's audio source.
#[derive(Clone)]
pub struct Monitor(Arc<Shared>);

impl Monitor {
    /// The counters.
    pub fn counters(&self) -> &Counters {
        &self.0.counters
    }

    /// The state of the link.
    pub fn link_state(&self) -> LinkState {
        LinkState::from_code(self.0.state.load(Ordering::Relaxed))
    }

    /// The settings the device reported last.
    pub fn settings(&self) -> Settings {
        self.0
            .settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// The text of the last error of the device (empty when none).
    pub fn last_error(&self) -> String {
        self.0
            .last_error
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl Monitor {
    /// As [`Self::last_error`] without the refused changes, which do not disturb the stream: why it stopped or stutters.
    pub fn last_fault(&self) -> String {
        self.0
            .last_fault
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl Receiver {
    /// A cloneable view of this receiver's counters and state.
    pub fn monitor(&self) -> Monitor {
        Monitor(Arc::clone(&self.shared))
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let Some(thread) = self.join.take() else {
            return;
        };
        let since = Instant::now();
        while !thread.is_finished() && since.elapsed() < CLOSE_WAIT {
            std::thread::sleep(Duration::from_millis(1));
        }
        if thread.is_finished() {
            let _ = thread.join();
            return;
        }
        let ending = Ending::new();
        let _ = std::thread::Builder::new()
            .name("sdr-receiver-closer".to_string())
            .spawn(move || {
                let _ = thread.join();
                drop(ending);
            });
    }
}
