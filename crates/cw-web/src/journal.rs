//! The session journal for the page (T18.8): the event log of SPEC §12.5 (`cw_engine::EventLog`,
//! the code that writes the window's session log) written to a buffer in memory. The page hands it
//! out as a file; nothing is stored or sent anywhere. No audio is recorded.

use cw_engine::{AnchorSchedule, EngineEvent, EventLog, LogHeader, LogRecord, EVENTLOG_VERSION};
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;

/// The journal stops growing at this size (20 MB). SPEC §12.5 has no record for a cut-off
/// beginning, so the oldest lines are not dropped: the writing ends and the page says so.
pub const LIMIT_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Default)]
struct Shared {
    buf: Vec<u8>,
    cap: usize,
    full: bool,
}

/// A buffer that refuses a line that does not fit (so every line in it is whole). The journal
/// keeps a second handle to read it.
#[derive(Debug, Clone)]
pub struct CappedBuffer(Rc<RefCell<Shared>>);

impl Write for CappedBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut s = self.0.borrow_mut();
        if s.buf.len() + data.len() > s.cap {
            s.full = true;
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "the journal is full",
            ));
        }
        s.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The event log of one session, in memory.
pub struct Journal {
    log: Option<EventLog<CappedBuffer>>,
    shared: Rc<RefCell<Shared>>,
    anchors: AnchorSchedule,
    anchor_unix_s: Option<f64>,
}

impl Journal {
    /// Starts a journal: the header and, when the UTC of stream time 0 is known, the first anchor.
    /// `mode` is `fixed`, `single` or `multi`, `decoder` `neural` or `classic`.
    pub fn new(
        sample_rate: u32,
        mode: &str,
        decoder: &str,
        anchor_unix_s: Option<f64>,
        limit: usize,
    ) -> Self {
        let header = LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate,
            source: "live".into(),
            mode: mode.into(),
            decoder: decoder.into(),
        };
        let shared = Rc::new(RefCell::new(Shared {
            buf: Vec::new(),
            cap: limit,
            full: false,
        }));
        let mut j = Journal {
            log: EventLog::new(CappedBuffer(shared.clone()), &header).ok(),
            shared,
            anchors: AnchorSchedule::default(),
            anchor_unix_s,
        };
        j.anchors.due(0.0);
        if let Some(u) = anchor_unix_s {
            let r = j.log.as_mut().map(|l| l.anchor(0.0, u));
            j.check(r);
        }
        j
    }

    /// A failed write ends the writing: what is in the buffer stays.
    fn check<T>(&mut self, r: Option<Result<T, cw_engine::EventLogError>>) {
        if matches!(r, Some(Err(_))) {
            self.log = None;
        }
    }

    /// One engine event (events the log does not keep are ignored).
    pub fn event(&mut self, e: &EngineEvent) {
        let r = self.log.as_mut().map(|l| l.write(e));
        self.check(r);
    }

    /// Stream time advanced to `t`: writes the anchor when it is due (every 60 s).
    pub fn tick(&mut self, t: f64) {
        let Some(u) = self.anchor_unix_s else { return };
        if t > 0.0 && self.anchors.due(t) {
            let r = self.log.as_mut().map(|l| l.anchor(t, u + t));
            self.check(r);
        }
    }

    /// The operator's mark (`bad`, `good` or `note`).
    pub fn mark(&mut self, t: f64, kind: &str, text: &str) {
        self.record(LogRecord::Mark {
            t,
            kind: kind.into(),
            text: text.into(),
        });
    }

    /// An alarm of the own-callsign watch.
    pub fn mycall(&mut self, kind: &str, heard: &str, channel: u32, t_start: f64, t_end: f64) {
        self.record(LogRecord::Mycall {
            kind: kind.into(),
            heard: heard.into(),
            channel,
            t_start,
            t_end,
        });
    }

    fn record(&mut self, r: LogRecord) {
        let res = self.log.as_mut().map(|l| l.record(&r));
        self.check(res);
    }

    /// True once the limit was reached and the writing ended.
    pub fn is_full(&self) -> bool {
        self.shared.borrow().full
    }

    /// The journal written so far (whole lines), as the bytes of a `.jsonl` file.
    pub fn bytes(&self) -> Vec<u8> {
        self.shared.borrow().buf.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;
    use cw_engine::eventlog::read_log;

    fn ch(c: &str, t: f64) -> EngineEvent {
        EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(encode(c).unwrap()[0], t, 0.9),
        }
    }

    #[test]
    fn an_rtty_line_break_is_in_the_journal_and_the_replay_breaks_the_line() {
        let mut j = Journal::new(48_000, "fixed", "rtty", None, LIMIT_BYTES);
        j.event(&ch("C", 1.0));
        j.event(&ch("Q", 1.1));
        j.event(&EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::line_break(1.2, 0.9),
        });
        j.event(&ch("D", 1.3));
        let text = String::from_utf8(j.bytes()).unwrap();
        assert_eq!(text.matches("\"line_break\":true").count(), 1, "{text}");
        let recs = read_log(std::io::Cursor::new(j.bytes())).unwrap();
        assert_eq!(cw_engine::channel_text(&recs, 0), "CQ\nD");
    }

    #[test]
    fn a_settled_event_is_kept_as_in_the_engine_log_and_the_replay_ignores_it() {
        let mut j = Journal::new(48_000, "fixed", "neural", None, LIMIT_BYTES);
        j.event(&ch("C", 1.0));
        j.event(&EngineEvent::Settled {
            channel: 0,
            t: 9.0,
            late: 0,
        });
        let text = String::from_utf8(j.bytes()).unwrap();
        assert!(
            text.contains(r#"{"ev":"settled","channel":0,"t":9.0,"late":0}"#),
            "{text}"
        );
        let recs = read_log(std::io::Cursor::new(j.bytes())).unwrap();
        assert_eq!(cw_engine::channel_text(&recs, 0), "C");
    }

    #[test]
    fn the_buffer_reads_back_with_the_event_log_reader() {
        let mut j = Journal::new(
            48_000,
            "fixed",
            "neural",
            Some(1_700_000_000.0),
            LIMIT_BYTES,
        );
        j.event(&ch("C", 1.0));
        j.event(&ch("Q", 1.5));
        j.tick(61.0);
        j.mark(62.0, "bad", "");
        j.mycall("exact", "SP9XYZ", 0, 5.0, 6.0);
        assert!(!j.is_full());
        let recs = read_log(std::io::Cursor::new(j.bytes())).unwrap();
        assert!(
            matches!(&recs[0], LogRecord::Header(h) if h.sample_rate == 48_000 && h.source == "live" && h.mode == "fixed")
        );
        assert!(
            matches!(&recs[1], LogRecord::Anchor { t_stream, unix_s, .. } if *t_stream == 0.0 && *unix_s == 1_700_000_000.0)
        );
        let chars: String = recs
            .iter()
            .filter_map(|r| match r {
                LogRecord::Char { c, .. } => Some(c.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(chars, "CQ");
        assert!(recs
            .iter()
            .any(|r| matches!(r, LogRecord::Anchor { t_stream, .. } if *t_stream == 61.0)));
        assert!(recs
            .iter()
            .any(|r| matches!(r, LogRecord::Mark { kind, .. } if kind == "bad")));
        assert!(recs
            .iter()
            .any(|r| matches!(r, LogRecord::Mycall { heard, .. } if heard == "SP9XYZ")));
    }

    #[test]
    fn without_an_anchor_no_anchor_lines_are_written() {
        let mut j = Journal::new(48_000, "single", "classic", None, LIMIT_BYTES);
        j.tick(61.0);
        let recs = read_log(std::io::Cursor::new(j.bytes())).unwrap();
        assert_eq!(recs.len(), 1);
    }

    #[test]
    fn the_limit_ends_the_writing_and_keeps_whole_lines() {
        let mut j = Journal::new(48_000, "fixed", "neural", None, 400);
        for i in 0..200 {
            j.event(&ch("E", f64::from(i)));
        }
        assert!(j.is_full());
        let bytes = j.bytes();
        assert!(bytes.len() <= 400 && bytes.ends_with(b"\n"));
        let recs = read_log(std::io::Cursor::new(bytes)).unwrap();
        assert!(recs.len() > 1 && recs.len() < 200, "{}", recs.len());
        // later events and marks are ignored without a panic
        j.mark(300.0, "note", "x");
        j.tick(500.0);
        assert!(j.is_full());
    }
}
