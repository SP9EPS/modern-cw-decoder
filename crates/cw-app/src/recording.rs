//! Pure helpers for recordings: file names, folder, transcript text.

use crate::state::RecChar;
use std::path::PathBuf;

pub use cw_engine::utc::utc_stamp;

/// File name `rec-YYYYMMDD-HHMMSS.wav`.
pub fn rec_file_name(unix_s: u64) -> String {
    format!("rec-{}.wav", utc_stamp(unix_s))
}

/// `<home>/Documents/ModernCwDecoder`, with `<home>` from `USERPROFILE` (Windows) or `HOME`.
pub fn recordings_dir() -> PathBuf {
    home().join("Documents").join("ModernCwDecoder")
}

#[cfg(not(test))]
fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The tests have a home of their own: a session log starts with every reception, and it must not go to the user's folder.
#[cfg(test)]
fn home() -> PathBuf {
    cw_testkit::temp_dir().join("home")
}

/// Transcript for labelling: one line `channel<TAB>time_s<TAB>character`, times relative
/// to the start of the recording.
pub fn format_rec_log(log: &[RecChar]) -> String {
    let mut out = String::from("# channel\ttime_s\tcharacter\n");
    for c in log {
        let ch = if c.text == " " {
            "<space>"
        } else {
            c.text.as_str()
        };
        out.push_str(&format!("{}\t{:.3}\t{ch}\n", c.channel, c.time_s));
    }
    out
}

pub use cw_engine::paragraph::mmss;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_known_dates() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(951_782_400), "20000229-000000"); // leap day
        assert_eq!(utc_stamp(1_700_000_000), "20231114-221320");
        assert_eq!(utc_stamp(1_767_225_599), "20251231-235959");
        assert_eq!(utc_stamp(1_767_225_600), "20260101-000000");
    }

    #[test]
    fn file_name_shape() {
        assert_eq!(rec_file_name(1_700_000_000), "rec-20231114-221320.wav");
    }

    #[test]
    fn dir_ends_with_app_folder() {
        assert!(recordings_dir().ends_with("Documents/ModernCwDecoder"));
        assert!(
            recordings_dir().starts_with(cw_testkit::temp_dir()),
            "a test writes nothing into the home of the user"
        );
    }

    #[test]
    fn log_format() {
        let log = vec![
            RecChar {
                channel: 0,
                time_s: 1.5,
                text: "C".into(),
            },
            RecChar {
                channel: 0,
                time_s: 2.0,
                text: " ".into(),
            },
        ];
        let t = format_rec_log(&log);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "0\t1.500\tC");
        assert_eq!(lines[2], "0\t2.000\t<space>");
        assert_eq!(format_rec_log(&[]).lines().count(), 1);
    }
}
