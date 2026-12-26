//! The contacts of a log against the callsigns the decoder read (T16.5): which entries it confirms, and which it read one letter different, for the
//! operator to look at before the log is sent. A pure function; it changes no log.

use crate::tunecheck::base;
use crate::worked::{CLOSE_AFTER_S, CLOSE_BEFORE_S};
use cw_core::score::{edit_distance_by, has_callsign_form};

/// A reading speaks against an entry only when each of its characters is at least this sure.
pub const MIN_CONF: f32 = 0.6;
/// Two readings are of one station only this close in frequency, Hz.
pub const SAME_STATION_HZ: f64 = 50.0;
/// A reading outweighs the one that confirms the entry when it was heard this many times as often.
pub const OUTWEIGHS: u32 = 2;

/// An entry of the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The callsign logged.
    pub call: String,
    /// When it was logged, Unix seconds.
    pub unix_s: f64,
}

/// A callsign the decoder read (the last state of a candidate).
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The text, `?` for doubtful characters.
    pub text: String,
    /// How many times it was heard.
    pub seen: u32,
    /// The lowest confidence of a character.
    pub min_conf: f32,
    /// Whether the callsign book has it.
    pub in_book: bool,
    /// The time of its first character, Unix seconds.
    pub from_s: f64,
    /// The time of its last character, Unix seconds.
    pub to_s: f64,
    /// The lowest and the highest frequency it was read on, Hz.
    pub freq_hz: (f64, f64),
}

/// What the readings say of an entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict<'a> {
    /// The same callsign was read.
    Confirmed,
    /// This reading speaks against it.
    Check(&'a Reading),
    /// Neither.
    NotRead,
}

/// Whether the reading was on the air around the time of the entry.
fn is_near(e: &Entry, r: &Reading) -> bool {
    r.to_s >= e.unix_s - CLOSE_AFTER_S && r.from_s <= e.unix_s + CLOSE_BEFORE_S
}

/// Whether `read` is `logged` with one letter wrong, missing or too many, or with two neighbours swapped. A reading that only lost the start or
/// the end of the callsign is no other callsign, unless what it lost is a letter logged twice (`SSP9ABC`), a common slip of the fingers.
fn is_slip(logged: &str, read: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (logged.chars().collect(), read.chars().collect());
    let twice = |x: Option<&char>, y: Option<&char>| a.len() == b.len() + 1 && x == y;
    let cut_start = logged.ends_with(read) && !twice(a.first(), a.get(1));
    let cut_end = logged.starts_with(read) && !twice(a.last(), a.iter().rev().nth(1));
    if a == b || cut_start || cut_end {
        return false;
    }
    let swapped = || {
        let diff: Vec<usize> = (0..a.len()).filter(|&i| a.get(i) != b.get(i)).collect();
        a.len() == b.len()
            && matches!(diff[..], [i, j] if j == i + 1 && a[i] == b[j] && a[j] == b[i])
    };
    edit_distance_by(&a, &b, |x, y| x == y) == 1 || swapped()
}

/// Whether two readings can be of one station.
fn same_station(a: &Reading, b: &Reading) -> bool {
    a.freq_hz.0 <= b.freq_hz.1 + SAME_STATION_HZ && b.freq_hz.0 <= a.freq_hz.1 + SAME_STATION_HZ
}

/// What `readings` say of the entry `i` of `log`; `None` when there is no such entry.
pub fn check<'a>(log: &[Entry], i: usize, readings: &'a [Reading]) -> Option<Verdict<'a>> {
    let e = log.get(i)?;
    let call = base(&e.call);
    // another station worked at about the same time was read rightly
    let is_other = |read: &str| {
        log.iter().any(|o| {
            (o.unix_s - e.unix_s).abs() <= CLOSE_AFTER_S + CLOSE_BEFORE_S && base(&o.call) == read
        })
    };
    let near = || readings.iter().filter(|r| is_near(e, r));
    let confirms = near()
        .filter(|r| base(&r.text) == call)
        .max_by_key(|r| r.seen);
    let against = near()
        .filter(|r| {
            let read = base(&r.text);
            has_callsign_form(read)
                && r.min_conf >= MIN_CONF
                && (r.seen >= 2 || r.in_book)
                && is_slip(call, read)
                && !is_other(read)
        })
        .filter(|r| {
            confirms
                .is_none_or(|c| same_station(c, r) && r.seen >= c.seen.saturating_mul(OUTWEIGHS))
        })
        .max_by(|a, b| {
            let key = |r: &Reading| (r.seen, r.in_book);
            key(a).cmp(&key(b)).then(a.min_conf.total_cmp(&b.min_conf))
        });
    Some(match (against, confirms) {
        (Some(r), _) => Verdict::Check(r),
        (None, Some(_)) => Verdict::Confirmed,
        (None, None) => Verdict::NotRead,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(call: &str, unix_s: f64) -> Entry {
        Entry {
            call: call.into(),
            unix_s,
        }
    }

    /// Heard twice, on 600 Hz, ending 5 s before the entry at 1000 s.
    fn read(text: &str) -> Reading {
        Reading {
            text: text.into(),
            seen: 2,
            min_conf: 0.9,
            in_book: false,
            from_s: 980.0,
            to_s: 995.0,
            freq_hz: (598.0, 602.0),
        }
    }

    /// `ok`, `-` (not read) or the callsign that speaks against the entry.
    fn said(logged: &str, readings: &[Reading]) -> String {
        match check(&[entry(logged, 1000.0)], 0, readings).unwrap() {
            Verdict::Confirmed => "ok".into(),
            Verdict::NotRead => "-".into(),
            Verdict::Check(r) => r.text.clone(),
        }
    }

    #[test]
    fn the_kinds_of_slips() {
        for (logged, heard, want) in [
            ("SP9ABC", "SP9ABC", "ok"),
            ("SP9ABC/P", "SP9ABC", "ok"),
            ("SP9ABC", "SP9ABD", "SP9ABD"),
            ("SP9AB", "SP9ABC", "SP9ABC"),
            ("SP9ABBC", "SP9ABC", "SP9ABC"),
            ("SP9BAC", "SP9ABC", "SP9ABC"),
            ("SSP9ABC", "SP9ABC", "SP9ABC"),
            ("SP9ABCC", "SP9ABC", "SP9ABC"),
            ("SSP9ABC", "P9ABC", "-"),
            // cut at an end, two letters, doubtful, no callsign
            ("SP9ABC", "P9ABC", "-"),
            ("SP9ABC", "SP9AB", "-"),
            ("SP9ABC", "SP9XYC", "-"),
            ("SP9ABC", "SP9AB?", "-"),
            ("K1A", "KIA", "-"),
        ] {
            assert_eq!(said(logged, &[read(heard)]), want, "{logged} {heard}");
        }
        assert_eq!(said("SP9ABC", &[]), "-");
        assert!(check(&[], 0, &[]).is_none());
    }

    #[test]
    fn a_weak_reading_does_not_speak_against_an_entry() {
        let once = Reading {
            seen: 1,
            ..read("SP9ABD")
        };
        assert_eq!(said("SP9ABC", std::slice::from_ref(&once)), "-");
        let known = Reading {
            in_book: true,
            ..once
        };
        assert_eq!(said("SP9ABC", &[known]), "SP9ABD");
        let unsure = Reading {
            min_conf: 0.59,
            ..read("SP9ABD")
        };
        assert_eq!(said("SP9ABC", &[unsure]), "-");
    }

    #[test]
    fn only_readings_around_the_time_of_the_entry_count() {
        for (from_s, to_s, want) in [
            (800.0, 879.0, "-"),
            (800.0, 881.0, "ok"),
            (1014.0, 1020.0, "ok"),
            (1016.0, 1020.0, "-"),
            // a station that calls CQ all the time
            (100.0, 3000.0, "ok"),
        ] {
            let r = Reading {
                from_s,
                to_s,
                ..read("SP9ABC")
            };
            assert_eq!(said("SP9ABC", &[r]), want, "{from_s} {to_s}");
        }
    }

    #[test]
    fn a_reading_that_confirms_is_outweighed_only_on_its_own_frequency() {
        let sure = Reading {
            seen: 4,
            ..read("SP9ABD")
        };
        assert_eq!(said("SP9ABC", &[read("SP9ABC"), sure.clone()]), "SP9ABD");
        assert_eq!(said("SP9ABC", &[read("SP9ABC"), read("SP9ABD")]), "ok");
        let elsewhere = Reading {
            freq_hz: (700.0, 700.0),
            ..sure
        };
        assert_eq!(said("SP9ABC", &[read("SP9ABC"), elsewhere]), "ok");
    }

    #[test]
    fn a_station_that_is_in_the_log_too_is_no_slip() {
        let readings = [read("SP9ABD")];
        let log = [entry("SP9ABC", 1000.0), entry("SP9ABD", 1060.0)];
        assert_eq!(check(&log, 0, &readings), Some(Verdict::NotRead));
        assert_eq!(check(&log, 1, &readings), Some(Verdict::Confirmed));
        let log = [entry("SP9ABC", 1000.0), entry("SP9ABD", 9000.0)];
        assert!(matches!(check(&log, 0, &readings), Some(Verdict::Check(_))));
    }
}
