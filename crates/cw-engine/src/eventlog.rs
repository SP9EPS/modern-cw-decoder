//! Event log: engine results as JSON Lines with UTC anchors (T14.4, SPEC §12.5).
//!
//! The library never reads the clock: the caller passes the UTC time of a stream instant to
//! [`EventLog::anchor`]. Every line holds stream time only; UTC is recovered afterwards from
//! the anchors with [`stream_to_unix`], which also follows the sound card clock's drift.

use crate::engine::EngineEvent;
use crate::utc::{utc_iso, StreamClock};
use cw_core::token::{token_str, BLANK};
use cw_lang::CallStatus;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use thiserror::Error;

/// Version of the log format (`header.version`).
pub const EVENTLOG_VERSION: u32 = 1;

/// Errors of the event log.
#[derive(Debug, Error)]
pub enum EventLogError {
    /// Writing or flushing failed.
    #[error("event log I/O: {0}")]
    Io(#[from] std::io::Error),
    /// A line could not be written as JSON.
    #[error("event log JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// An anchor is not finite, has a negative UTC time, or does not follow the previous one in
    /// stream time.
    #[error("invalid anchor (stream {t_stream} s, unix {unix_s} s)")]
    InvalidAnchor {
        /// Stream time given.
        t_stream: f64,
        /// UTC (Unix seconds) given.
        unix_s: f64,
    },
    /// A line of a log being read is not a valid record.
    #[error("event log line {line}: {msg}")]
    Parse {
        /// 1-based line number.
        line: usize,
        /// What is wrong.
        msg: String,
    },
    /// The log's version is not [`EVENTLOG_VERSION`].
    #[error("unsupported event log version {0}")]
    Version(u32),
}

/// First line of a log: what produced it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogHeader {
    /// Format version, [`EVENTLOG_VERSION`].
    pub version: u32,
    /// Sample rate of the audio the engine decoded.
    pub sample_rate: u32,
    /// Where the audio came from: a file name or `live`.
    pub source: String,
    /// Channel mode, e.g. `fixed`, `single`, `multi`.
    pub mode: String,
    /// Decoder, e.g. `classic` or `neural`.
    pub decoder: String,
}

/// A warning about a zone that does not fit the sender's country (copy of the engine type).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneWarningRec {
    /// Index of the zone word in `text`.
    pub word: usize,
    /// Callsign the zone was attributed to.
    pub call: String,
    /// The zone as sent.
    pub zone: u8,
    /// Zones of the callsign's country.
    pub allowed: Vec<u8>,
}

/// A `bad` mark covers this many seconds of stream time before it.
pub const MARK_BAD_SPAN_S: f64 = 15.0;
/// Stream time between two anchors in a log of a running program.
pub const ANCHOR_PERIOD_S: f64 = 60.0;

/// When the next anchor of a log is due: at the start, then every [`ANCHOR_PERIOD_S`] of stream
/// time (one function for `cw-cli listen` and for the window's session log).
#[derive(Clone, Copy, Debug, Default)]
pub struct AnchorSchedule {
    next_s: f64,
}

impl AnchorSchedule {
    /// True when an anchor is due at stream time `t`; the next one is then `t` + the period.
    pub fn due(&mut self, t: f64) -> bool {
        if t >= self.next_s {
            self.next_s = t + ANCHOR_PERIOD_S;
            true
        } else {
            false
        }
    }
}

/// How far from the return of a receiver the hours of both sides are written, seconds ([`EventLog::back`]): all of it is silence.
const BACK_EDGE_S: f64 = 0.5;

/// A runner-up reading goes into the log only when its mean probability is at least this.
pub const ALT_LOG_MIN_PROB: f32 = 0.05;

/// One line of the log. Serialized with the variant name in `ev` first, then the fields in the
/// order declared here (struct fields, never maps: the order is part of the format).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum LogRecord {
    /// First line.
    Header(LogHeader),
    /// A pair "stream time ↔ UTC".
    Anchor {
        /// Stream time in seconds.
        t_stream: f64,
        /// UTC as Unix seconds (authoritative).
        unix_s: f64,
        /// The same instant, whole seconds, ISO 8601 (for people reading the file).
        utc: String,
    },
    /// A channel was opened.
    ChannelOpened {
        /// Channel id.
        channel: u32,
        /// Stream time of opening.
        t: f64,
        /// Tuning frequency in Hz.
        freq_hz: f64,
    },
    /// A channel was closed.
    ChannelClosed {
        /// Channel id.
        channel: u32,
        /// Stream time of closing.
        t: f64,
    },
    /// A decoded character.
    Char {
        /// Channel id.
        channel: u32,
        /// Stream time of the character.
        t: f64,
        /// Token id (SPEC §2).
        tok: u8,
        /// The character as text (`?` if the token has none).
        c: String,
        /// Confidence in 0..=1.
        conf: f32,
        /// The runner-up reading as text (T15.14), only when its probability is at least
        /// [`ALT_LOG_MIN_PROB`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        /// Mean probability of the runner-up, written with `alt`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt_p: Option<f32>,
        /// The RTTY receiver decoded a carriage return or line feed here: the text breaks the line (SPEC §17.4).
        /// Written only when true; a line of an older journal has no field and reads as false.
        #[serde(default, skip_serializing_if = "is_false")]
        line_break: bool,
    },
    /// A transmission revised with context.
    Revision {
        /// Channel id.
        channel: u32,
        /// Stream time of the transmission's first frame.
        t_start: f64,
        /// Stream time of its last frame.
        t_end: f64,
        /// Greedy text.
        raw: String,
        /// Text with context.
        ctx: String,
        /// Other hypotheses.
        alternatives: Vec<String>,
        /// `ctx` is the text of the second opinion (T67.7). Written only when true.
        #[serde(default, skip_serializing_if = "is_false")]
        second: bool,
        /// `ctx` begins with a space only because of a long silence (T67.23). Written only when true.
        #[serde(default, skip_serializing_if = "is_false")]
        apart: bool,
    },
    /// The text of a channel before `t` is settled (T48.3; only with the rolling option of the
    /// context, see `EngineEvent::Settled`).
    Settled {
        /// Channel id.
        channel: u32,
        /// Stream time up to which the text is searched and revised.
        t: f64,
        /// Revisions of the channel dropped as late since the previous record.
        late: u32,
    },
    /// A callsign candidate after the end of a word (T14.11); a later record with the same `id`
    /// has more evidence.
    Call {
        /// Candidate number.
        id: u32,
        /// Text, `?` for doubtful characters.
        text: String,
        /// Words combined.
        seen: u32,
        /// Lowest character confidence.
        min_conf: f32,
        /// Mean character confidence.
        mean_conf: f32,
        /// Stream time of the first character.
        t_first: f64,
        /// Stream time of the last character.
        t_last: f64,
        /// `exact`, `partial` or `unknown` (what the callsign book says).
        status: String,
        /// Book callsigns that fit a `partial` candidate.
        matches: Vec<String>,
        /// Other spellings (T15.16), only written when there are some.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        alts: Vec<String>,
        /// Lowest channel frequency among the words.
        freq_min_hz: f64,
        /// Highest channel frequency among the words.
        freq_max_hz: f64,
        /// The decoder channel of the newest word (R5, RC-4); `0` in a log written before the field existed.
        #[serde(default)]
        channel: u32,
    },
    /// Zones of a finished transmission that do not fit the sender's country.
    ZoneWarnings {
        /// Channel id.
        channel: u32,
        /// Stream time of the transmission's first frame.
        t_start: f64,
        /// Stream time of its last frame.
        t_end: f64,
        /// The transmission's text.
        text: String,
        /// The warnings.
        warnings: Vec<ZoneWarningRec>,
    },
    /// The operator marked a place (T15.20): `bad` = decoded wrongly, `good`, or a `note`. A
    /// `bad` mark covers the [`MARK_BAD_SPAN_S`] seconds before `t`; `text` is what was really
    /// sent, when the operator typed it.
    Mark {
        /// Stream time of the mark.
        t: f64,
        /// `bad`, `good` or `note`.
        kind: String,
        /// Free text (what was really sent), may be empty.
        text: String,
    },
    /// An alarm of the "my callsign" watch (T15.9, T15.20).
    Mycall {
        /// `exact`, `near` or `partial`.
        kind: String,
        /// The word as decoded.
        heard: String,
        /// Channel id.
        channel: u32,
        /// Stream time of its first character.
        t_start: f64,
        /// Stream time of its last character.
        t_end: f64,
    },
    /// The state of the radio at stream time `t` (T40.6): written when the frequency moved by more than 100 Hz, the mode changed, or the
    /// log started with a radio connected. The QRG of a paragraph is the last such record before it ([`qrg_at`]).
    Rig {
        /// Stream time of the reading.
        t: f64,
        /// The frequency the radio displays, Hz.
        freq_hz: f64,
        /// The mode (`CW`, `CW-R`, `USB`, `LSB` or empty when other).
        mode: String,
    },
    /// What the check after a tuning with the key said (FUNC2.8); a later record of the same tuning replaces an earlier one.
    Tune {
        /// Stream time of the result.
        t: f64,
        /// The callsign the radio was sent to.
        call: String,
        /// The frequency the radio was set to, Hz.
        freq_hz: f64,
        /// Why the station was the next one: the group of the proposal (`window`, `prepare`, `watch`).
        reason: String,
        /// `target`, `other`, `silence` or `unknown`.
        result: String,
        /// The other station that was read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heard: Option<String>,
        /// Seconds from the tuning to the result.
        after_s: f64,
        /// Seconds from the last contact logged in N1MM to the tuning (FUNC2.4), when there was one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        logged_s: Option<f64>,
    },
    /// A contact N1MM has logged or changed (T16.5); a later record with the same `id` replaces an earlier one.
    Contact {
        /// Stream time at which the program took it.
        t: f64,
        /// The identifier N1MM gives it.
        id: String,
        /// The time of the contact in the log, Unix seconds (UTC).
        unix_s: i64,
        /// The callsign in the log.
        call: String,
        /// The receive frequency in the log, Hz.
        freq_hz: f64,
        /// The mode as N1MM writes it.
        mode: String,
        /// Whether it was logged on this computer and not passed on from another one.
        original: bool,
    },
    /// A contact was deleted from the log of N1MM (T16.5).
    ContactDeleted {
        /// Stream time at which the program took it.
        t: f64,
        /// The identifier of the contact.
        id: String,
    },
    /// Any record of a kind this version does not know (only produced when reading; readers skip
    /// it, so records can be added without a new format version).
    #[serde(other)]
    Unknown,
}

/// The frequency of the radio (and its mode) at stream time `t`: the last `rig` record at or before `t`; `None` before the first.
pub fn qrg_at(records: &[LogRecord], t: f64) -> Option<(f64, String)> {
    records
        .iter()
        .filter_map(|r| match r {
            LogRecord::Rig {
                t: at,
                freq_hz,
                mode,
            } if *at <= t => Some((*at, *freq_hz, mode.clone())),
            _ => None,
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f, m)| (f, m))
}

/// `skip_serializing_if` of the optional flags: false is not written.
fn is_false(b: &bool) -> bool {
    !*b
}

/// The text of one channel as the journal records it, with the lines broken as they were on the screen: a
/// character with `line_break` ends the line (`\n`), a line never starts with a space and never ends with one.
pub fn channel_text(records: &[LogRecord], channel: u32) -> String {
    let mut out = String::new();
    let mut pending_break = false;
    for r in records {
        let LogRecord::Char {
            channel: ch,
            c,
            line_break,
            ..
        } = r
        else {
            continue;
        };
        if *ch != channel {
            continue;
        }
        if *line_break {
            pending_break = true;
        } else if c.trim().is_empty() {
            // a plain space waits for the next letter
            if !out.is_empty() && !pending_break && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            if pending_break {
                while out.ends_with(' ') {
                    out.pop();
                }
                if !out.is_empty() {
                    out.push('\n');
                }
                pending_break = false;
            }
            out.push_str(c);
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

impl LogRecord {
    /// The log record of an engine event, or `None` for events the log does not keep
    /// (spectrum, features, status, recording state, errors).
    pub fn from_event(e: &EngineEvent) -> Option<LogRecord> {
        Some(match e {
            EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
            } => LogRecord::ChannelOpened {
                channel: *channel,
                t: *time_s,
                freq_hz: *freq_hz,
            },
            EngineEvent::ChannelClosed { channel, time_s } => LogRecord::ChannelClosed {
                channel: *channel,
                t: *time_s,
            },
            EngineEvent::Char { channel, ch } => LogRecord::Char {
                channel: *channel,
                t: ch.time_s,
                tok: ch.token,
                c: token_str(ch.token).unwrap_or("?").to_string(),
                conf: ch.confidence,
                alt: (ch.alt_prob >= ALT_LOG_MIN_PROB && ch.alt_token != BLANK)
                    .then(|| token_str(ch.alt_token).unwrap_or("?").to_string()),
                alt_p: (ch.alt_prob >= ALT_LOG_MIN_PROB && ch.alt_token != BLANK)
                    .then_some(ch.alt_prob),
                line_break: ch.line_break,
            },
            EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                second,
                apart,
                ..
            } => LogRecord::Revision {
                channel: *channel,
                t_start: *t_start,
                t_end: *t_end,
                raw: raw.clone(),
                ctx: ctx.clone(),
                alternatives: alternatives.clone(),
                second: *second,
                apart: *apart,
            },
            EngineEvent::Settled { channel, t, late } => LogRecord::Settled {
                channel: *channel,
                t: *t,
                late: *late,
            },
            EngineEvent::ZoneWarnings {
                channel,
                t_start,
                t_end,
                text,
                warnings,
            } => LogRecord::ZoneWarnings {
                channel: *channel,
                t_start: *t_start,
                t_end: *t_end,
                text: text.clone(),
                warnings: warnings
                    .iter()
                    .map(|w| ZoneWarningRec {
                        word: w.word,
                        call: w.call.clone(),
                        zone: w.zone,
                        allowed: w.allowed.clone(),
                    })
                    .collect(),
            },
            EngineEvent::CallCandidate(c) => LogRecord::Call {
                id: c.id,
                text: c.text.clone(),
                seen: c.seen,
                min_conf: c.min_conf,
                mean_conf: c.mean_conf,
                t_first: c.t_first,
                t_last: c.t_last,
                status: match c.status {
                    CallStatus::Exact => "exact",
                    CallStatus::Partial => "partial",
                    CallStatus::Unknown => "unknown",
                }
                .to_string(),
                matches: c.matches.clone(),
                alts: c.alts.clone(),
                freq_min_hz: c.freq_min_hz,
                freq_max_hz: c.freq_max_hz,
                channel: c.channel,
            },
            _ => return None,
        })
    }
}

/// Writer of the log. Each line is written and flushed at once, so a log of a killed process
/// is complete up to the last whole line.
pub struct EventLog<W: Write> {
    w: W,
    last_anchor_t: Option<f64>,
}

impl<W: Write> EventLog<W> {
    /// Starts a log by writing the header line.
    pub fn new(w: W, header: &LogHeader) -> Result<Self, EventLogError> {
        let mut log = EventLog {
            w,
            last_anchor_t: None,
        };
        log.line(&LogRecord::Header(header.clone()))?;
        Ok(log)
    }

    /// Writes an anchor: stream time `t_stream` (seconds) happened at `unix_s` (UTC, Unix seconds,
    /// from the caller's clock). Anchors must be strictly increasing in stream time.
    pub fn anchor(&mut self, t_stream: f64, unix_s: f64) -> Result<(), EventLogError> {
        let bad = !t_stream.is_finite()
            || !unix_s.is_finite()
            || unix_s < 0.0
            || self.last_anchor_t.is_some_and(|last| t_stream <= last);
        if bad {
            return Err(EventLogError::InvalidAnchor { t_stream, unix_s });
        }
        self.line(&LogRecord::Anchor {
            t_stream,
            unix_s,
            utc: utc_iso(unix_s.floor() as u64),
        })?;
        self.last_anchor_t = Some(t_stream);
        Ok(())
    }

    /// Whether an anchor at stream time `t` would come after the last one.
    pub fn may_follow(&self, t: f64) -> bool {
        self.last_anchor_t.is_none_or(|last| t > last)
    }

    /// The receiver came back at the second `t` of the stream by `clock`: an anchor just before it, with the hour of the sound that ended there,
    /// one at it and one just after it, so that [`stream_to_unix`] keeps the hours of both sides (the last two give the slope of what follows, also
    /// when no other anchor comes). One that would not come after the last anchor is left out.
    pub fn back(&mut self, clock: &StreamClock, t: f64) -> Result<(), EventLogError> {
        for t in [t - BACK_EDGE_S, t, t + BACK_EDGE_S] {
            if self.may_follow(t) {
                self.anchor(t, clock.at(t))?;
            }
        }
        Ok(())
    }

    /// Writes any record (a mark, an alarm).
    pub fn record(&mut self, r: &LogRecord) -> Result<(), EventLogError> {
        self.line(r)
    }

    /// Writes the line of an engine event; events the log does not keep are ignored.
    pub fn write(&mut self, e: &EngineEvent) -> Result<(), EventLogError> {
        match LogRecord::from_event(e) {
            Some(r) => self.line(&r),
            None => Ok(()),
        }
    }

    /// Flushes and returns the writer. No closing line is written: ending by killing the process
    /// is normal, so readers must not need one.
    pub fn finish(mut self) -> Result<W, EventLogError> {
        self.w.flush()?;
        Ok(self.w)
    }

    fn line(&mut self, r: &LogRecord) -> Result<(), EventLogError> {
        let mut text = serde_json::to_string(r)?;
        text.push('\n');
        self.w.write_all(text.as_bytes())?;
        self.w.flush()?;
        Ok(())
    }
}

/// Reads a whole log. A last line without a newline that does not parse (a write cut short by
/// a killed process) is dropped; any other bad line is an error. A record of an unknown kind is
/// skipped. The header's version is checked.
pub fn read_log<R: BufRead>(r: R) -> Result<Vec<LogRecord>, EventLogError> {
    // at most MAX_TEXT_FILE_BYTES: a hostile or runaway file cannot fill memory
    let text = cw_core::limits::read_string_capped(r, cw_core::limits::MAX_TEXT_FILE_BYTES)?;
    let ends_with_newline = text.ends_with('\n');
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<LogRecord>(line) {
            Ok(LogRecord::Unknown) => {}
            Ok(rec) => {
                if let LogRecord::Header(h) = &rec {
                    if h.version != EVENTLOG_VERSION {
                        return Err(EventLogError::Version(h.version));
                    }
                }
                out.push(rec);
            }
            Err(_) if i + 1 == lines.len() && !ends_with_newline => {}
            Err(e) => {
                return Err(EventLogError::Parse {
                    line: i + 1,
                    msg: e.to_string(),
                })
            }
        }
    }
    Ok(out)
}

/// A pair "stream time ↔ UTC" taken from an anchor line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorPoint {
    /// Stream time in seconds.
    pub t_stream: f64,
    /// UTC as Unix seconds.
    pub unix_s: f64,
}

/// The anchors among the records, in file order.
pub fn anchors(records: &[LogRecord]) -> Vec<AnchorPoint> {
    records
        .iter()
        .filter_map(|r| match r {
            LogRecord::Anchor {
                t_stream, unix_s, ..
            } => Some(AnchorPoint {
                t_stream: *t_stream,
                unix_s: *unix_s,
            }),
            _ => None,
        })
        .collect()
}

/// UTC (Unix seconds) of stream time `t`: linear interpolation between the neighbouring anchors
/// (so a drifting sound card clock is followed); before the first and after the last anchor the
/// slope of the nearest segment is used; with one anchor the stream runs at the true rate.
/// `None` without anchors. `anchors` must be increasing in stream time (as [`EventLog::anchor`]
/// guarantees).
pub fn stream_to_unix(anchors: &[AnchorPoint], t: f64) -> Option<f64> {
    let first = anchors.first()?;
    if anchors.len() == 1 {
        return Some(first.unix_s + (t - first.t_stream));
    }
    // segment (i, i+1) holding t; the end segments extend to infinity
    let i = anchors
        .iter()
        .position(|a| a.t_stream > t)
        .map_or(anchors.len() - 2, |p| p.saturating_sub(1))
        .min(anchors.len() - 2);
    let (a, b) = (anchors[i], anchors[i + 1]);
    let slope = (b.unix_s - a.unix_s) / (b.t_stream - a.t_stream);
    Some(a.unix_s + (t - a.t_stream) * slope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;

    fn header() -> LogHeader {
        LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate: 48_000,
            source: "clip.wav".into(),
            mode: "fixed".into(),
            decoder: "classic".into(),
        }
    }

    fn events() -> Vec<EngineEvent> {
        vec![
            EngineEvent::ChannelOpened {
                channel: 1,
                freq_hz: 600.5,
                time_s: 1.25,
            },
            EngineEvent::Char {
                channel: 1,
                ch: DecodedChar::new(encode("C").unwrap()[0], 2.5, 0.75),
            },
            EngineEvent::Revision {
                channel: 1,
                t_start: 2.0,
                t_end: 3.0,
                raw: "CQ".into(),
                ctx: "CQ".into(),
                alternatives: vec!["CK".into()],
                raw_tokens: vec![],
                ctx_tokens: vec![],
                ctx_times: vec![],
                second: false,
                apart: false,
            },
            EngineEvent::ZoneWarnings {
                channel: 1,
                t_start: 2.0,
                t_end: 3.0,
                text: "CQ".into(),
                warnings: vec![crate::ZoneWarning {
                    word: 1,
                    call: "SP9ABC".into(),
                    zone: 5,
                    allowed: vec![15],
                }],
            },
            EngineEvent::ChannelClosed {
                channel: 1,
                time_s: 9.0,
            },
        ]
    }

    fn sample_log() -> String {
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        log.anchor(0.0, 1_795_824_000.0).unwrap();
        for e in events() {
            log.write(&e).unwrap();
        }
        // not kept: ignored
        log.write(&EngineEvent::Status {
            stream_time_s: 0.5,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: -120.0,
        })
        .unwrap();
        log.write(&EngineEvent::Error("x".into())).unwrap();
        String::from_utf8(log.finish().unwrap()).unwrap()
    }

    fn char_event(alt: &str, alt_prob: f32) -> EngineEvent {
        let mut ch = DecodedChar::new(encode("B").unwrap()[0], 2.5, 0.58);
        if !alt.is_empty() {
            ch.alt_token = encode(alt).unwrap()[0];
            ch.alt_prob = alt_prob;
        }
        EngineEvent::Char { channel: 1, ch }
    }

    /// T67.23: a revision whose space is that of a long silence says so, and only such a one.
    #[test]
    fn the_space_of_a_silence_is_written_only_when_it_is_there() {
        let line = |now: bool| {
            let mut e = events().remove(2);
            if let EngineEvent::Revision { apart, .. } = &mut e {
                *apart = now;
            }
            let mut log = EventLog::new(Vec::new(), &header()).unwrap();
            log.write(&e).unwrap();
            String::from_utf8(log.finish().unwrap()).unwrap()
        };
        assert!(line(true).contains(r#""apart":true"#) && !line(false).contains("apart"));
    }

    #[test]
    fn contacts_are_written_with_their_names_and_read_back() {
        let recs = [
            LogRecord::Contact {
                t: 12.5,
                id: "a1".into(),
                unix_s: 1_798_048_840,
                call: "G3XYZ".into(),
                freq_hz: 14_028_000.0,
                mode: "CW".into(),
                original: true,
            },
            LogRecord::ContactDeleted {
                t: 20.0,
                id: "a1".into(),
            },
        ];
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        for r in &recs {
            log.record(r).unwrap();
        }
        let bytes = log.finish().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(r#"{"ev":"contact","t":12.5,"id":"a1","unix_s":1798048840,"#));
        assert!(text.contains(r#"{"ev":"contact_deleted","t":20.0,"id":"a1"}"#));
        assert_eq!(read_log(&bytes[..]).unwrap()[1..], recs);
    }

    #[test]
    fn a_tune_record_round_trips_and_leaves_out_what_is_not_there() {
        let mut r = LogRecord::Tune {
            t: 12.5,
            call: "DL1ABC".into(),
            freq_hz: 7_030_040.0,
            reason: "window".into(),
            result: "silence".into(),
            heard: None,
            after_s: 10.0,
            logged_s: None,
        };
        let line = serde_json::to_string(&r).unwrap();
        assert!(
            line.contains(r#""ev":"tune""#)
                && !line.contains("heard")
                && !line.contains("logged_s"),
            "{line}"
        );
        assert_eq!(serde_json::from_str::<LogRecord>(&line).unwrap(), r);
        if let LogRecord::Tune {
            heard, logged_s, ..
        } = &mut r
        {
            *heard = Some("S52X".into());
            *logged_s = Some(4.5);
        }
        let line = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<LogRecord>(&line).unwrap(), r);
    }

    #[test]
    fn rig_records_round_trip_and_give_the_frequency_at_a_time() {
        let header = LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate: 8000,
            source: "live".into(),
            mode: "single".into(),
            decoder: "classic".into(),
        };
        let mut log = EventLog::new(Vec::new(), &header).unwrap();
        for (t, f) in [(1.0, 7_030_000.0), (60.0, 7_030_500.0)] {
            log.record(&LogRecord::Rig {
                t,
                freq_hz: f,
                mode: "CW".into(),
            })
            .unwrap();
        }
        let bytes = log.finish().unwrap();
        let recs = read_log(&bytes[..]).unwrap();
        assert_eq!(qrg_at(&recs, 0.5), None);
        assert_eq!(qrg_at(&recs, 30.0), Some((7_030_000.0, "CW".to_string())));
        assert_eq!(qrg_at(&recs, 60.0), Some((7_030_500.0, "CW".to_string())));
        assert_eq!(qrg_at(&recs, 1e6), Some((7_030_500.0, "CW".to_string())));
    }

    #[test]
    fn marks_and_alarms_round_trip_and_an_old_reader_skips_them() {
        let header = LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate: 8000,
            source: "live".into(),
            mode: "single".into(),
            decoder: "neural".into(),
        };
        let mut log = EventLog::new(Vec::new(), &header).unwrap();
        log.record(&LogRecord::Mark {
            t: 12.5,
            kind: "bad".into(),
            text: "CQ TEST".into(),
        })
        .unwrap();
        log.record(&LogRecord::Mycall {
            kind: "exact".into(),
            heard: "SP9XYZ".into(),
            channel: 2,
            t_start: 20.0,
            t_end: 21.5,
        })
        .unwrap();
        let bytes = log.finish().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.contains(r#"{"ev":"mark","t":12.5,"kind":"bad","text":"CQ TEST"}"#),
            "{text}"
        );
        assert!(text.contains(r#""ev":"mycall""#));
        let recs = read_log(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(recs.len(), 3);
        assert!(matches!(&recs[1], LogRecord::Mark { kind, .. } if kind == "bad"));
        assert!(matches!(&recs[2], LogRecord::Mycall { heard, .. } if heard == "SP9XYZ"));
        // the reader of before T15.20 knows neither kind and skips both: the format version
        // stays 1
        #[derive(serde::Deserialize)]
        #[serde(tag = "ev", rename_all = "snake_case")]
        enum OldRecord {
            Header(LogHeader),
            #[serde(other)]
            Unknown,
        }
        let old: Vec<OldRecord> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(matches!(&old[0], OldRecord::Header(h) if h.version == EVENTLOG_VERSION));
        assert!(old[1..].iter().all(|r| matches!(r, OldRecord::Unknown)));
    }

    #[test]
    fn settled_records_round_trip_an_old_reader_skips_them_and_the_text_ignores_them() {
        let settled = EngineEvent::Settled {
            channel: 1,
            t: 8.5,
            late: 2,
        };
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        log.write(&events()[1]).unwrap();
        log.write(&settled).unwrap();
        let bytes = log.finish().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.contains(r#"{"ev":"settled","channel":1,"t":8.5,"late":2}"#),
            "{text}"
        );
        let recs = read_log(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(recs.len(), 3);
        assert_eq!(
            recs[2],
            LogRecord::Settled {
                channel: 1,
                t: 8.5,
                late: 2
            }
        );
        assert_eq!(Some(recs[2].clone()), LogRecord::from_event(&settled));
        // the replay of the text does not see it
        assert_eq!(channel_text(&recs, 1), "C");
        // the reader of before T48.3 skips the record and the version stays 1
        #[derive(serde::Deserialize)]
        #[serde(tag = "ev", rename_all = "snake_case")]
        enum OldRecord {
            Header(LogHeader),
            Char {
                c: String,
            },
            #[serde(other)]
            Unknown,
        }
        let old: Vec<OldRecord> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(matches!(&old[0], OldRecord::Header(h) if h.version == EVENTLOG_VERSION));
        assert!(matches!(&old[1], OldRecord::Char { c } if c == "C"));
        assert!(matches!(&old[2], OldRecord::Unknown));
        assert_eq!(EVENTLOG_VERSION, 1);
    }

    #[test]
    fn the_anchor_schedule_is_due_at_the_start_and_then_every_period() {
        let mut a = AnchorSchedule::default();
        assert!(a.due(0.0));
        assert!(!a.due(30.0));
        assert!(!a.due(59.9));
        assert!(a.due(60.0));
        assert!(!a.due(100.0));
        assert!(a.due(125.0));
    }

    #[test]
    fn a_runner_up_is_logged_only_from_five_percent() {
        let line =
            |e: &EngineEvent| serde_json::to_string(&LogRecord::from_event(e).unwrap()).unwrap();
        assert_eq!(
            line(&char_event("6", 0.37)),
            r#"{"ev":"char","channel":1,"t":2.5,"tok":3,"c":"B","conf":0.58,"alt":"6","alt_p":0.37}"#
                .replace("\"tok\":3", &format!("\"tok\":{}", encode("B").unwrap()[0]))
        );
        // below the limit and without a runner-up the line is the one of before T15.14
        let plain = line(&char_event("", 0.0));
        assert!(!plain.contains("alt"), "{plain}");
        assert_eq!(line(&char_event("6", 0.049)), plain);
        assert!(line(&char_event("6", 0.05)).contains("\"alt\":\"6\""));
    }

    #[test]
    fn the_runner_up_survives_a_round_trip_and_an_old_reader_ignores_it() {
        let rec = LogRecord::from_event(&char_event("6", 0.37)).unwrap();
        let text = serde_json::to_string(&rec).unwrap();
        let back: LogRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, rec);
        match back {
            LogRecord::Char { alt, alt_p, .. } => {
                assert_eq!(alt.as_deref(), Some("6"));
                assert!((alt_p.unwrap() - 0.37).abs() < 1e-6);
            }
            other => panic!("{other:?}"),
        }
        // a line of the old format (no runner-up) still reads
        let old = r#"{"ev":"char","channel":1,"t":2.5,"tok":3,"c":"C","conf":0.75}"#;
        match serde_json::from_str::<LogRecord>(old).unwrap() {
            LogRecord::Char { alt, alt_p, .. } => assert!(alt.is_none() && alt_p.is_none()),
            other => panic!("{other:?}"),
        }
        // the reader of before T15.14 (a record without the two fields) accepts the new line:
        // serde ignores fields it does not know, so EVENTLOG_VERSION stays 1
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct OldChar {
            ev: String,
            channel: u32,
            t: f64,
            tok: u8,
            c: String,
            conf: f32,
        }
        let o: OldChar = serde_json::from_str(&text).unwrap();
        assert_eq!((o.ev.as_str(), o.c.as_str()), ("char", "B"));
        let log = read_log(std::io::Cursor::new(format!(
            "{}\n{text}\n",
            sample_header_line()
        )))
        .unwrap();
        assert!(log
            .iter()
            .any(|r| matches!(r, LogRecord::Char { alt: Some(_), .. })));
    }

    #[test]
    fn a_line_break_is_in_the_journal_and_the_replay_breaks_the_lines() {
        use cw_core::decoder::DecodedChar;
        let ev = |ch: DecodedChar| EngineEvent::Char { channel: 1, ch };
        let letter = |c: &str, t: f64| DecodedChar::new(encode(c).unwrap()[0], t, 0.9);
        let events = [
            ev(letter("C", 1.0)),
            ev(letter("Q", 1.1)),
            ev(DecodedChar::line_break(1.2, 0.9)),
            ev(DecodedChar::line_break(1.3, 0.9)),
            ev(letter("D", 1.4)),
            ev(letter("E", 1.5)),
        ];
        let recs: Vec<LogRecord> = events.iter().filter_map(LogRecord::from_event).collect();
        let lines: Vec<String> = recs
            .iter()
            .map(|r| serde_json::to_string(r).unwrap())
            .collect();
        assert!(lines[2].contains(r#""line_break":true"#) && lines[3].contains("line_break"));
        assert!(!lines[0].contains("line_break"), "{}", lines[0]);
        // the lines are read back, and the text breaks the line where the text of the screen did
        let back: Vec<LogRecord> = lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(back, recs);
        assert_eq!(channel_text(&back, 1), "CQ\nDE");
        assert_eq!(channel_text(&back, 2), "");
        // a journal of before the field has none and reads as no break
        let old = r#"{"ev":"char","channel":1,"t":2.5,"tok":3,"c":" ","conf":0.75}"#;
        assert!(matches!(
            serde_json::from_str::<LogRecord>(old).unwrap(),
            LogRecord::Char {
                line_break: false,
                ..
            }
        ));
    }

    fn sample_header_line() -> String {
        r#"{"ev":"header","version":1,"sample_rate":48000,"source":"clip.wav","mode":"fixed","decoder":"classic"}"#.into()
    }

    #[test]
    fn field_order_is_fixed() {
        let expected = concat!(
            r#"{"ev":"header","version":1,"sample_rate":48000,"source":"clip.wav","mode":"fixed","decoder":"classic"}"#,
            "\n",
            r#"{"ev":"anchor","t_stream":0.0,"unix_s":1795824000.0,"utc":"2026-11-28T00:00:00Z"}"#,
            "\n",
            r#"{"ev":"channel_opened","channel":1,"t":1.25,"freq_hz":600.5}"#,
            "\n",
            r#"{"ev":"char","channel":1,"t":2.5,"tok":3,"c":"C","conf":0.75}"#,
            "\n",
            r#"{"ev":"revision","channel":1,"t_start":2.0,"t_end":3.0,"raw":"CQ","ctx":"CQ","alternatives":["CK"]}"#,
            "\n",
            r#"{"ev":"zone_warnings","channel":1,"t_start":2.0,"t_end":3.0,"text":"CQ","warnings":[{"word":1,"call":"SP9ABC","zone":5,"allowed":[15]}]}"#,
            "\n",
            r#"{"ev":"channel_closed","channel":1,"t":9.0}"#,
            "\n",
        );
        let got = sample_log();
        // the token id of "C" is a vocabulary detail: compare it through the parsed value
        let tok = encode("C").unwrap()[0];
        assert_eq!(
            got,
            expected.replace("\"tok\":3", &format!("\"tok\":{tok}"))
        );
    }

    fn call_event() -> EngineEvent {
        EngineEvent::CallCandidate(cw_lang::CallCandidate {
            id: 3,
            text: "DL2?XT".into(),
            min_conf: 0.25,
            mean_conf: 0.875,
            seen: 2,
            agree: 2,
            pos_conf: Vec::new(),
            t_first: 4.5,
            t_last: 9.25,
            status: CallStatus::Partial,
            matches: vec!["DL2KXT".into(), "DL2LXT".into()],
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 601.5,
            channel: 4,
        })
    }

    #[test]
    fn a_call_record_has_a_fixed_field_order_and_reads_back() {
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        log.write(&call_event()).unwrap();
        let text = String::from_utf8(log.finish().unwrap()).unwrap();
        let line = text.lines().nth(1).unwrap();
        assert_eq!(
            line,
            r#"{"ev":"call","id":3,"text":"DL2?XT","seen":2,"min_conf":0.25,"mean_conf":0.875,"t_first":4.5,"t_last":9.25,"status":"partial","matches":["DL2KXT","DL2LXT"],"freq_min_hz":600.0,"freq_max_hz":601.5,"channel":4}"#
        );
        let recs = read_log(text.as_bytes()).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(Some(recs[1].clone()), LogRecord::from_event(&call_event()));
    }

    #[test]
    fn records_of_an_unknown_kind_are_skipped_when_reading() {
        let text = sample_log();
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.insert(2, r#"{"ev":"from_the_future","x":1}"#.to_string());
        let with = lines.join("\n") + "\n";
        let a = read_log(with.as_bytes()).unwrap();
        let b = read_log(text.as_bytes()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn lines_parse_back_to_the_same_records() {
        let text = sample_log();
        let recs = read_log(text.as_bytes()).unwrap();
        assert_eq!(recs.len(), 7); // header, anchor, 5 events (status and error not kept)
        assert_eq!(recs[0], LogRecord::Header(header()));
        let want: Vec<LogRecord> = events().iter().filter_map(LogRecord::from_event).collect();
        assert_eq!(&recs[2..], &want[..]);
        // every line is one JSON object and re-serializes to itself
        for (line, rec) in text.lines().zip(&recs) {
            assert_eq!(serde_json::to_string(rec).unwrap(), line);
        }
        assert_eq!(anchors(&recs).len(), 1);
    }

    #[test]
    fn a_cut_last_line_is_dropped_but_a_bad_middle_line_is_an_error() {
        let text = sample_log();
        let cut = &text[..text.len() - 10]; // inside the last line, no newline
        let recs = read_log(cut.as_bytes()).unwrap();
        assert_eq!(recs.len(), 6);
        // a known record with a broken field (an unknown record kind is skipped instead)
        let bad = text.replacen("\"freq_hz\":600.5", "\"freq_hz\":\"x\"", 1);
        assert!(matches!(
            read_log(bad.as_bytes()),
            Err(EventLogError::Parse { line: 3, .. })
        ));
        let v2 = text.replacen("\"version\":1", "\"version\":2", 1);
        assert!(matches!(
            read_log(v2.as_bytes()),
            Err(EventLogError::Version(2))
        ));
    }

    #[test]
    fn anchors_must_increase_and_be_valid() {
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        log.anchor(60.0, 1000.0).unwrap();
        assert!(log.anchor(60.0, 1060.0).is_err());
        assert!(log.anchor(30.0, 1030.0).is_err());
        assert!(log.anchor(f64::NAN, 1.0).is_err());
        assert!(log.anchor(120.0, f64::INFINITY).is_err());
        assert!(log.anchor(120.0, -1.0).is_err());
        log.anchor(120.0, 1060.0).unwrap();
    }

    fn pt(t: f64, u: f64) -> AnchorPoint {
        AnchorPoint {
            t_stream: t,
            unix_s: u,
        }
    }

    #[test]
    fn t4441_an_outage_in_the_log_keeps_the_hours_of_both_sides() {
        let mut log = EventLog::new(Vec::new(), &header()).unwrap();
        log.anchor(0.0, 1000.0).unwrap();
        let mut clock = StreamClock::new(1000.0);
        clock.set(30.0, 1070.0);
        log.back(&clock, 30.0).unwrap();
        log.back(&clock, 30.0).unwrap();
        assert!(!log.may_follow(30.5) && log.may_follow(31.0));
        log.anchor(60.0, 1100.0).unwrap();
        let recs = read_log(std::io::Cursor::new(log.finish().unwrap())).unwrap();
        let all = anchors(&recs);
        assert_eq!(all.len(), 5, "{all:?}");
        // also when the session ends soon after the outage, before the next anchor
        for a in [&all[..], &all[..4]] {
            for t in [0.0, 10.0, 29.0, 31.0, 45.0, 60.0, 80.0] {
                let unix = stream_to_unix(a, t).unwrap();
                assert!((unix - clock.at(t)).abs() < 1e-6, "{t}: {unix}");
            }
        }
    }

    #[test]
    fn stream_time_maps_to_utc_through_the_anchors() {
        const EPS: f64 = 1e-6;
        assert_eq!(stream_to_unix(&[], 5.0), None);
        // one anchor: the stream runs at the true rate
        let one = [pt(10.0, 1000.0)];
        assert!((stream_to_unix(&one, 25.0).unwrap() - 1015.0).abs() < EPS);
        assert!((stream_to_unix(&one, 0.0).unwrap() - 990.0).abs() < EPS);
        // a card clock 100 ppm slow: 48 h of stream = 48 h + 17.28 s of UTC
        let span = 48.0 * 3600.0;
        let drift = span * 100e-6;
        let two = [pt(0.0, 1_000_000.0), pt(span, 1_000_000.0 + span + drift)];
        let mid = stream_to_unix(&two, span / 2.0).unwrap();
        assert!((mid - (1_000_000.0 + span / 2.0 + drift / 2.0)).abs() < EPS);
        // at the anchors exactly
        assert!((stream_to_unix(&two, 0.0).unwrap() - 1_000_000.0).abs() < EPS);
        assert!((stream_to_unix(&two, span).unwrap() - (1_000_000.0 + span + drift)).abs() < EPS);
        // beyond the last anchor: the same slope continues
        let after = stream_to_unix(&two, span + 3600.0).unwrap();
        assert!((after - (1_000_000.0 + span + drift + 3600.0 * (1.0 + 100e-6))).abs() < EPS);
        // before the first
        let before = stream_to_unix(&two, -100.0).unwrap();
        assert!((before - (1_000_000.0 - 100.0 * (1.0 + 100e-6))).abs() < EPS);
        // three anchors with a changing rate: each segment uses its own slope
        let three = [pt(0.0, 0.0), pt(100.0, 100.0), pt(200.0, 300.0)];
        assert!((stream_to_unix(&three, 50.0).unwrap() - 50.0).abs() < EPS);
        assert!((stream_to_unix(&three, 150.0).unwrap() - 200.0).abs() < EPS);
        assert!((stream_to_unix(&three, 250.0).unwrap() - 400.0).abs() < EPS);
    }
}
