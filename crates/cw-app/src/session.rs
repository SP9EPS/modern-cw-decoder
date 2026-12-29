//! The session log (T15.20): every run of the engine on live input leaves an event log with UTC
//! anchors in `<session_dir>/<YYYYMMDD>/<YYYYMMDD-HHMMSS>.events.jsonl`, optionally with the
//! audio in 60-minute segments next to it. The operator's marks ("decoded wrongly here") and
//! the alarms of the own-callsign watch go into the same log. Names, the choice of folders to
//! delete and the writer are here; the window only calls them.

use cw_engine::eventlog::{LogHeader, LogRecord, MARK_BAD_SPAN_S};
use cw_engine::utc::{unix_from_civil, utc_stamp, Civil, StreamClock};
use cw_engine::{AnchorSchedule, EngineEvent, EventLog, EVENTLOG_VERSION};
use std::fs::File;
use std::path::{Path, PathBuf};

/// File name prefix of the audio segments.
pub const AUDIO_PREFIX: &str = "audio";

/// The day folder of a time: `YYYYMMDD`.
pub fn day_name(unix_s: u64) -> String {
    utc_stamp(unix_s).chars().take(8).collect()
}

/// The log file of a session started at `unix_s`: `YYYYMMDD-HHMMSS.events.jsonl`.
pub fn log_file_name(unix_s: u64) -> String {
    format!("{}.events.jsonl", utc_stamp(unix_s))
}

/// The day folder and the log file of a session started at `unix_s`.
pub fn session_paths(dir: &Path, unix_s: u64) -> (PathBuf, PathBuf) {
    let day = dir.join(day_name(unix_s));
    let file = day.join(log_file_name(unix_s));
    (day, file)
}

/// The folder of the sessions: the setting, or `Documents/ModernCwDecoder/sessions`.
pub fn session_dir(setting: &str) -> PathBuf {
    let s = setting.trim();
    if s.is_empty() {
        crate::recording::recordings_dir().join("sessions")
    } else {
        PathBuf::from(s)
    }
}

/// The name is the folder of a day: exactly eight digits.
pub fn is_day_dir_name(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|b| b.is_ascii_digit())
}

fn day_start_unix(name: &str) -> Option<u64> {
    if !is_day_dir_name(name) {
        return None;
    }
    unix_from_civil(Civil {
        year: name[..4].parse().ok()?,
        month: name[4..6].parse().ok()?,
        day: name[6..8].parse().ok()?,
        hour: 0,
        minute: 0,
        second: 0,
    })
}

/// Which of `names` to delete: the day folders (eight digits) whose day ended more than
/// `keep_days` days before `now_unix`. Everything else, and everything with `keep_days == 0`,
/// stays.
pub fn days_to_purge(names: &[String], now_unix: u64, keep_days: u32) -> Vec<String> {
    if keep_days == 0 {
        return Vec::new();
    }
    let limit = u64::from(keep_days) * 86_400;
    names
        .iter()
        .filter(|n| {
            day_start_unix(n).is_some_and(|start| now_unix.saturating_sub(start + 86_400) > limit)
        })
        .cloned()
        .collect()
}

/// Deletes the old day folders inside `dir` (never anything else, never outside `dir`: only
/// real directories directly in it, named with eight digits). Returns the deleted names.
pub fn purge_old_days(dir: &Path, now_unix: u64, keep_days: u32) -> Result<Vec<String>, String> {
    if keep_days == 0 {
        return Ok(Vec::new());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        // no folder yet: nothing to delete
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut names = Vec::new();
    for e in entries.flatten() {
        // `file_type` does not follow links: a link named like a day is left alone
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if let Some(n) = e.file_name().to_str() {
                names.push(n.to_string());
            }
        }
    }
    let mut done = Vec::new();
    for n in days_to_purge(&names, now_unix, keep_days) {
        let p = dir.join(&n);
        if p.parent() != Some(dir) {
            continue;
        }
        std::fs::remove_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        done.push(n);
    }
    Ok(done)
}

/// The writer of a session log. After a write error it stops writing and keeps the message for
/// the status bar; decoding is not affected.
pub struct SessionLog {
    log: Option<EventLog<File>>,
    anchors: AnchorSchedule,
    /// The last outage of the receiver that is in the log, stream seconds.
    back_s: f64,
    path: PathBuf,
    error: Option<String>,
}

impl SessionLog {
    /// Creates the folder and the file of a session started at `now_unix` and writes the header
    /// and the first anchor (stream time 0).
    pub fn open(
        dir: &Path,
        now_unix: f64,
        sample_rate: u32,
        mode: &str,
        decoder: &str,
    ) -> Result<SessionLog, String> {
        let secs = now_unix.max(0.0) as u64;
        let (day, path) = session_paths(dir, secs);
        std::fs::create_dir_all(&day).map_err(|e| format!("{}: {e}", day.display()))?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let header = LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate,
            source: "live".into(),
            mode: mode.into(),
            decoder: decoder.into(),
        };
        let mut log =
            EventLog::new(file, &header).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut anchors = AnchorSchedule::default();
        anchors.due(0.0);
        log.anchor(0.0, now_unix)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(SessionLog {
            log: Some(log),
            anchors,
            back_s: 0.0,
            path,
            error: None,
        })
    }

    /// The file of the log.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The write error, once.
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    /// True while the log is being written.
    pub fn is_writing(&self) -> bool {
        self.log.is_some()
    }

    fn fail(&mut self, e: impl std::fmt::Display) {
        self.log = None;
        self.error = Some(format!("{}: {e}", self.path.display()));
    }

    /// The stream is at `t` by `clock`: writes the anchors of an outage of the receiver that lies before it and is not in the log yet
    /// (T44.41). Returns whether there was one.
    pub fn passes(&mut self, clock: &StreamClock, t: f64) -> bool {
        let mut any = false;
        while let Some(back) = clock.next_break(self.back_s).filter(|b| *b <= t) {
            self.back_s = back;
            any = true;
            if let Some(Err(e)) = self.log.as_mut().map(|l| l.back(clock, back)) {
                self.fail(e);
            }
        }
        any
    }

    /// One engine event; a status event also writes the anchor when it is due. `now_unix` is the
    /// system UTC at this moment.
    pub fn event(&mut self, ev: &EngineEvent, now_unix: f64) {
        let Some(log) = &mut self.log else { return };
        let mut r = log.write(ev);
        if r.is_ok() {
            if let EngineEvent::Status { stream_time_s, .. } = ev {
                if log.may_follow(stream_time_s.max(0.0)) && self.anchors.due(*stream_time_s) {
                    r = log.anchor(*stream_time_s, now_unix);
                }
            }
        }
        if let Err(e) = r {
            self.fail(e);
        }
    }

    /// A mark of the operator at stream time `t` (`bad` covers [`MARK_BAD_SPAN_S`] before it).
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

    /// The state of the radio at stream time `t` (T40.6).
    pub fn rig(&mut self, t: f64, freq_hz: f64, mode: &str) {
        self.record(LogRecord::Rig {
            t,
            freq_hz,
            mode: mode.into(),
        });
    }

    /// What the check after a tuning with the key said (FUNC2.8); `r` is a [`LogRecord::Tune`].
    pub fn tune(&mut self, r: LogRecord) {
        self.record(r);
    }

    /// A contact N1MM has logged or changed, taken at stream time `t` (T16.5).
    pub fn contact(&mut self, t: f64, c: &cw_lang::n1mm::Contact) {
        self.record(LogRecord::Contact {
            t,
            id: c.id.clone(),
            unix_s: c.unix_s,
            call: c.call.clone(),
            freq_hz: c.rx_freq_hz,
            mode: c.mode.clone(),
            original: c.is_original,
        });
    }

    /// A contact was deleted in N1MM (T16.5).
    pub fn contact_deleted(&mut self, t: f64, id: &str) {
        self.record(LogRecord::ContactDeleted { t, id: id.into() });
    }

    fn record(&mut self, r: LogRecord) {
        let Some(log) = &mut self.log else { return };
        if let Err(e) = log.record(&r) {
            self.fail(e);
        }
    }
}

/// True when the mark at `mark_t` (a `bad` one) covers the paragraph `[t_start, t_end]`.
pub fn mark_covers(mark_t: f64, t_start: f64, t_end: f64) -> bool {
    t_end >= mark_t - MARK_BAD_SPAN_S && t_start <= mark_t
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_engine::eventlog::{anchors, read_log};

    fn tmp(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-session-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn file_names_for_a_given_utc() {
        // 2023-11-14 22:13:20 UTC
        assert_eq!(day_name(1_700_000_000), "20231114");
        assert_eq!(log_file_name(1_700_000_000), "20231114-221320.events.jsonl");
        let (day, file) = session_paths(Path::new("/s"), 1_700_000_000);
        assert_eq!(day, Path::new("/s/20231114"));
        assert_eq!(file, Path::new("/s/20231114/20231114-221320.events.jsonl"));
    }

    #[test]
    fn the_default_folder_is_in_the_documents_and_a_setting_wins() {
        assert!(session_dir("").ends_with("Documents/ModernCwDecoder/sessions"));
        assert_eq!(session_dir("  /data/x "), Path::new("/data/x"));
    }

    #[test]
    fn only_eight_digit_names_that_are_old_enough_are_chosen() {
        // now: 2023-11-14 22:13:20
        let now = 1_700_000_000;
        let names: Vec<String> = [
            "20231114",
            "20231113",
            "20231110",
            "20231001",
            "20230101",
            "2023111",
            "202311145",
            "notes",
            "2023-10-01",
            "20231301",
            "latest",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // keep 7 days: the day must have ended more than 7 days ago
        let got = days_to_purge(&names, now, 7);
        assert_eq!(got, vec!["20231001".to_string(), "20230101".to_string()]);
        // 0 = never
        assert!(days_to_purge(&names, now, 0).is_empty());
        // keep 1 day: 20231110 goes too, yesterday and today do not
        let got = days_to_purge(&names, now, 1);
        assert!(got.contains(&"20231110".to_string()));
        assert!(!got.contains(&"20231113".to_string()) && !got.contains(&"20231114".to_string()));
    }

    #[test]
    fn purging_deletes_only_old_day_folders_inside_the_session_folder() {
        let d = tmp("purge");
        for n in ["20230101", "20231114", "keepme", "2023010"] {
            std::fs::create_dir_all(d.join(n)).unwrap();
            std::fs::write(d.join(n).join("f.txt"), "x").unwrap();
        }
        // a file named like an old day is not a folder: left alone
        std::fs::write(d.join("20220101"), "x").unwrap();
        let outside = tmp("purge-outside");
        std::fs::write(outside.join("precious"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, d.join("20200101")).unwrap();
        let done = purge_old_days(&d, 1_700_000_000, 30).unwrap();
        assert_eq!(done, vec!["20230101".to_string()]);
        assert!(!d.join("20230101").exists());
        for n in ["20231114", "keepme", "2023010", "20220101"] {
            assert!(d.join(n).exists(), "{n}");
        }
        assert!(
            outside.join("precious").exists(),
            "a link is never followed"
        );
        // a missing folder is fine
        assert!(purge_old_days(&d.join("nope"), 1_700_000_000, 30)
            .unwrap()
            .is_empty());
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    fn status(t: f64) -> EngineEvent {
        EngineEvent::Status {
            stream_time_s: t,
            channels: Vec::new(),
            recording_s: None,
            input_peak_dbfs: -30.0,
        }
    }

    #[test]
    fn a_session_log_is_read_by_the_event_log_reader_with_anchors_marks_and_alarms() {
        let d = tmp("log");
        let mut s = SessionLog::open(&d, 1_700_000_000.0, 48_000, "single", "neural").unwrap();
        assert!(s.path().ends_with("20231114/20231114-221320.events.jsonl"));
        s.event(&status(0.5), 1_700_000_000.5);
        s.event(&status(30.0), 1_700_000_030.0);
        s.event(&status(60.5), 1_700_000_060.5);
        s.mark(61.0, "bad", "CQ TEST");
        s.mycall("exact", "SP9XYZ", 1, 50.0, 51.0);
        s.rig(61.5, 7_030_000.0, "CW");
        assert!(s.is_writing());
        let file = File::open(s.path()).unwrap();
        let recs = read_log(std::io::BufReader::new(file)).unwrap();
        assert!(
            matches!(&recs[0], LogRecord::Header(h) if h.sample_rate == 48_000 && h.source == "live")
        );
        let a = anchors(&recs);
        // at the start and after a minute of stream time, not on every status event
        assert_eq!(a.len(), 2);
        assert!((a[1].t_stream - 60.5).abs() < 1e-9);
        assert!(recs.iter().any(|r| matches!(r, LogRecord::Mark { kind, text, .. } if kind == "bad" && text == "CQ TEST")));
        assert!(recs
            .iter()
            .any(|r| matches!(r, LogRecord::Mycall { heard, .. } if heard == "SP9XYZ")));
        assert_eq!(
            cw_engine::eventlog::qrg_at(&recs, 70.0),
            Some((7_030_000.0, "CW".to_string()))
        );
        // a second session in the same second does not overwrite the first
        assert!(SessionLog::open(&d, 1_700_000_000.0, 48_000, "single", "neural").is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn an_rtty_line_break_is_in_the_session_log_and_the_replay_breaks_the_line() {
        use cw_core::decoder::DecodedChar;
        let d = tmp("linebreak");
        let mut s = SessionLog::open(&d, 1_700_000_000.0, 48_000, "single", "rtty").unwrap();
        let ev = |ch: DecodedChar| EngineEvent::Char { channel: 1, ch };
        let letter =
            |c: &str, t: f64| DecodedChar::new(cw_core::token::encode(c).unwrap()[0], t, 0.9);
        s.event(&ev(letter("C", 1.0)), 1_700_000_001.0);
        s.event(&ev(DecodedChar::line_break(1.1, 0.9)), 1_700_000_001.1);
        s.event(&ev(letter("Q", 1.2)), 1_700_000_001.2);
        let file = File::open(s.path()).unwrap();
        let recs = read_log(std::io::BufReader::new(file)).unwrap();
        assert_eq!(cw_engine::channel_text(&recs, 1), "C\nQ");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_write_error_is_a_message_and_not_a_panic() {
        // a folder that cannot be created on any system: below a regular file
        let blocker =
            cw_testkit::temp_dir().join(format!("cw-session-{}-no-such", std::process::id()));
        std::fs::write(&blocker, b"").unwrap();
        let r = SessionLog::open(
            &blocker.join("sessions"),
            1_700_000_000.0,
            8000,
            "single",
            "classic",
        );
        assert!(r.is_err());
        std::fs::remove_file(&blocker).ok();
        // a log whose file went away mid-run keeps going without panicking
        let d = tmp("err");
        let mut s = SessionLog::open(&d, 1_700_000_000.0, 8000, "single", "classic").unwrap();
        s.fail("disk full");
        assert!(!s.is_writing());
        s.event(&status(1.0), 1.0);
        s.mark(1.0, "bad", "");
        let e = s.take_error().unwrap();
        assert!(e.contains("disk full"));
        assert!(s.take_error().is_none());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_bad_mark_covers_fifteen_seconds_before_it() {
        assert!(mark_covers(100.0, 90.0, 95.0));
        assert!(mark_covers(100.0, 99.0, 120.0));
        assert!(mark_covers(100.0, 80.0, 86.0));
        assert!(!mark_covers(100.0, 60.0, 84.0));
        assert!(!mark_covers(100.0, 101.0, 110.0));
    }
}
