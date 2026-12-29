//! The wire format of CWIQ/1 (T44.3): binary frames from the helper to the client and JSON lines from the client to
//! the helper, over any byte stream (the pipes of a child process, a `Cursor` in tests).
//!
//! Everything read from the other side is untrusted: the sizes are checked before anything is allocated, numbers are
//! range-checked, strings are cut at fixed lengths, unknown fields are refused.

use crate::{Frame, LinkState, Mark, MarkKind, Settings};
use serde::{Deserialize, Serialize};
use std::io::Read;
use thiserror::Error;

/// Protocol name, sent in the hello of the helper.
pub const PROTO: &str = "CWIQ/1";
/// Largest payload of a frame from the helper (bytes).
pub const MAX_PAYLOAD: usize = 256 * 1024;
/// Longest request line (bytes, without the newline).
pub const MAX_LINE: usize = 4096;
/// Most frames in one data message.
pub const MAX_DATA_FRAMES: usize = 16_384;
/// Longest text field (device label, name, antenna, message) in bytes.
pub const MAX_TEXT: usize = 256;
/// Most devices in a list.
pub const MAX_DEVICES: usize = 64;
/// Highest centre frequency accepted (Hz).
pub const MAX_CENTER_HZ: f64 = 6.0e9;
/// Highest sample rate accepted (frames per second).
pub const MAX_SAMPLE_RATE: u32 = 100_000_000;

/// Errors of the wire format.
#[derive(Debug, Error)]
pub enum WireError {
    /// An I/O error (text of the error).
    #[error("i/o: {0}")]
    Io(String),
    /// The stream ended between frames.
    #[error("end of stream")]
    Eof,
    /// A payload larger than [`MAX_PAYLOAD`].
    #[error("payload of {0} bytes is too large")]
    Oversize(usize),
    /// An unknown frame type.
    #[error("unknown frame type {0}")]
    BadKind(u8),
    /// A payload that does not match its type.
    #[error("malformed frame: {0}")]
    Malformed(&'static str),
    /// A value out of range or a text that is too long.
    #[error("invalid value: {0}")]
    Invalid(String),
    /// JSON that does not parse.
    #[error("json: {0}")]
    Json(String),
}

/// The type byte of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    /// Greeting of the helper (JSON `{"proto":"CWIQ/1","helper":"..."}`), always the first frame.
    Hello,
    /// IQ frames.
    Data,
    /// A marker (gap, retune, rate, state).
    Mark,
    /// The answer to a request (JSON).
    Reply,
    /// A line of text from the helper (diagnostics).
    Log,
}

impl FrameKind {
    fn code(self) -> u8 {
        match self {
            FrameKind::Hello => 1,
            FrameKind::Data => 2,
            FrameKind::Mark => 3,
            FrameKind::Reply => 4,
            FrameKind::Log => 5,
        }
    }
    fn from_code(c: u8) -> Result<Self, WireError> {
        Ok(match c {
            1 => FrameKind::Hello,
            2 => FrameKind::Data,
            3 => FrameKind::Mark,
            4 => FrameKind::Reply,
            5 => FrameKind::Log,
            other => return Err(WireError::BadKind(other)),
        })
    }
}

/// How the samples travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleFormat {
    /// Two little-endian `i16` per frame (I, Q), full scale 32768.
    #[serde(rename = "cs16")]
    Cs16,
    /// Two little-endian `f32` per frame.
    #[serde(rename = "cf32")]
    Cf32,
}

impl SampleFormat {
    /// Bytes per frame.
    pub fn frame_bytes(self) -> usize {
        match self {
            SampleFormat::Cs16 => 4,
            SampleFormat::Cf32 => 8,
        }
    }
    fn code(self) -> u8 {
        match self {
            SampleFormat::Cs16 => 0,
            SampleFormat::Cf32 => 1,
        }
    }
    fn from_code(c: u8) -> Result<Self, WireError> {
        match c {
            0 => Ok(SampleFormat::Cs16),
            1 => Ok(SampleFormat::Cf32),
            _ => Err(WireError::Malformed("unknown sample format")),
        }
    }
}

fn put_header(out: &mut Vec<u8>, kind: FrameKind, len: usize) {
    out.push(kind.code());
    out.extend_from_slice(&(len as u32).to_le_bytes());
}

/// Appends a data message: the index of its first frame in the stream, the format and the samples.
/// `frames` must hold at most [`MAX_DATA_FRAMES`] frames (longer input is cut).
pub fn encode_data(out: &mut Vec<u8>, first_frame: u64, format: SampleFormat, frames: &[Frame]) {
    let frames = &frames[..frames.len().min(MAX_DATA_FRAMES)];
    put_header(
        out,
        FrameKind::Data,
        13 + frames.len() * format.frame_bytes(),
    );
    out.extend_from_slice(&first_frame.to_le_bytes());
    out.push(format.code());
    out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    match format {
        SampleFormat::Cs16 => {
            for &(i, q) in frames {
                out.extend_from_slice(&to_i16(i).to_le_bytes());
                out.extend_from_slice(&to_i16(q).to_le_bytes());
            }
        }
        SampleFormat::Cf32 => {
            for &(i, q) in frames {
                out.extend_from_slice(&i.to_le_bytes());
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
    }
}

fn to_i16(x: f32) -> i16 {
    (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

/// What the header of a data message says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataHeader {
    /// Index of the first frame in the stream.
    pub first_frame: u64,
    /// Sample format.
    pub format: SampleFormat,
    /// Number of frames.
    pub count: usize,
}

/// Decodes a data payload, appending the frames to `dst` (cleared first). Not-a-number and infinite samples of a
/// `cf32` message become 0.
pub fn decode_data(payload: &[u8], dst: &mut Vec<Frame>) -> Result<DataHeader, WireError> {
    dst.clear();
    if payload.len() < 13 {
        return Err(WireError::Malformed("data header is short"));
    }
    let first_frame = u64::from_le_bytes(
        payload[0..8]
            .try_into()
            .map_err(|_| WireError::Malformed("data header"))?,
    );
    let format = SampleFormat::from_code(payload[8])?;
    let count = u32::from_le_bytes(
        payload[9..13]
            .try_into()
            .map_err(|_| WireError::Malformed("data header"))?,
    ) as usize;
    if count > MAX_DATA_FRAMES {
        return Err(WireError::Invalid(format!("{count} frames in one message")));
    }
    let body = &payload[13..];
    if body.len() != count * format.frame_bytes() {
        return Err(WireError::Malformed(
            "data length does not match the frame count",
        ));
    }
    match format {
        SampleFormat::Cs16 => dst.extend(body.as_chunks::<4>().0.iter().map(|c| {
            (
                f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0,
                f32::from(i16::from_le_bytes([c[2], c[3]])) / 32768.0,
            )
        })),
        SampleFormat::Cf32 => dst.extend(body.as_chunks::<8>().0.iter().map(|c| {
            let f = |b: [u8; 4]| {
                let v = f32::from_le_bytes(b);
                if v.is_finite() {
                    v
                } else {
                    0.0
                }
            };
            (f([c[0], c[1], c[2], c[3]]), f([c[4], c[5], c[6], c[7]]))
        })),
    }
    Ok(DataHeader {
        first_frame,
        format,
        count,
    })
}

/// Appends a marker message. [`MarkKind::Back`] is not sent: the host measures the hour itself.
pub fn encode_mark(out: &mut Vec<u8>, mark: &Mark) {
    let mut p = Vec::with_capacity(18);
    p.extend_from_slice(&mark.at_frame.to_le_bytes());
    match mark.kind {
        MarkKind::Gap { lost } => {
            p.push(0);
            p.push(u8::from(lost.is_some()));
            p.extend_from_slice(&lost.unwrap_or(0).to_le_bytes());
        }
        MarkKind::Retune { center_hz } => {
            p.push(1);
            p.extend_from_slice(&center_hz.to_le_bytes());
        }
        MarkKind::Rate { sample_rate } => {
            p.push(2);
            p.extend_from_slice(&sample_rate.to_le_bytes());
        }
        MarkKind::State(s) => {
            p.push(3);
            p.push(match s {
                LinkState::Connecting => 0,
                LinkState::Running => 1,
                LinkState::NotResponding => 2,
                LinkState::Reconnecting => 3,
                LinkState::Ended => 4,
            });
        }
        MarkKind::Back { .. } => return,
    }
    put_header(out, FrameKind::Mark, p.len());
    out.extend_from_slice(&p);
}

/// Decodes a marker payload.
pub fn decode_mark(p: &[u8]) -> Result<Mark, WireError> {
    if p.len() < 9 {
        return Err(WireError::Malformed("marker is short"));
    }
    let at_frame = u64::from_le_bytes(
        p[0..8]
            .try_into()
            .map_err(|_| WireError::Malformed("marker"))?,
    );
    let body = &p[9..];
    let kind = match (p[8], body.len()) {
        (0, 9) => {
            let lost = u64::from_le_bytes(
                body[1..9]
                    .try_into()
                    .map_err(|_| WireError::Malformed("marker"))?,
            );
            MarkKind::Gap {
                lost: (body[0] != 0).then_some(lost),
            }
        }
        (1, 8) => {
            let hz = f64::from_le_bytes(
                body.try_into()
                    .map_err(|_| WireError::Malformed("marker"))?,
            );
            if !hz.is_finite() || !(0.0..=MAX_CENTER_HZ).contains(&hz) {
                return Err(WireError::Invalid(format!("centre frequency {hz}")));
            }
            MarkKind::Retune { center_hz: hz }
        }
        (2, 4) => {
            let r = u32::from_le_bytes(
                body.try_into()
                    .map_err(|_| WireError::Malformed("marker"))?,
            );
            if r == 0 || r > MAX_SAMPLE_RATE {
                return Err(WireError::Invalid(format!("sample rate {r}")));
            }
            MarkKind::Rate { sample_rate: r }
        }
        (3, 1) => MarkKind::State(match body[0] {
            0 => LinkState::Connecting,
            1 => LinkState::Running,
            2 => LinkState::NotResponding,
            3 => LinkState::Reconnecting,
            4 => LinkState::Ended,
            _ => return Err(WireError::Malformed("unknown link state")),
        }),
        _ => return Err(WireError::Malformed("unknown marker or wrong length")),
    };
    Ok(Mark { at_frame, kind })
}

/// Appends a frame with a text payload (hello, reply, log). The text is cut at [`MAX_PAYLOAD`] bytes.
pub fn encode_text(out: &mut Vec<u8>, kind: FrameKind, text: &str) {
    let mut end = text.len().min(MAX_PAYLOAD);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    put_header(out, kind, end);
    out.extend_from_slice(&text.as_bytes()[..end]);
}

/// Reads one frame into `buf` (replaced) and returns its type. `Err(Eof)` when the stream ends before the first byte of
/// a frame; an end in the middle of a frame is an I/O error. The payload size is checked before `buf` grows.
pub fn read_frame<R: Read>(r: &mut R, buf: &mut Vec<u8>) -> Result<FrameKind, WireError> {
    let mut h = [0u8; 5];
    let mut got = 0;
    while got < h.len() {
        match r.read(&mut h[got..]) {
            Ok(0) if got == 0 => return Err(WireError::Eof),
            Ok(0) => {
                return Err(WireError::Io(
                    "stream ended inside a frame header".to_string(),
                ))
            }
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(WireError::Io(e.to_string())),
        }
    }
    let kind = FrameKind::from_code(h[0])?;
    let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(WireError::Oversize(len));
    }
    buf.clear();
    buf.resize(len, 0);
    r.read_exact(buf)
        .map_err(|e| WireError::Io(e.to_string()))?;
    Ok(kind)
}

// ----- requests (client -> helper) and replies (helper -> client)

/// A request of the client: one JSON object per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    /// List the devices.
    List,
    /// Open a device and start the stream.
    Open {
        /// Device label from the list.
        device: String,
        /// Centre frequency (Hz).
        center_hz: f64,
        /// Sample rate (frames per second).
        sample_rate: u32,
        /// Sample format of the data messages (`cs16` when absent).
        #[serde(default)]
        format: Option<SampleFormat>,
        /// Gain (dB).
        #[serde(default)]
        gain_db: Option<f32>,
        /// AGC.
        #[serde(default)]
        agc: Option<bool>,
        /// Antenna.
        #[serde(default)]
        antenna: Option<String>,
    },
    /// Change settings of the open stream; absent fields stay as they are.
    Set {
        /// New centre frequency (Hz).
        #[serde(default)]
        center_hz: Option<f64>,
        /// New sample rate.
        #[serde(default)]
        sample_rate: Option<u32>,
        /// New gain (dB).
        #[serde(default)]
        gain_db: Option<f32>,
        /// New AGC state.
        #[serde(default)]
        agc: Option<bool>,
        /// New antenna.
        #[serde(default)]
        antenna: Option<String>,
    },
    /// Stop the stream and close the device.
    Close,
}

fn check_text(what: &str, t: &str) -> Result<(), WireError> {
    if t.len() > MAX_TEXT || t.chars().any(char::is_control) {
        return Err(WireError::Invalid(format!(
            "{what} is too long or has control characters"
        )));
    }
    Ok(())
}

fn check_center(hz: f64) -> Result<(), WireError> {
    if hz.is_finite() && (0.0..=MAX_CENTER_HZ).contains(&hz) {
        Ok(())
    } else {
        Err(WireError::Invalid(format!("centre frequency {hz}")))
    }
}

fn check_rate(r: u32) -> Result<(), WireError> {
    if r == 0 || r > MAX_SAMPLE_RATE {
        Err(WireError::Invalid(format!("sample rate {r}")))
    } else {
        Ok(())
    }
}

fn check_gain(g: f32) -> Result<(), WireError> {
    if g.is_finite() && (-100.0..=200.0).contains(&g) {
        Ok(())
    } else {
        Err(WireError::Invalid(format!("gain {g}")))
    }
}

impl Request {
    /// Parses and validates one line (without the newline).
    pub fn parse(line: &str) -> Result<Request, WireError> {
        if line.len() > MAX_LINE {
            return Err(WireError::Invalid("request line is too long".to_string()));
        }
        let r: Request = serde_json::from_str(line).map_err(|e| WireError::Json(e.to_string()))?;
        r.validate()?;
        Ok(r)
    }

    /// Checks ranges and lengths.
    pub fn validate(&self) -> Result<(), WireError> {
        match self {
            Request::List | Request::Close => Ok(()),
            Request::Open {
                device,
                center_hz,
                sample_rate,
                gain_db,
                antenna,
                ..
            } => {
                check_text("device", device)?;
                check_center(*center_hz)?;
                check_rate(*sample_rate)?;
                gain_db.map_or(Ok(()), check_gain)?;
                antenna
                    .as_deref()
                    .map_or(Ok(()), |a| check_text("antenna", a))
            }
            Request::Set {
                center_hz,
                sample_rate,
                gain_db,
                antenna,
                ..
            } => {
                center_hz.map_or(Ok(()), check_center)?;
                sample_rate.map_or(Ok(()), check_rate)?;
                gain_db.map_or(Ok(()), check_gain)?;
                antenna
                    .as_deref()
                    .map_or(Ok(()), |a| check_text("antenna", a))
            }
        }
    }

    /// The request as one line (with the newline).
    pub fn to_line(&self) -> String {
        let mut s = serde_json::to_string(self).unwrap_or_default();
        s.push('\n');
        s
    }
}

/// One entry of the device list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceEntry {
    /// What the client passes to `open`.
    pub label: String,
    /// A name for people.
    pub name: String,
}

/// The answer of the helper to a request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "re", rename_all = "lowercase", deny_unknown_fields)]
pub enum Reply {
    /// The device list.
    List {
        /// Entries, at most [`MAX_DEVICES`].
        devices: Vec<DeviceEntry>,
    },
    /// The device is open and streaming; the settings in force.
    Opened {
        /// Name of the device.
        name: String,
        /// Settings in force.
        settings: Settings,
    },
    /// The request was carried out.
    Ok {
        /// After a `set`: the settings in force (a helper of an older version does not send them).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<Settings>,
    },
    /// The request failed.
    Error {
        /// Why, for people.
        message: String,
    },
}

fn check_settings(s: &Settings) -> Result<(), WireError> {
    check_center(s.center_hz)?;
    check_rate(s.sample_rate)?;
    s.gain_db.map_or(Ok(()), check_gain)?;
    s.antenna
        .as_deref()
        .map_or(Ok(()), |a| check_text("antenna", a))
}

impl Reply {
    /// Parses and validates a reply payload.
    pub fn parse(text: &str) -> Result<Reply, WireError> {
        let r: Reply = serde_json::from_str(text).map_err(|e| WireError::Json(e.to_string()))?;
        match &r {
            Reply::List { devices } => {
                if devices.len() > MAX_DEVICES {
                    return Err(WireError::Invalid(format!(
                        "{} devices in a list",
                        devices.len()
                    )));
                }
                for d in devices {
                    check_text("device label", &d.label)?;
                    check_text("device name", &d.name)?;
                }
            }
            Reply::Opened { name, settings } => {
                check_text("name", name)?;
                check_settings(settings)?;
            }
            Reply::Ok { settings } => settings.as_ref().map_or(Ok(()), check_settings)?,
            Reply::Error { message } => {
                if message.len() > MAX_PAYLOAD {
                    return Err(WireError::Invalid("message is too long".to_string()));
                }
            }
        }
        Ok(r)
    }

    /// The reply as the text of a reply frame.
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The hello of the helper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    /// Protocol name; must be [`PROTO`].
    pub proto: String,
    /// Name of the helper program.
    pub helper: String,
}

impl Hello {
    /// Parses and checks a hello payload.
    pub fn parse(text: &str) -> Result<Hello, WireError> {
        let h: Hello = serde_json::from_str(text).map_err(|e| WireError::Json(e.to_string()))?;
        if h.proto != PROTO {
            return Err(WireError::Invalid(format!(
                "protocol {:?}, expected {PROTO}",
                h.proto
            )));
        }
        check_text("helper name", &h.helper)?;
        Ok(h)
    }
}
