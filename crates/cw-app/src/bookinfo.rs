//! State of the callsign book (`MASTER.SCP`) and why the marks `√` (callsign in the book) and
//! `≈` (fits part of it) may be missing from the callsign panel (T24.6).
//!
//! The engine gives a candidate a status only when the whole chain is present: the context
//! switched on, the language model file found, a neural decoder (the classic one has no scorer,
//! so no book is loaded) and the book file itself. Any missing link silently gives no marks;
//! this module names the first missing one.

use crate::settings::find_book;
use cw_lang::{ActiveCalls, CallBook};
use std::path::{Path, PathBuf};

/// Result of looking for and reading the book.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum BookReport {
    /// Not looked for yet.
    #[default]
    Unknown,
    /// Read: where from and how many callsigns.
    Loaded {
        /// The file that was read.
        path: PathBuf,
        /// Number of callsigns in it.
        count: usize,
        /// The release from the header (`# Release …`), when the file has a valid one (T-R10).
        release: Option<String>,
    },
    /// No file at the configured path (relative to the program or to the working directory).
    NotFound {
        /// The path from the settings.
        wanted: String,
    },
    /// The file exists but cannot be read.
    Unreadable {
        /// The file.
        path: PathBuf,
        /// The reason.
        error: String,
    },
}

/// Looks for the book as the engine does (`find_book`, shared with the context configuration)
/// and reads it. The report carries the path actually used.
pub fn probe(rel: &str, exe_dir: Option<&Path>, cwd: &Path) -> (BookReport, Option<CallBook>) {
    match find_book(rel, exe_dir, cwd) {
        None => (
            BookReport::NotFound {
                wanted: rel.to_string(),
            },
            None,
        ),
        Some(path) => match CallBook::load_with_release(&path) {
            Ok((book, release)) => (
                BookReport::Loaded {
                    path,
                    count: book.len(),
                    release,
                },
                Some(book),
            ),
            Err(e) => (
                BookReport::Unreadable {
                    path,
                    error: e.to_string(),
                },
                None,
            ),
        },
    }
}

/// Result of looking for the callsigns of ordinary traffic (`active-calls.txt`, T67.68).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum ActiveReport {
    /// There is no such file: the program works with the book alone.
    #[default]
    Missing,
    /// Read: how many callsigns and, when the file says so, the first and the last day of its spots (`2026-10-15`).
    Loaded {
        /// Number of callsigns in it.
        count: usize,
        /// The days.
        days: Option<[String; 2]>,
    },
    /// The file is there, but it cannot be read or is no such list: the program works without it.
    Unusable {
        /// The file.
        path: PathBuf,
        /// The reason.
        error: String,
    },
}

/// Looks for the callsigns of ordinary traffic as the context configuration does, reads them and joins them with `book`.
pub fn probe_active(
    book: Option<&CallBook>,
    exe_dir: Option<&Path>,
    cwd: &Path,
) -> (ActiveReport, Option<CallBook>) {
    let Some(path) = crate::models::find_active_calls(exe_dir, cwd) else {
        return (ActiveReport::Missing, None);
    };
    match ActiveCalls::load(&path) {
        Ok(list) => {
            let days = list.days().map(|d| d.map(String::from));
            let count = list.len();
            let joined = book.map(|b| b.joined(&list));
            (ActiveReport::Loaded { count, days }, joined)
        }
        Err(e) => {
            let error = e.to_string();
            (ActiveReport::Unusable { path, error }, None)
        }
    }
}

/// The line about that list under the callsign database in the settings: the text of the language and what goes into its places; `None`
/// when there is nothing to say. `many`: the decoder of many stations has the list too (`cw_engine::ACTIVE_CALLS_FOR_MANY`); without it the
/// line speaks of one station.
pub fn active_line(s: &crate::strings::Strings, list: &ActiveReport, many: bool) -> Option<String> {
    use crate::strings::fill;
    match list {
        ActiveReport::Missing => None,
        ActiveReport::Loaded { count, days } => {
            let days = match days {
                Some([a, b]) => format!("{a} – {b}"),
                None => cw_lang::active::ACTIVE_CALLS_FILE.to_string(),
            };
            let text = if many {
                s.active_calls
            } else {
                s.active_calls_one
            };
            Some(fill(text, &[&count.to_string(), &days]))
        }
        ActiveReport::Unusable { path, .. } => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Some(fill(s.active_calls_bad, &[&name]))
        }
    }
}

/// The first link of the chain that is missing, in the order the engine needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarksBlock {
    /// "Context" is switched off in the settings.
    ContextOff,
    /// The language model file was not found (the context needs it).
    LmMissing,
    /// The classic decoder is in use: it has no scorer, so the book is not used.
    ClassicDecoder,
    /// The book file was not found or cannot be read.
    BookUnavailable,
}

/// Why no callsign gets a mark, or `None` when nothing stands in the way.
pub fn marks_blocker(
    context: bool,
    lm_found: bool,
    neural_decoder: bool,
    book: &BookReport,
) -> Option<MarksBlock> {
    if !context {
        Some(MarksBlock::ContextOff)
    } else if !lm_found {
        Some(MarksBlock::LmMissing)
    } else if !neural_decoder {
        Some(MarksBlock::ClassicDecoder)
    } else if !matches!(book, BookReport::Loaded { .. }) {
        Some(MarksBlock::BookUnavailable)
    } else {
        None
    }
}

/// One English line for `--self-check`.
pub fn selfcheck_line(book: &BookReport) -> String {
    match book {
        BookReport::Loaded { path, count, .. } => {
            format!("{count} callsigns from {}", path.display())
        }
        BookReport::NotFound { wanted } => format!("not found ({wanted})"),
        BookReport::Unreadable { path, error } => {
            format!("{} cannot be read: {error}", path.display())
        }
        BookReport::Unknown => "not checked".to_string(),
    }
}

/// One English line about the callsigns of ordinary traffic for `--self-check`.
pub fn selfcheck_active(list: &ActiveReport) -> String {
    match list {
        ActiveReport::Missing => "not found (the database alone is used)".to_string(),
        ActiveReport::Loaded { count, days } => match days {
            Some([a, b]) => format!("{count} callsigns, {a} to {b}"),
            None => format!("{count} callsigns"),
        },
        ActiveReport::Unusable { path, error } => {
            format!("{} cannot be used: {error}", path.display())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cwapp-book-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_book_is_found_next_to_the_program_from_any_working_directory() {
        // package layout: <program dir>\data\MASTER.SCP, started from an unrelated directory
        let pkg = tmp("pkg");
        std::fs::create_dir_all(pkg.join("data")).unwrap();
        std::fs::write(pkg.join("data/MASTER.SCP"), "# c\nSP9ABC\nDL1XYZ\n").unwrap();
        let elsewhere = tmp("elsewhere");
        let (rep, book) = probe("data/MASTER.SCP", Some(&pkg), &elsewhere);
        assert_eq!(
            rep,
            BookReport::Loaded {
                path: pkg.join("data/MASTER.SCP"),
                count: 2,
                release: None,
            }
        );
        assert_eq!(book.unwrap().len(), 2);
        // an absolute path is used as it is, wherever the program is
        let abs = pkg.join("data/MASTER.SCP");
        let (rep, _) = probe(abs.to_str().unwrap(), None, &elsewhere);
        assert!(matches!(rep, BookReport::Loaded { count: 2, .. }));
    }

    #[test]
    fn the_default_path_falls_back_to_the_developer_copy_only() {
        const DEV: &str = "# c\nSP9ABC\nDL1XYZ\nOK1AAA\n";
        let d = tmp("dev-fallback");
        std::fs::create_dir_all(d.join("data/scp")).unwrap();
        std::fs::write(d.join("data/scp/MASTER.SCP"), DEV).unwrap();
        // only data/scp/MASTER.SCP: the default path finds it there
        let (rep, book) = probe("data/MASTER.SCP", Some(&d), &d);
        assert_eq!(
            rep,
            BookReport::Loaded {
                path: d.join("data/scp/MASTER.SCP"),
                count: 3,
                release: None,
            }
        );
        assert_eq!(book.unwrap().len(), 3);
        // both present: the package location data/MASTER.SCP wins
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(d.join("data/MASTER.SCP"), "# c\nSP9ABC\n").unwrap();
        let (rep, _) = probe("data/MASTER.SCP", Some(&d), &d);
        assert!(matches!(
            rep,
            BookReport::Loaded { count: 1, ref path, .. } if *path == d.join("data/MASTER.SCP")
        ));
        // a user-chosen path never falls back, even with the developer copy next to it
        let (rep, book) = probe("data/OTHER.SCP", Some(&d), &d);
        assert_eq!(
            rep,
            BookReport::NotFound {
                wanted: "data/OTHER.SCP".into()
            }
        );
        assert!(book.is_none());
        // an absolute path is used as it is: a missing file there is not replaced by the copy
        let abs = d.join("data/scp/MISSING.SCP");
        let (rep, _) = probe(abs.to_str().unwrap(), None, &d);
        assert!(matches!(rep, BookReport::NotFound { .. }));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_list_of_ordinary_traffic_is_joined_and_a_bad_one_is_reported() {
        use crate::strings::Lang;
        const LIST: &str = "# 15 October to 25 November 2026.\n* 2\nK1ABC 7\nSP9ABC 3\n";
        let d = tmp("active");
        let book = CallBook::from_calls(["DL1XYZ", "SP9ABC"].map(String::from));
        let look = || probe_active(Some(&book), Some(&d), &d);
        assert_eq!(look(), (ActiveReport::Missing, None));
        // the repository, then the package before it
        std::fs::create_dir_all(d.join("databases")).unwrap();
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(d.join("databases/active-calls.txt"), LIST).unwrap();
        let (report, joined) = look();
        let days = Some(["2026-10-15", "2026-11-25"].map(String::from));
        assert_eq!(report, ActiveReport::Loaded { count: 2, days });
        assert_eq!(joined.unwrap().weights(), Some(&[2, 7, 3][..]));
        let en = Lang::En.strings();
        let line = active_line(en, &report, true).unwrap();
        assert!(
            line.contains("2026-10-15") && line.contains("2026-11-25"),
            "{line}"
        );
        // the decoder of many stations does not have the list: the line speaks of one station, in every language
        assert!(!line.contains("one station"), "{line}");
        for lang in Lang::ALL {
            let s = lang.strings();
            let one = active_line(s, &report, false).unwrap();
            assert_ne!(Some(&one), active_line(s, &report, true).as_ref());
            assert!(one.contains("2026-10-15 – 2026-11-25"), "{one}");
        }
        assert!(active_line(en, &report, false)
            .unwrap()
            .contains("one station"));
        assert_eq!(
            selfcheck_active(&report),
            "2 callsigns, 2026-10-15 to 2026-11-25"
        );
        assert!(probe_active(None, Some(&d), &d).1.is_none());
        // no days in the file
        std::fs::write(d.join("data/active-calls.txt"), "* 2\nK1ABC 7\n").unwrap();
        let line = active_line(en, &look().0, false).unwrap();
        assert!(line.contains('1') && !line.contains("2026"), "{line}");
        // empty, damaged, somebody else's and too big
        let big = "#".repeat(cw_core::limits::MAX_ACTIVE_CALLS_BYTES as usize + 1);
        for bad in ["", "* 2\nK1ABC 7\nSP9", "K1ABC\nSP9ABC\n", big.as_str()] {
            std::fs::write(d.join("data/active-calls.txt"), bad).unwrap();
            let (report, joined) = look();
            assert!(matches!(report, ActiveReport::Unusable { .. }) && joined.is_none());
            let line = active_line(en, &report, true).unwrap();
            assert!(line.contains("active-calls.txt"), "{line}");
            assert!(selfcheck_active(&report).contains("cannot be used"));
        }
        assert!(active_line(en, &ActiveReport::Missing, true).is_none());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_release_of_the_book_is_read_with_the_book() {
        let d = tmp("release");
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(
            d.join("data/MASTER.SCP"),
            "!!Order,1,1\r\n#\r\n# Super Check Partial\r\n# Release 2026.12.04\r\nSP9ABC\r\n",
        )
        .unwrap();
        let (rep, book) = probe("data/MASTER.SCP", Some(&d), &d);
        assert!(matches!(
            rep,
            BookReport::Loaded { count: 1, ref release, .. } if release.as_deref() == Some("2026.12.04")
        ));
        assert_eq!(book.unwrap().len(), 1);
        // a book without the line is loaded all the same, with no release
        std::fs::write(d.join("data/MASTER.SCP"), "# c\nSP9ABC\n").unwrap();
        let (rep, _) = probe("data/MASTER.SCP", Some(&d), &d);
        assert!(matches!(rep, BookReport::Loaded { release: None, .. }));
    }

    #[test]
    fn a_missing_or_unreadable_book_is_reported() {
        let d = tmp("none");
        let (rep, book) = probe("data/MASTER.SCP", Some(&d), &d);
        assert_eq!(
            rep,
            BookReport::NotFound {
                wanted: "data/MASTER.SCP".into()
            }
        );
        assert!(book.is_none());
        assert_eq!(selfcheck_line(&rep), "not found (data/MASTER.SCP)");
        // a directory is not a file: find_file skips it, so it is "not found", not a crash
        std::fs::create_dir_all(d.join("data/MASTER.SCP")).unwrap();
        assert!(matches!(
            probe("data/MASTER.SCP", Some(&d), &d).0,
            BookReport::NotFound { .. }
        ));
        let rep = BookReport::Unreadable {
            path: "a/b".into(),
            error: "denied".into(),
        };
        assert_eq!(selfcheck_line(&rep), "a/b cannot be read: denied");
    }

    #[test]
    fn the_blocker_names_the_first_missing_link() {
        let ok = BookReport::Loaded {
            path: "x".into(),
            count: 1,
            release: None,
        };
        let none = BookReport::NotFound { wanted: "x".into() };
        assert_eq!(marks_blocker(true, true, true, &ok), None);
        assert_eq!(
            marks_blocker(false, true, true, &ok),
            Some(MarksBlock::ContextOff)
        );
        assert_eq!(
            marks_blocker(true, false, true, &ok),
            Some(MarksBlock::LmMissing)
        );
        // the classic decoder: no marks even with the book loaded (the likely cause on a
        // fresh package without a model directory)
        assert_eq!(
            marks_blocker(true, true, false, &ok),
            Some(MarksBlock::ClassicDecoder)
        );
        assert_eq!(
            marks_blocker(true, true, true, &none),
            Some(MarksBlock::BookUnavailable)
        );
        assert_eq!(
            selfcheck_line(&BookReport::Loaded {
                path: "a/b".into(),
                count: 5,
                release: None,
            }),
            "5 callsigns from a/b"
        );
    }
}
