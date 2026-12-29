//! The client side of CWIQ/1 (T44.3): [`Remote`] talks to a helper over a byte stream, and [`RemoteDevice`] is an
//! [`IqDevice`] that streams from it, so a [`crate::Receiver`] can run on a helper process exactly as on a local device.
//!
//! A remote device is used once: after `stop` or a loss of the helper the caller makes a new connection (a new
//! helper process) and a new `RemoteDevice`, which is what the factory of the receiver does.

use crate::proto::{
    decode_data, decode_mark, read_frame, DeviceEntry, FrameKind, Hello, Reply, Request,
    SampleFormat, WireError, MAX_DATA_FRAMES,
};
use crate::{
    Command, DeviceError, DeviceInfo, Frame, IqDevice, LateAnswer, LinkState, Mark, MarkKind,
    Settings,
};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long the hello of the helper and each of its answers are waited for.
pub const REPLY_WAIT: Duration = Duration::from_secs(10);
/// How long one `read` waits for data before it reports a time-out.
const READ_WAIT: Duration = Duration::from_millis(100);
/// Frames the client keeps between the reading thread and the device thread (about 0.4 s at 2.4 MS/s).
const RING_FRAMES: usize = 1 << 20;

enum Event {
    Mark(Mark),
    Reply(Reply),
    Log(String),
    Closed(String),
}

/// How long a helper gets to end by itself after its stdin closes before it is killed.
pub const CHILD_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// The helpers of this process that were told to end and are not gone yet, and the receivers whose device still holds their thread.
static ENDING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Counts a helper or a receiver in [`ENDING`] until it is dropped.
pub(crate) struct Ending;

impl Ending {
    pub(crate) fn new() -> Ending {
        *ENDING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Ending
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        *ENDING.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        ENDING.1.notify_all();
    }
}

/// Waits until the helpers whose clients were dropped are gone, at most `limit`; returns whether they are. Dropping a [`Remote`] does not wait for
/// its helper, and a new helper that meets the old one may find the device taken.
pub fn wait_for_ended_helpers(limit: Duration) -> bool {
    let count = ENDING.0.lock().unwrap_or_else(PoisonError::into_inner);
    let (count, _) = ENDING
        .1
        .wait_timeout_while(count, limit, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *count == 0
}

/// A connection to a helper.
pub struct Remote {
    writer: Box<dyn Write + Send>,
    events: mpsc::Receiver<Event>,
    frames: rtrb::Consumer<Frame>,
    helper: String,
    last_log: String,
    stop: Arc<AtomicBool>,
    /// The helper process, when this client started it: closed and reaped (killed after a grace period) when the client is dropped.
    child: Option<std::process::Child>,
}

impl Remote {
    /// Hands the helper process to the client: dropping the client then waits for the helper to end (stdin closes) and kills it when it does
    /// not within [`CHILD_GRACE`], so that a stuck driver does not keep the device claimed and no zombie stays.
    pub fn with_child(mut self, child: std::process::Child) -> Remote {
        self.child = Some(child);
        self
    }

    /// The number of the helper process, when this client started it.
    pub fn child_id(&self) -> Option<u32> {
        self.child.as_ref().map(std::process::Child::id)
    }

    /// Ends the helper and waits until it is gone (dropping the client does not wait), so that the next one does not meet it.
    pub fn close(mut self) {
        let child = self.child.take();
        drop(self);
        if let Some(child) = child {
            reap(child);
        }
    }

    /// Waits for the hello of the helper, at most [`REPLY_WAIT`], and starts the thread that reads its messages.
    pub fn connect<R, W>(reader: R, writer: W) -> Result<Remote, WireError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        Remote::connect_within(reader, writer, REPLY_WAIT)
    }

    /// [`Remote::connect`] with another limit. After an error the reading thread ends with the stream: the caller ends the helper.
    pub fn connect_within<R, W>(
        mut reader: R,
        writer: W,
        limit: Duration,
    ) -> Result<Remote, WireError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (fp, fc) = rtrb::RingBuffer::new(RING_FRAMES);
        let (tx, rx) = mpsc::sync_channel::<Event>(1024);
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let (greet, greeted) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("sdr-client-rx".to_string())
            .spawn(move || {
                let hello = read_hello(&mut reader);
                let good = hello.is_ok();
                // nobody listens after the limit
                if greet.send(hello).is_ok() && good {
                    read_loop(reader, fp, tx, stop2);
                }
            })
            .map_err(|e| WireError::Io(e.to_string()))?;
        let hello = greeted.recv_timeout(limit).map_err(|e| match e {
            RecvTimeoutError::Timeout => {
                WireError::Io(format!("no greeting in {} s", limit.as_secs_f32()))
            }
            RecvTimeoutError::Disconnected => WireError::Eof,
        })??;
        Ok(Remote {
            writer: Box::new(writer),
            events: rx,
            frames: fc,
            helper: hello.helper,
            last_log: String::new(),
            stop,
            child: None,
        })
    }

    /// The last line of text the helper sent as a log (diagnostics; empty when none).
    pub fn last_log(&self) -> &str {
        &self.last_log
    }

    /// The name the helper gave itself.
    pub fn helper(&self) -> &str {
        &self.helper
    }

    fn send(&mut self, r: &Request) -> Result<(), WireError> {
        r.validate()?;
        self.writer
            .write_all(r.to_line().as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(|e| WireError::Io(e.to_string()))
    }

    /// Waits for the next reply, skipping logs and markers.
    fn wait_reply(&mut self, wait: Duration) -> Result<Reply, WireError> {
        let end = Instant::now() + wait;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Event::Reply(r)) => return Ok(r),
                Ok(Event::Closed(m)) => return Err(WireError::Io(m)),
                Ok(Event::Log(t)) => self.last_log = t,
                Ok(Event::Mark(_)) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(WireError::Io("the helper did not answer".to_string()))
                }
                Err(RecvTimeoutError::Disconnected) => return Err(WireError::Eof),
            }
        }
    }

    /// Asks the helper for its devices.
    pub fn list(&mut self) -> Result<Vec<DeviceEntry>, WireError> {
        self.send(&Request::List)?;
        match self.wait_reply(REPLY_WAIT)? {
            Reply::List { devices } => Ok(devices),
            Reply::Error { message } => Err(WireError::Invalid(message)),
            _ => Err(WireError::Malformed("unexpected reply to a list request")),
        }
    }

    /// Turns the connection into a device for the device with this label; `format` is the wire format of the samples.
    pub fn into_device(self, label: &str, format: SampleFormat) -> RemoteDevice {
        RemoteDevice {
            remote: Some(self),
            label: label.to_string(),
            name: label.to_string(),
            format,
            settings: None,
            delivered: 0,
            pending: None,
            closed: false,
            asked: VecDeque::new(),
            late: VecDeque::new(),
        }
    }
}

/// Waits for a helper whose stdin is closed to end; one that does not within [`CHILD_GRACE`] is killed.
fn reap(mut child: std::process::Child) {
    let end = Instant::now() + CHILD_GRACE;
    while Instant::now() < end {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(child) = self.child.take() {
            // off this thread: the helper ends when its stdin closes (the writer drops right after this); a wedged one is killed
            let ending = Ending::new();
            let _ = std::thread::Builder::new()
                .name("sdr-helper-reaper".to_string())
                .spawn(move || {
                    reap(child);
                    drop(ending);
                });
        }
    }
}

fn read_hello<R: Read>(reader: &mut R) -> Result<Hello, WireError> {
    let mut buf = Vec::new();
    if read_frame(reader, &mut buf)? != FrameKind::Hello {
        return Err(WireError::Malformed("the first frame is not a hello"));
    }
    let text = std::str::from_utf8(&buf).map_err(|_| WireError::Malformed("hello is not UTF-8"))?;
    Hello::parse(text)
}

fn read_loop<R: Read>(
    mut reader: R,
    mut frames: rtrb::Producer<Frame>,
    tx: mpsc::SyncSender<Event>,
    stop: Arc<AtomicBool>,
) {
    let mut buf: Vec<u8> = Vec::new();
    let mut scratch: Vec<Frame> = Vec::with_capacity(MAX_DATA_FRAMES);
    let mut expected = 0u64;
    let end = |tx: &mpsc::SyncSender<Event>, why: String| {
        let _ = tx.send(Event::Closed(why));
    };
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let kind = match read_frame(&mut reader, &mut buf) {
            Ok(k) => k,
            Err(e) => return end(&tx, e.to_string()),
        };
        match kind {
            FrameKind::Hello => return end(&tx, "a second hello".to_string()),
            FrameKind::Data => {
                let h = match decode_data(&buf, &mut scratch) {
                    Ok(h) => h,
                    Err(e) => return end(&tx, e.to_string()),
                };
                if h.first_frame != expected {
                    return end(
                        &tx,
                        format!(
                            "data starts at frame {}, expected {expected}",
                            h.first_frame
                        ),
                    );
                }
                expected += h.count as u64;
                let mut rest: &[Frame] = &scratch;
                while !rest.is_empty() {
                    let (done, left) = frames.push_partial_slice(rest);
                    rest = left;
                    if !rest.is_empty() {
                        if stop.load(Ordering::Relaxed) || frames.is_abandoned() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let _ = done;
                }
            }
            FrameKind::Mark => match decode_mark(&buf) {
                Ok(m) => {
                    if m.at_frame > expected {
                        return end(&tx, "a marker points past the data received".to_string());
                    }
                    if tx.send(Event::Mark(m)).is_err() {
                        return;
                    }
                }
                Err(e) => return end(&tx, e.to_string()),
            },
            FrameKind::Reply => {
                let parsed = std::str::from_utf8(&buf)
                    .map_err(|_| WireError::Malformed("reply is not UTF-8"))
                    .and_then(Reply::parse);
                match parsed {
                    Ok(r) => {
                        if tx.send(Event::Reply(r)).is_err() {
                            return;
                        }
                    }
                    Err(e) => return end(&tx, e.to_string()),
                }
            }
            FrameKind::Log => {
                let text: String = String::from_utf8_lossy(&buf)
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect();
                if tx.send(Event::Log(text)).is_err() {
                    return;
                }
            }
        }
    }
}

/// A helper's device as an [`IqDevice`].
pub struct RemoteDevice {
    remote: Option<Remote>,
    label: String,
    name: String,
    format: SampleFormat,
    settings: Option<Settings>,
    /// Frames handed to the reader so far (the stream position markers refer to).
    delivered: u64,
    pending: Option<Mark>,
    closed: bool,
    /// Changes the helper has not answered yet.
    asked: VecDeque<Command>,
    /// Answers the receiver has not taken yet.
    late: VecDeque<LateAnswer>,
}

/// Takes the reply to the oldest unanswered change: the settings in force after it, or the refusal. The centre and the rate are not
/// taken from here: their markers say from which frame they hold.
fn answer_of(reply: Reply, command: &Command, now: &mut Settings) -> Option<LateAnswer> {
    match reply {
        Reply::Ok {
            settings: Some(real),
        } => {
            now.gain_db = real.gain_db;
            now.agc = real.agc;
            now.antenna = real.antenna;
        }
        // a helper of an older version: it does not say, so the value asked for has to do
        Reply::Ok { settings: None } => match command {
            Command::Retune(_) | Command::Rate(_) => {}
            Command::Gain(v) => now.gain_db = Some(*v),
            Command::Agc(v) => now.agc = *v,
            Command::Antenna(v) => now.antenna = Some(v.clone()),
        },
        Reply::Error { message } => {
            return Some(LateAnswer::Refused(DeviceError::Refused(message)))
        }
        _ => return None,
    }
    Some(LateAnswer::Applied(now.clone()))
}

impl IqDevice for RemoteDevice {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: self.name.clone(),
            sample_rates: Vec::new(),
            center_range_hz: (0.0, crate::proto::MAX_CENTER_HZ),
        }
    }

    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        if self.settings.is_some() {
            return Err(DeviceError::Other(
                "a remote device is started once".to_string(),
            ));
        }
        let Some(remote) = self.remote.as_mut() else {
            return Err(DeviceError::Disconnected);
        };
        let req = Request::Open {
            device: self.label.clone(),
            center_hz: s.center_hz,
            sample_rate: s.sample_rate,
            format: Some(self.format),
            gain_db: s.gain_db,
            agc: Some(s.agc),
            antenna: s.antenna.clone(),
        };
        remote
            .send(&req)
            .map_err(|e| DeviceError::Other(e.to_string()))?;
        match remote.wait_reply(REPLY_WAIT) {
            Ok(Reply::Opened { name, settings }) => {
                self.name = name;
                self.settings = Some(settings.clone());
                Ok(settings)
            }
            Ok(Reply::Error { message }) => Err(DeviceError::Other(message)),
            Ok(_) => Err(DeviceError::Other("unexpected reply to open".to_string())),
            Err(WireError::Io(_) | WireError::Eof) => Err(DeviceError::Disconnected),
            Err(e) => Err(DeviceError::Other(e.to_string())),
        }
    }

    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let Some(remote) = self.remote.as_mut() else {
            return Err(DeviceError::Disconnected);
        };
        let t0 = Instant::now();
        loop {
            if let Some(m) = self.pending {
                if m.at_frame <= self.delivered {
                    self.pending = None;
                    match m.kind {
                        MarkKind::Gap { lost } => return Err(DeviceError::Overflow { lost }),
                        MarkKind::State(LinkState::NotResponding) => {
                            return Err(DeviceError::Timeout)
                        }
                        MarkKind::State(LinkState::Reconnecting) => {
                            return Err(DeviceError::Other(
                                "the helper lost the device".to_string(),
                            ))
                        }
                        MarkKind::State(LinkState::Ended) => return Err(DeviceError::EndOfStream),
                        MarkKind::Retune { center_hz } => {
                            if let Some(now) = self.settings.as_mut() {
                                if now.center_hz != center_hz {
                                    now.center_hz = center_hz;
                                    self.late.push_back(LateAnswer::Settings(now.clone()));
                                    return Ok(0);
                                }
                            }
                            continue;
                        }
                        MarkKind::Rate { sample_rate } => {
                            if let Some(now) = self.settings.as_mut() {
                                if now.sample_rate != sample_rate {
                                    now.sample_rate = sample_rate;
                                    self.late.push_back(LateAnswer::Settings(now.clone()));
                                    return Ok(0);
                                }
                            }
                            continue;
                        }
                        MarkKind::State(_) | MarkKind::Back { .. } => continue,
                    }
                }
            }
            // events first: the reading thread sends a marker before it pushes the frames that follow it
            if self.pending.is_none() && !self.closed {
                match remote.events.try_recv() {
                    Ok(Event::Mark(m)) => {
                        self.pending = Some(m);
                        continue;
                    }
                    Ok(Event::Closed(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                        // the frames that arrived before the end are still delivered
                        self.closed = true;
                    }
                    Ok(Event::Log(t)) => {
                        remote.last_log = t;
                        continue;
                    }
                    Ok(Event::Reply(r)) => {
                        if let (Some(c), Some(now)) =
                            (self.asked.pop_front(), self.settings.as_mut())
                        {
                            if let Some(a) = answer_of(r, &c, now) {
                                self.late.push_back(a);
                                return Ok(0);
                            }
                        }
                        continue;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            let limit = self.pending.map_or(usize::MAX, |m| {
                usize::try_from(m.at_frame - self.delivered).unwrap_or(usize::MAX)
            });
            let want = out.len().min(limit);
            let avail = remote.frames.slots().min(want);
            if avail > 0 {
                if let Ok(chunk) = remote.frames.read_chunk(avail) {
                    let (a, b) = chunk.as_slices();
                    out[..a.len()].copy_from_slice(a);
                    out[a.len()..a.len() + b.len()].copy_from_slice(b);
                    chunk.commit_all();
                    self.delivered += avail as u64;
                    return Ok(avail);
                }
            }
            if self.closed {
                return Err(DeviceError::Disconnected);
            }
            if t0.elapsed() >= READ_WAIT {
                return Err(DeviceError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn apply(&mut self, command: &Command) -> Result<Settings, DeviceError> {
        let (Some(remote), Some(now)) = (self.remote.as_mut(), self.settings.as_ref()) else {
            return Err(DeviceError::Disconnected);
        };
        let mut req = Request::Set {
            center_hz: None,
            sample_rate: None,
            gain_db: None,
            agc: None,
            antenna: None,
        };
        if let Request::Set {
            center_hz,
            sample_rate,
            gain_db,
            agc,
            antenna,
        } = &mut req
        {
            match command {
                Command::Retune(v) => *center_hz = Some(*v),
                Command::Rate(v) => *sample_rate = Some(*v),
                Command::Gain(v) => *gain_db = Some(*v),
                Command::Agc(v) => *agc = Some(*v),
                Command::Antenna(v) => *antenna = Some(v.clone()),
            }
        }
        remote.send(&req).map_err(|e| match e {
            WireError::Invalid(m) => DeviceError::Refused(m),
            other => DeviceError::Other(other.to_string()),
        })?;
        // the helper answers later: until then nothing has changed
        self.asked.push_back(command.clone());
        Ok(now.clone())
    }

    fn answers_late(&self) -> bool {
        true
    }

    fn late_answer(&mut self) -> Option<LateAnswer> {
        self.late.pop_front()
    }

    fn stop(&mut self) {
        if let Some(mut remote) = self.remote.take() {
            let _ = remote.send(&Request::Close);
        }
    }
}
