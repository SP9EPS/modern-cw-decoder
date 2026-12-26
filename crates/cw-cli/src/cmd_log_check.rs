//! `cw-cli log-check`: after a contest, the callsigns logged in N1MM against the ones the program read (T16.5). Both are in the session logs
//! of the window (SPEC §12.5); the report is for the operator, and no log is changed.

use anyhow::{bail, Context, Result};
use clap::Args;
use cw_engine::eventlog::{anchors, read_log, stream_to_unix, LogRecord, ANCHOR_PERIOD_S};
use cw_engine::utc::utc_iso;
use cw_lang::logcheck::{check, Entry, Reading, Verdict};
use cw_lang::worked::ModeKind;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Arguments of `log-check`.
#[derive(Args)]
pub struct LogCheckArgs {
    /// Session logs (`*.events.jsonl`) or folders with them; the folder of all sessions works too.
    #[arg(required = true)]
    pub paths: Vec<PathBuf>,
    /// Also list the contacts whose callsign was not read.
    #[arg(long)]
    pub all: bool,
}

/// A contact as the log has it last.
#[derive(Clone, Debug, PartialEq)]
struct Logged {
    entry: Entry,
    freq_hz: f64,
    mode: ModeKind,
    original: bool,
}

/// What the session logs hold together.
#[derive(Default)]
struct Sessions {
    /// By the identifier N1MM gives.
    contacts: BTreeMap<String, Logged>,
    readings: Vec<Reading>,
    /// When the program was receiving, Unix seconds.
    spans: Vec<(f64, f64)>,
}

impl Sessions {
    /// Adds one session; sessions come in the order of time, because a later one can change a contact of an earlier one.
    fn add(&mut self, records: Vec<LogRecord>) {
        let anchors = anchors(&records);
        let unix = |t: f64| stream_to_unix(&anchors, t);
        // an anchor is written every minute, so the program ran for up to that long after the last one
        let (first, last) = (anchors.first(), anchors.last());
        if let (Some(a), Some(b)) = (first, last) {
            self.spans.push((a.unix_s, b.unix_s + ANCHOR_PERIOD_S));
        }
        let mut calls = BTreeMap::new();
        for r in records {
            match r {
                LogRecord::Contact {
                    id,
                    unix_s,
                    call,
                    freq_hz,
                    mode,
                    original,
                    ..
                } => {
                    let entry = Entry {
                        call,
                        unix_s: unix_s as f64,
                    };
                    let mode = ModeKind::of(&mode);
                    self.contacts.insert(
                        id,
                        Logged {
                            entry,
                            freq_hz,
                            mode,
                            original,
                        },
                    );
                }
                LogRecord::ContactDeleted { id, .. } => {
                    self.contacts.remove(&id);
                }
                LogRecord::Call {
                    id,
                    text,
                    seen,
                    min_conf,
                    t_first,
                    t_last,
                    status,
                    freq_min_hz,
                    freq_max_hz,
                    ..
                } => {
                    if let (Some(from_s), Some(to_s)) = (unix(t_first), unix(t_last)) {
                        let in_book = status == "exact";
                        let freq_hz = (freq_min_hz, freq_max_hz);
                        calls.insert(
                            id,
                            Reading {
                                text,
                                seen,
                                min_conf,
                                in_book,
                                from_s,
                                to_s,
                                freq_hz,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        self.readings.extend(calls.into_values());
    }

    /// The report; with `all` it also lists the contacts that were not read.
    fn report(&self, all: bool) -> String {
        let mut contacts: Vec<&Logged> = self.contacts.values().collect();
        contacts.sort_by(|a, b| a.entry.unix_s.total_cmp(&b.entry.unix_s));
        let log: Vec<Entry> = contacts.iter().map(|c| c.entry.clone()).collect();
        let (mut confirmed, mut mode, mut passed_on, mut away) = (0, 0, 0, 0);
        let (mut to_check, mut not_read) = (Vec::new(), Vec::new());
        for (i, c) in contacts.iter().enumerate() {
            let t = c.entry.unix_s;
            if !c.original {
                passed_on += 1;
            } else if c.mode == ModeKind::Other {
                mode += 1;
            } else if !self.spans.iter().any(|s| (s.0..=s.1).contains(&t)) {
                away += 1;
            } else {
                let line = format!(
                    "{}  {:>9.1} kHz  {:<12}",
                    utc_iso(t.max(0.0) as u64),
                    c.freq_hz / 1000.0,
                    c.entry.call
                );
                match check(&log, i, &self.readings) {
                    Some(Verdict::Confirmed) => confirmed += 1,
                    Some(Verdict::Check(r)) => to_check.push(format!(
                        "{line}  read {} {}x, confidence {:.2}{}",
                        r.text,
                        r.seen,
                        r.min_conf,
                        if r.in_book {
                            ", in the callsign book"
                        } else {
                            ""
                        }
                    )),
                    Some(Verdict::NotRead) | None => not_read.push(line.trim_end().to_string()),
                }
            }
        }
        let checked = confirmed + to_check.len() + not_read.len();
        let mut out = format!(
            "contacts in the log: {}, compared: {checked}\n  confirmed: {confirmed}\n  to check:  {}\n  not read:  {}\n",
            contacts.len(),
            to_check.len(),
            not_read.len()
        );
        for (n, why) in [
            (away, "logged while the program was not receiving"),
            (mode, "in a mode it does not read"),
            (passed_on, "logged on another computer"),
        ] {
            if n > 0 {
                out += &format!("left out, {why}: {n}\n");
            }
        }
        let mut list = |title: &str, lines: &[String]| {
            if !lines.is_empty() {
                out += &format!("\n{title}\n{}\n", lines.join("\n"));
            }
        };
        list("To check (logged, then what the program read):", &to_check);
        if all {
            list("Not read:", &not_read);
        }
        out
    }
}

/// The session logs in a folder and in its subfolders (one for each day), without following links.
fn logs_in(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
        let e = e.with_context(|| dir.display().to_string())?;
        let (path, kind) = (e.path(), e.file_type()?);
        if kind.is_dir() && depth > 0 {
            logs_in(&path, depth - 1, out)?;
        } else if kind.is_file() && path.to_string_lossy().ends_with(".events.jsonl") {
            out.push(path);
        }
    }
    Ok(())
}

/// Reads the session logs and prints the report. A log that cannot be read is named on stderr and left out.
pub fn run(a: &LogCheckArgs) -> Result<()> {
    let mut files = Vec::new();
    for p in &a.paths {
        if p.is_dir() {
            logs_in(p, 1, &mut files)?;
        } else {
            files.push(p.clone());
        }
    }
    // a file named twice is read once
    files.sort();
    files.dedup();
    let mut sessions = Vec::new();
    for f in &files {
        let read = std::fs::File::open(f)
            .map_err(anyhow::Error::from)
            .and_then(|r| Ok(read_log(std::io::BufReader::new(r))?));
        match read {
            Ok(records) => {
                let start = anchors(&records).first().map(|a| a.unix_s);
                match start {
                    Some(start) => sessions.push((start, records)),
                    None => eprintln!("left out, no UTC time in it: {}", f.display()),
                }
            }
            Err(e) => eprintln!("left out: {}: {e:#}", f.display()),
        }
    }
    if sessions.is_empty() {
        bail!("no session log to read");
    }
    sessions.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut all = Sessions::default();
    for (_, records) in sessions {
        all.add(records);
    }
    if all.contacts.is_empty() {
        bail!("no contacts in the session logs: the program writes them while \"Data from N1MM\" and the session log are on");
    }
    print!("{}", all.report(a.all));
    Ok(())
}
