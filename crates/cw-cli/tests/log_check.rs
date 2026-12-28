//! `cw-cli log-check` on session logs written as the window writes them (T16.5).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_engine::eventlog::{EventLog, LogHeader, LogRecord, EVENTLOG_VERSION};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// 2026-12-23 18:00:00 UTC.
const T0: f64 = 1_798_048_800.0;

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-logcheck-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn log_check(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("log-check")
        .args(args)
        .output()
        .unwrap()
}

/// A session of five minutes that starts at `start`.
fn session(path: &Path, start: f64, records: &[LogRecord]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let header = LogHeader {
        version: EVENTLOG_VERSION,
        sample_rate: 8000,
        source: "live".into(),
        mode: "multi".into(),
        decoder: "neural".into(),
    };
    let mut log = EventLog::new(std::fs::File::create(path).unwrap(), &header).unwrap();
    for i in 0..5 {
        let t = f64::from(i) * 60.0;
        log.anchor(t, start + t).unwrap();
    }
    for r in records {
        log.record(r).unwrap();
    }
}

fn read(id: u32, text: &str, t: f64) -> LogRecord {
    LogRecord::Call {
        id,
        text: text.into(),
        seen: 2,
        min_conf: 0.9,
        mean_conf: 0.95,
        t_first: t - 10.0,
        t_last: t,
        status: "unknown".into(),
        matches: Vec::new(),
        alts: Vec::new(),
        freq_min_hz: 600.0,
        freq_max_hz: 600.0,
        channel: 1,
    }
}

fn contact(id: &str, call: &str, unix_s: f64, mode: &str, original: bool) -> LogRecord {
    LogRecord::Contact {
        t: 0.0,
        id: id.into(),
        unix_s: unix_s as i64,
        call: call.into(),
        freq_hz: 14_028_000.0,
        mode: mode.into(),
        original,
    }
}

#[test]
fn the_report_lists_what_to_check_over_all_sessions() {
    let d = tmpdir("report");
    session(
        &d.join("20261223/20261223-180000.events.jsonl"),
        T0,
        &[
            // a later record of the same candidate counts
            read(1, "SP9AB?", 20.0),
            read(1, "SP9ABC", 25.0),
            contact("a", "SP9ABC", T0 + 30.0, "CW", true),
            read(2, "DL1XYZ", 90.0),
            contact("b", "DL1XYS", T0 + 95.0, "CW", true),
            contact("c", "OK1ZZZ", T0 + 200.0, "CW", true),
            contact("d", "OK2BAD", T0 + 210.0, "CW", true),
            read(3, "F5ABC", 250.0),
            contact("e", "F5ABD", T0 + 255.0, "CW", true),
            contact("f", "G3SSB", T0 + 256.0, "USB", true),
            contact("g", "G3NET", T0 + 257.0, "CW", false),
            contact("h", "G3OFF", T0 + 1800.0, "CW", true),
        ],
    );
    // in the next session one contact is corrected and one deleted
    session(
        &d.join("20261223/20261223-190000.events.jsonl"),
        T0 + 3600.0,
        &[
            contact("e", "F5ABC", T0 + 255.0, "CW", true),
            LogRecord::ContactDeleted {
                t: 1.0,
                id: "d".into(),
            },
        ],
    );
    let dir = d.to_str().unwrap();
    let o = log_check(&[dir]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let want = "\
contacts in the log: 7, compared: 4
  confirmed: 2
  to check:  1
  not read:  1
left out, logged while the program was not receiving: 1
left out, in a mode it does not read: 1
left out, logged on another computer: 1

To check (logged, then what the program read):
2026-12-23T18:01:35Z    14028.0 kHz  DL1XYS        read DL1XYZ 2x, confidence 0.90
";
    assert_eq!(String::from_utf8(o.stdout).unwrap(), want);
    let o = log_check(&["--all", dir]);
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(text.ends_with("\nNot read:\n2026-12-23T18:03:20Z    14028.0 kHz  OK1ZZZ\n"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_damaged_log_is_named_and_nothing_to_compare_is_an_error() {
    let d = tmpdir("damaged");
    let bad = d.join("bad.events.jsonl");
    std::fs::write(&bad, "junk\njunk\n").unwrap();
    let o = log_check(&[d.to_str().unwrap()]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(err.contains("bad.events.jsonl") && err.contains("no session log"));
    let good = d.join("good.events.jsonl");
    session(&good, T0, &[read(1, "SP9ABC", 25.0)]);
    let o = log_check(&[d.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("no contacts"));
    session(&good, T0, &[contact("a", "SP9ABC", T0 + 30.0, "CW", true)]);
    let o = log_check(&[d.to_str().unwrap()]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("bad.events.jsonl"));
    std::fs::remove_dir_all(&d).ok();
}
