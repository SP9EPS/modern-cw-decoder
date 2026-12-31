//! The callsigns of ordinary traffic with their weights (`active-calls.txt`, T67.68): a second file beside the callsign book.

use crate::error::LangError;
use cw_core::limits::MAX_ACTIVE_CALLS_BYTES;
use std::path::Path;

/// The name of the file, in `databases/` of the repository and in `data/` of the package and of the page.
pub const ACTIVE_CALLS_FILE: &str = "active-calls.txt";
/// Largest weight of a callsign in the file (the real ones end below 5000).
pub const MAX_WEIGHT: u32 = 1_000_000;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A list of callsigns with weights, for [`CallBook::joined`](crate::CallBook::joined). The format is in `docs/scp.md`.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveCalls {
    /// Sorted, each callsign once.
    calls: Vec<(String, u32)>,
    rest: u32,
    days: Option<[String; 2]>,
}

impl ActiveCalls {
    /// Reads the file. One that is larger than [`MAX_ACTIVE_CALLS_BYTES`] or not such a list is an error.
    pub fn load(path: &Path) -> Result<Self, LangError> {
        Self::from_bytes(&cw_core::limits::read_file_capped(
            path,
            MAX_ACTIVE_CALLS_BYTES,
        )?)
    }

    /// The same for the contents of a file already in memory (the page). A list is taken as a whole or not at all: every line has to be
    /// a comment (`#`), the one line `* WEIGHT` or `CALLSIGN WEIGHT`, the callsigns in ASCII order, and the last line has an end (without
    /// one the file was cut).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LangError> {
        if bytes.len() as u64 > MAX_ACTIVE_CALLS_BYTES {
            return Err(LangError::Invalid("the list is too large".into()));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| LangError::Invalid("the list is not a text".into()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if !text.ends_with('\n') {
            return Err(LangError::Invalid("the list has no end".into()));
        }
        let (mut calls, mut rest, mut days) = (Vec::<(String, u32)>::new(), None, None);
        for (i, line) in text.lines().enumerate() {
            let wrong = || LangError::Invalid(format!("line {} of the list", i + 1));
            let line = line.trim_end();
            if let Some(about) = line.strip_prefix('#') {
                days = days.or_else(|| days_of(about));
                continue;
            }
            if line.is_empty() {
                continue;
            }
            let (call, weight) = line.split_once(' ').ok_or_else(wrong)?;
            // 0 is for the line `*` alone: a callsign that the list does not have is then not expected ([`CallBook::expected`](crate::CallBook::expected))
            let least = u32::from(call != "*");
            let weight = weight
                .parse()
                .ok()
                .filter(|w| (least..=MAX_WEIGHT).contains(w));
            let weight: u32 = weight.ok_or_else(wrong)?;
            if call == "*" {
                if rest.replace(weight).is_some() {
                    return Err(wrong());
                }
                continue;
            }
            let in_order = calls
                .last()
                .is_none_or(|(before, _)| before.as_str() < call);
            if !in_order || !cw_core::score::has_callsign_form(call) {
                return Err(wrong());
            }
            calls.push((call.to_string(), weight));
        }
        match rest {
            Some(rest) if !calls.is_empty() => Ok(ActiveCalls { calls, rest, days }),
            _ => Err(LangError::Invalid(
                "no callsigns or no line * in the list".into(),
            )),
        }
    }

    /// The callsigns with their weights, in ASCII order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.calls.iter().map(|(c, w)| (c.as_str(), *w))
    }

    /// The weight of a callsign that the list does not have; 0 = such a callsign is not expected.
    pub fn rest(&self) -> u32 {
        self.rest
    }

    /// Number of callsigns.
    pub fn len(&self) -> usize {
        self.calls.len()
    }

    /// Whether there is no callsign (a list that was read has at least one).
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    /// The first and the last day of the spots the list was made of, as `2026-10-15`, when its description says so.
    pub fn days(&self) -> Option<[&str; 2]> {
        self.days.as_ref().map(|[a, b]| [a.as_str(), b.as_str()])
    }
}

/// The days of a description with `15 October to 25 November 2026` or `20 December 2026 to 5 January 2027` in it.
fn days_of(about: &str) -> Option<[String; 2]> {
    let words: Vec<&str> = about
        .split([' ', ',', '.', '(', ')'])
        .filter(|w| !w.is_empty())
        .collect();
    let to = words.iter().position(|w| *w == "to")?;
    let year = |w: &&str| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit());
    let last_year = *words.get(to + 3).filter(|w| year(w))?;
    let own_year = words[..to].last().copied().filter(|w| year(w));
    let before = &words[..to - usize::from(own_year.is_some())];
    let [.., day, month] = before else {
        return None;
    };
    Some([
        date(day, month, own_year.unwrap_or(last_year))?,
        date(words[to + 1], words[to + 2], last_year)?,
    ])
}

fn date(day: &str, month: &str, year: &str) -> Option<String> {
    let day: u32 = day.parse().ok().filter(|d| (1..=31).contains(d))?;
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    Some(format!("{year}-{month:02}-{day:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "# Callsigns.\n# Made from spots, 15 October to 25 November 2026.\n* 20\nDL2XYZ 7\nK1ABC 300\n";

    #[test]
    fn a_list_is_read_with_its_weights_and_days() {
        for text in [
            LIST.to_string(),
            LIST.replace('\n', "\r\n"),
            format!("\u{feff}{LIST}"),
        ] {
            let a = ActiveCalls::from_bytes(text.as_bytes()).unwrap();
            let rows: Vec<_> = a.iter().collect();
            assert_eq!(rows, [("DL2XYZ", 7), ("K1ABC", 300)]);
            assert_eq!((a.len(), a.is_empty(), a.rest()), (2, false, 20));
            assert_eq!(a.days(), Some(["2026-10-15", "2026-11-25"]));
        }
        let none = ActiveCalls::from_bytes(b"* 1\nK1ABC 3\n").unwrap();
        assert_eq!(none.days(), None);
    }

    #[test]
    fn the_line_of_the_others_may_say_that_they_are_not_expected() {
        let a = ActiveCalls::from_bytes(b"* 0\nK1ABC 3\n").unwrap();
        assert_eq!((a.rest(), a.len()), (0, 1));
        // a callsign with a line was heard
        assert!(ActiveCalls::from_bytes(b"* 0\nK1ABC 0\n").is_err());
    }

    #[test]
    fn the_days_may_be_of_two_years_and_other_words_are_no_days() {
        let two = days_of(" 20 December 2026 to 5 January 2027.").unwrap();
        assert_eq!(two, ["2026-12-20", "2027-01-05"]);
        for x in [
            "to",
            "a to b",
            "2026 to 5 May 2026",
            "5 to 6 May 2026",
            "40 May to 6 May 2026",
            "5 May to 6 Mai 2026",
            "1 May to",
        ] {
            assert_eq!(days_of(x), None, "{x}");
        }
    }

    #[test]
    fn a_file_that_is_no_such_list_is_refused_as_a_whole() {
        let big = vec![b'#'; MAX_ACTIVE_CALLS_BYTES as usize + 1];
        let bad: [&[u8]; 15] = [
            b"",
            b"# only words\n",
            b"* 20\n",
            b"K1ABC 3\n",
            b"* 20\nK1ABC\n",
            b"* 20\nK1ABC 0\n",
            b"* 20\nK1ABC -3\n",
            b"* 20\nK1ABC 3 4\n",
            b"* 20\nK1ABC 99999999999\n",
            b"* 20\n* 20\nK1ABC 3\n",
            b"* 20\nK1ABC 3\nDL2XYZ 3\n",
            b"* 20\nHELLO 3\n",
            // cut in the middle of a line
            b"* 20\nK1ABC 30",
            b"\xff\xfe\x00K1ABC 3\n",
            &big,
        ];
        for b in bad {
            let head = String::from_utf8_lossy(&b[..b.len().min(30)]).to_string();
            assert!(ActiveCalls::from_bytes(b).is_err(), "{head}");
        }
    }

    #[test]
    fn a_file_is_loaded_and_a_missing_one_is_an_error() {
        let f = cw_testkit::temp_dir().join(format!("cw-active-{}.txt", std::process::id()));
        std::fs::write(&f, LIST).unwrap();
        let a = ActiveCalls::load(&f).unwrap();
        std::fs::remove_file(&f).ok();
        assert_eq!(a, ActiveCalls::from_bytes(LIST.as_bytes()).unwrap());
        assert!(ActiveCalls::load(&f).is_err());
    }

    /// The file of the repository.
    #[test]
    fn the_file_in_databases_is_such_a_list() {
        let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../databases/active-calls.txt");
        let a = ActiveCalls::load(&f).unwrap();
        assert_eq!((a.len(), a.rest()), (64_139, 0));
        assert_eq!(a.days(), Some(["2025-12-14", "2026-11-25"]));
        // callsigns with a stroke (T67.81)
        let text = std::fs::read_to_string(&f).unwrap();
        let strokes = (text.lines()).filter(|l| l.contains('/') && !l.starts_with('#'));
        assert_eq!(strokes.count(), 6110);
    }
}
