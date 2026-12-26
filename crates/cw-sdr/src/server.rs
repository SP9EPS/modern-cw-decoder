//! The helper side of CWIQ/1 (T44.3): reads request lines, runs a [`Receiver`] on the device the host opens, and
//! writes data, markers and replies.

use crate::proto::{
    encode_data, encode_mark, encode_text, DeviceEntry, FrameKind, Hello, Reply, Request,
    SampleFormat, WireError, MAX_DATA_FRAMES, MAX_LINE, PROTO,
};
use crate::{
    Command, DeviceError, DeviceFactory, IqDevice, Piece, Receiver, ReceiverConfig, Settings,
};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the helper offers: the list of devices and a way to open one. `open` is called again after each loss of the
/// device, from the device thread.
pub trait Host: Send {
    /// The devices that can be opened now.
    fn list(&mut self) -> Vec<DeviceEntry>;
    /// Opens the device with this label (not yet streaming).
    fn open(&mut self, label: &str) -> Result<Box<dyn IqDevice>, DeviceError>;
    /// Why the settings of an open stream cannot be changed at all; `set` requests then get this as their error
    /// instead of being handed to the device. `None` (the default): changes go to the device.
    fn fixed_settings(&self) -> Option<String> {
        None
    }
}

/// How long `open` waits for the device to start before it answers with an error.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// How long a `set` waits for the device before it is answered with an error. The stream goes on meanwhile.
const SET_WAIT: Duration = Duration::from_secs(5);

/// Unanswered requests after which no more are read until the first of them is answered.
const MAX_WAITING: usize = 64;

/// A request whose answer waits for the device, or for the answers of the requests before it.
struct Waiting {
    /// The changes the device has not answered yet (the numbers of [`Receiver::command`]).
    ids: Vec<u64>,
    /// The answer when it is known already; `None`: "done", with the settings in force then.
    reply: Option<Reply>,
    since: Instant,
}

impl Waiting {
    fn ready(reply: Reply) -> Waiting {
        Waiting {
            ids: Vec::new(),
            reply: Some(reply),
            since: Instant::now(),
        }
    }
}

fn refusal(message: impl Into<String>) -> Reply {
    Reply::Error {
        message: message.into(),
    }
}

/// Takes the answers of the device and writes the replies that are complete, in the order of the requests.
fn answer_waiting<W: Write>(
    waiting: &mut VecDeque<Waiting>,
    stream: &mut Option<(Receiver, SampleFormat)>,
    output: &mut W,
    buf: &mut Vec<u8>,
) -> Result<(), WireError> {
    if let Some((rx, _)) = stream.as_mut() {
        while let Some(a) = rx.take_answer() {
            // an answer that came after its request was given up belongs to no request
            if let Some(w) = waiting.iter_mut().find(|w| w.ids.contains(&a.id)) {
                w.ids.retain(|id| *id != a.id);
                if let (Err(why), None) = (a.result, &w.reply) {
                    w.reply = Some(refusal(why));
                }
            }
        }
    }
    while let Some(w) = waiting.front_mut() {
        if !w.ids.is_empty() {
            if w.since.elapsed() < SET_WAIT {
                return Ok(());
            }
            w.reply = Some(refusal("the device did not answer in time"));
        }
        let r = w.reply.take().unwrap_or_else(|| Reply::Ok {
            settings: stream.as_ref().map(|(rx, _)| rx.settings()),
        });
        waiting.pop_front();
        reply(output, buf, &r)?;
    }
    Ok(())
}

/// Reads request lines of at most [`MAX_LINE`] bytes; a longer line is skipped to its end and reported as an error.
fn read_lines<R: BufRead>(mut input: R, tx: &mpsc::SyncSender<Result<Request, String>>) {
    let mut line: Vec<u8> = Vec::with_capacity(MAX_LINE + 1);
    let mut skipping = false;
    loop {
        let (consumed, done) = {
            let chunk = match input.fill_buf() {
                Ok([]) | Err(_) => return,
                Ok(c) => c,
            };
            match chunk.iter().position(|&b| b == b'\n') {
                Some(pos) => {
                    if !skipping {
                        line.extend_from_slice(&chunk[..pos.min(MAX_LINE + 1 - line.len())]);
                    }
                    (pos + 1, true)
                }
                None => {
                    if !skipping {
                        let room = (MAX_LINE + 1).saturating_sub(line.len());
                        line.extend_from_slice(&chunk[..chunk.len().min(room)]);
                        if line.len() > MAX_LINE {
                            skipping = true;
                        }
                    }
                    (chunk.len(), false)
                }
            }
        };
        input.consume(consumed);
        if done {
            let result = if skipping || line.len() > MAX_LINE {
                Err("request line is too long".to_string())
            } else {
                match std::str::from_utf8(&line) {
                    Ok(t) if t.trim().is_empty() => {
                        line.clear();
                        continue;
                    }
                    Ok(t) => Request::parse(t.trim_end_matches('\r')).map_err(|e| e.to_string()),
                    Err(_) => Err("request is not UTF-8".to_string()),
                }
            };
            if tx.send(result).is_err() {
                return;
            }
            line.clear();
            skipping = false;
        }
    }
}

fn send<W: Write>(w: &mut W, buf: &mut Vec<u8>) -> Result<(), WireError> {
    if buf.is_empty() {
        return Ok(());
    }
    let r = w.write_all(buf).and_then(|()| w.flush());
    buf.clear();
    r.map_err(|e| WireError::Io(e.to_string()))
}

fn reply<W: Write>(w: &mut W, buf: &mut Vec<u8>, r: &Reply) -> Result<(), WireError> {
    encode_text(buf, FrameKind::Reply, &r.to_text());
    send(w, buf)
}

/// Serves one client until the request stream ends or writing fails. `input` is read by a thread of its own.
pub fn serve<R, W, H>(
    input: R,
    mut output: W,
    host: H,
    helper_name: &str,
    cfg: ReceiverConfig,
) -> Result<(), WireError>
where
    R: BufRead + Send + 'static,
    W: Write,
    H: Host + 'static,
{
    let host = Arc::new(Mutex::new(host));
    let (tx, rx) = mpsc::sync_channel::<Result<Request, String>>(16);
    let reader = std::thread::Builder::new()
        .name("sdr-requests".to_string())
        .spawn(move || read_lines(input, &tx))
        .map_err(|e| WireError::Io(e.to_string()))?;
    let mut buf: Vec<u8> = Vec::with_capacity(MAX_DATA_FRAMES * 8 + 64);
    let hello = Hello {
        proto: PROTO.to_string(),
        helper: helper_name.to_string(),
    };
    encode_text(
        &mut buf,
        FrameKind::Hello,
        &serde_json::to_string(&hello).unwrap_or_default(),
    );
    send(&mut output, &mut buf)?;

    let mut stream: Option<(Receiver, SampleFormat)> = None;
    let mut waiting: VecDeque<Waiting> = VecDeque::new();
    let mut ended = false;
    let result = loop {
        // requests
        while waiting.len() < MAX_WAITING {
            match rx.try_recv() {
                Ok(Err(msg)) => {
                    waiting.push_back(Waiting::ready(refusal(msg)));
                }
                Ok(Ok(req)) => {
                    if let Err(e) = handle(
                        req,
                        &host,
                        &cfg,
                        &mut stream,
                        &mut waiting,
                        &mut output,
                        &mut buf,
                    ) {
                        break_with(&mut ended, e);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
        if ended {
            // what is known is still said (the requests may have ended on purpose, the reader not)
            let _ = answer_waiting(&mut waiting, &mut stream, &mut output, &mut buf);
            break Ok(());
        }
        // data and markers
        let mut idle = true;
        if let Some((receiver, format)) = stream.as_mut() {
            let mut sent = receiver.stream_frame();
            let mut pending: Vec<crate::Frame> = Vec::new();
            let flush_frames =
                |pending: &mut Vec<crate::Frame>, sent: &mut u64, buf: &mut Vec<u8>| {
                    if !pending.is_empty() {
                        encode_data(buf, *sent, *format, pending);
                        *sent += pending.len() as u64;
                        pending.clear();
                    }
                };
            let n = receiver.drain(MAX_DATA_FRAMES * 4, |p| match p {
                Piece::Frames(f) => {
                    let mut rest = f;
                    while !rest.is_empty() {
                        rest = fill_block(&mut pending, rest);
                        if pending.len() >= MAX_DATA_FRAMES {
                            flush_frames(&mut pending, &mut sent, &mut buf);
                        }
                    }
                }
                Piece::Mark(m) => {
                    flush_frames(&mut pending, &mut sent, &mut buf);
                    encode_mark(&mut buf, &m);
                }
            });
            flush_frames(&mut pending, &mut sent, &mut buf);
            idle = n == 0 && buf.is_empty();
            if let Err(e) = send(&mut output, &mut buf) {
                break Err(e);
            }
        }
        // after the data: the marks that belong to an answer go before it
        if let Err(e) = answer_waiting(&mut waiting, &mut stream, &mut output, &mut buf) {
            break Err(e);
        }
        if idle {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    drop(stream);
    drop(rx);
    let _ = reader; // blocked on the input; it ends when the input does (not joined: the input may never close)
    result
}

/// Moves frames from `from` into `block` until it holds [`MAX_DATA_FRAMES`], the most one data frame carries, and returns the
/// ones left. The ring hands its frames over in two pieces where it wraps, so a block often starts partly filled.
fn fill_block<'a>(block: &mut Vec<crate::Frame>, from: &'a [crate::Frame]) -> &'a [crate::Frame] {
    let room = MAX_DATA_FRAMES.saturating_sub(block.len());
    let (now, rest) = from.split_at(room.min(from.len()));
    block.extend_from_slice(now);
    rest
}

fn break_with(ended: &mut bool, _e: WireError) {
    *ended = true;
}

fn handle<W: Write, H: Host + 'static>(
    req: Request,
    host: &Arc<Mutex<H>>,
    cfg: &ReceiverConfig,
    stream: &mut Option<(Receiver, SampleFormat)>,
    waiting: &mut VecDeque<Waiting>,
    output: &mut W,
    buf: &mut Vec<u8>,
) -> Result<(), WireError> {
    if matches!(req, Request::Close | Request::Open { .. }) {
        // the stream ends here, and with it the changes the device has not answered
        for w in waiting.iter_mut().filter(|w| !w.ids.is_empty()) {
            w.ids.clear();
            w.reply = Some(refusal("the stream was closed"));
        }
        answer_waiting(waiting, stream, output, buf)?;
    }
    match req {
        Request::List => {
            let mut devices = host.lock().map(|mut h| h.list()).unwrap_or_default();
            devices.truncate(crate::proto::MAX_DEVICES);
            waiting.push_back(Waiting::ready(Reply::List { devices }));
            Ok(())
        }
        Request::Close => {
            *stream = None;
            reply(output, buf, &Reply::Ok { settings: None })
        }
        Request::Open {
            device,
            center_hz,
            sample_rate,
            format,
            gain_db,
            agc,
            antenna,
        } => {
            *stream = None;
            let settings = Settings {
                center_hz,
                sample_rate,
                gain_db,
                agc: agc.unwrap_or(false),
                antenna,
            };
            let h = host.clone();
            let label = device.clone();
            let factory: DeviceFactory = Box::new(move || match h.lock() {
                Ok(mut g) => g.open(&label),
                Err(_) => Err(DeviceError::Other(
                    "the device host is not available".to_string(),
                )),
            });
            let receiver = match Receiver::spawn(factory, settings, cfg.clone()) {
                Ok(r) => r,
                Err(e) => {
                    return reply(
                        output,
                        buf,
                        &Reply::Error {
                            message: e.to_string(),
                        },
                    )
                }
            };
            let t0 = Instant::now();
            let outcome = loop {
                match receiver.link_state() {
                    crate::LinkState::Running => break Ok(()),
                    crate::LinkState::Reconnecting | crate::LinkState::Ended => {
                        break Err(receiver.last_error());
                    }
                    _ => {}
                }
                if t0.elapsed() > OPEN_WAIT {
                    break Err("the device did not start in time".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            match outcome {
                Ok(()) => {
                    let settings = receiver.settings();
                    *stream = Some((receiver, format.unwrap_or(SampleFormat::Cs16)));
                    reply(
                        output,
                        buf,
                        &Reply::Opened {
                            name: device,
                            settings,
                        },
                    )
                }
                Err(m) => reply(
                    output,
                    buf,
                    &Reply::Error {
                        message: if m.is_empty() {
                            "cannot open the device".into()
                        } else {
                            m
                        },
                    },
                ),
            }
        }
        Request::Set {
            center_hz,
            sample_rate,
            gain_db,
            agc,
            antenna,
        } => {
            let Some((rx, _)) = stream.as_mut() else {
                waiting.push_back(Waiting::ready(refusal("no device is open")));
                return Ok(());
            };
            if let Some(message) = host.lock().ok().and_then(|h| h.fixed_settings()) {
                waiting.push_back(Waiting::ready(refusal(message)));
                return Ok(());
            }
            let mut cmds = Vec::new();
            if let Some(v) = center_hz {
                cmds.push(Command::Retune(v));
            }
            if let Some(v) = sample_rate {
                cmds.push(Command::Rate(v));
            }
            if let Some(v) = gain_db {
                cmds.push(Command::Gain(v));
            }
            if let Some(v) = agc {
                cmds.push(Command::Agc(v));
            }
            if let Some(v) = antenna {
                cmds.push(Command::Antenna(v));
            }
            let mut w = Waiting {
                ids: Vec::new(),
                reply: None,
                since: Instant::now(),
            };
            for c in cmds {
                match rx.command(c) {
                    Ok(id) => w.ids.push(id),
                    Err(e) => {
                        w.reply = Some(refusal(e.to_string()));
                        break;
                    }
                }
            }
            waiting.push_back(w);
            Ok(())
        }
    }
}
