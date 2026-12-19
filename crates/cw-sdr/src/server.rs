//! The helper side of CWIQ/1 (T44.3): reads request lines, runs a [`Receiver`] on the device the host opens, and
//! writes data, markers and replies.

use crate::proto::{
    encode_data, encode_mark, encode_text, DeviceEntry, FrameKind, Hello, Reply, Request,
    SampleFormat, WireError, MAX_DATA_FRAMES, MAX_LINE, PROTO,
};
use crate::{
    Command, DeviceError, DeviceFactory, IqDevice, Piece, Receiver, ReceiverConfig, Settings,
};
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
}

/// How long `open` waits for the device to start before it answers with an error.
const OPEN_WAIT: Duration = Duration::from_secs(5);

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
    let mut ended = false;
    let result = loop {
        // requests
        loop {
            match rx.try_recv() {
                Ok(Err(msg)) => {
                    if let Err(e) = reply(&mut output, &mut buf, &Reply::Error { message: msg }) {
                        break_with(&mut ended, e);
                    }
                }
                Ok(Ok(req)) => {
                    if let Err(e) = handle(req, &host, &cfg, &mut stream, &mut output, &mut buf) {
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
                    for chunk in f.chunks(MAX_DATA_FRAMES) {
                        pending.extend_from_slice(chunk);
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
        if idle {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    drop(stream);
    drop(rx);
    let _ = reader; // blocked on the input; it ends when the input does (not joined: the input may never close)
    result
}

fn break_with(ended: &mut bool, _e: WireError) {
    *ended = true;
}

fn handle<W: Write, H: Host + 'static>(
    req: Request,
    host: &Arc<Mutex<H>>,
    cfg: &ReceiverConfig,
    stream: &mut Option<(Receiver, SampleFormat)>,
    output: &mut W,
    buf: &mut Vec<u8>,
) -> Result<(), WireError> {
    match req {
        Request::List => {
            let mut devices = host.lock().map(|mut h| h.list()).unwrap_or_default();
            devices.truncate(crate::proto::MAX_DEVICES);
            reply(output, buf, &Reply::List { devices })
        }
        Request::Close => {
            *stream = None;
            reply(output, buf, &Reply::Ok)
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
                return reply(
                    output,
                    buf,
                    &Reply::Error {
                        message: "no device is open".to_string(),
                    },
                );
            };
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
            for c in cmds {
                if let Err(e) = rx.command(c) {
                    return reply(
                        output,
                        buf,
                        &Reply::Error {
                            message: e.to_string(),
                        },
                    );
                }
            }
            reply(output, buf, &Reply::Ok)
        }
    }
}
