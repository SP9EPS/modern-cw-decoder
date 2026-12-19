//! UTC date and time from Unix seconds, without a time library (std has no calendar).
//!
//! Pure functions; the library never reads the clock (callers pass the time in).

/// Calendar date and time of day in UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    /// Year (four digits for 0000..=9999).
    pub year: i64,
    /// Month 1-12.
    pub month: u32,
    /// Day of month 1-31.
    pub day: u32,
    /// Hour 0-23.
    pub hour: u32,
    /// Minute 0-59.
    pub minute: u32,
    /// Second 0-59.
    pub second: u32,
}

/// Date and time of day of a Unix time in UTC (civil date by Howard Hinnant's algorithm).
pub fn civil_from_unix(unix_s: u64) -> Civil {
    let days = (unix_s / 86_400) as i64;
    let rem = unix_s % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Civil {
        year: y,
        month: m as u32,
        day: d as u32,
        hour: (rem / 3600) as u32,
        minute: (rem % 3600 / 60) as u32,
        second: (rem % 60) as u32,
    }
}

/// Unix time of a UTC date and time; `None` for a field out of range, a day the month does
/// not have (e.g. 29 February of a common year) or a time before 1970.
pub fn unix_from_civil(c: Civil) -> Option<u64> {
    if !(1..=12).contains(&c.month) || c.hour > 23 || c.minute > 59 || c.second > 59 {
        return None;
    }
    let leap = (c.year % 4 == 0 && c.year % 100 != 0) || c.year % 400 == 0;
    let days_in_month = match c.month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if c.day < 1 || c.day > days_in_month {
        return None;
    }
    let y = c.year - i64::from(c.month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(c.month);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(c.day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs =
        days * 86_400 + i64::from(c.hour) * 3600 + i64::from(c.minute) * 60 + i64::from(c.second);
    u64::try_from(secs).ok()
}

/// `YYYYMMDD-HHMMSS` of a Unix time in UTC (recording file names).
pub fn utc_stamp(unix_s: u64) -> String {
    let c = civil_from_unix(unix_s);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

/// `YYYY-MM-DDTHH:MM:SSZ` (ISO 8601) of a Unix time in UTC.
pub fn utc_iso(unix_s: u64) -> String {
    let c = civil_from_unix(unix_s);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

/// Parses exactly `YYYY-MM-DDTHH:MM:SSZ` (the output of [`utc_iso`]); `None` for anything else.
pub fn utc_parse(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 20 {
        return None;
    }
    let sep = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'Z'),
    ];
    if sep.iter().any(|&(i, ch)| b[i] != ch) {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<u32> {
        let part = &b[from..to];
        if part.iter().all(u8::is_ascii_digit) {
            std::str::from_utf8(part).ok()?.parse().ok()
        } else {
            None
        }
    };
    unix_from_civil(Civil {
        year: i64::from(num(0, 4)?),
        month: num(5, 7)?,
        day: num(8, 10)?,
        hour: num(11, 13)?,
        minute: num(14, 16)?,
        second: num(17, 19)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates_format_correctly() {
        assert_eq!(utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_iso(951_782_400), "2000-02-29T00:00:00Z"); // leap day, century rule
        assert_eq!(utc_iso(1_709_164_800), "2024-02-29T00:00:00Z"); // leap day
        assert_eq!(utc_iso(1_709_251_199), "2024-02-29T23:59:59Z");
        assert_eq!(utc_iso(1_709_251_200), "2024-03-01T00:00:00Z");
        assert_eq!(utc_iso(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(utc_iso(1_767_225_599), "2025-12-31T23:59:59Z");
        assert_eq!(utc_iso(1_767_225_600), "2026-01-01T00:00:00Z");
        assert_eq!(utc_iso(1_795_824_000), "2026-11-28T00:00:00Z"); // CQ WW CW weekend
    }

    #[test]
    fn stamp_keeps_the_recording_name_format() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(951_782_400), "20000229-000000");
        assert_eq!(utc_stamp(1_700_000_000), "20231114-221320");
    }

    #[test]
    fn parse_is_the_inverse_of_format() {
        for t in [
            0u64,
            951_782_400,
            1_709_164_800,
            1_700_000_000,
            1_795_824_000,
            4_102_444_799,
        ] {
            assert_eq!(utc_parse(&utc_iso(t)), Some(t), "{t}");
        }
        // every 1000003 s over ~30 years, through leap days
        let mut t = 0u64;
        while t < 1_000_000_000 {
            assert_eq!(utc_parse(&utc_iso(t)), Some(t));
            t += 1_000_003;
        }
    }

    #[test]
    fn parse_rejects_bad_input() {
        for bad in [
            "",
            "2026-11-28",
            "2026-11-28T00:00:00",
            "2026-11-28 00:00:00Z",
            "2026-11-28T00:00:00+01:00",
            "2026-13-01T00:00:00Z",
            "2026-02-29T00:00:00Z", // 2026 is not a leap year
            "2026-04-31T00:00:00Z",
            "2026-11-28T24:00:00Z",
            "2026-11-28T00:60:00Z",
            "2026-11-28T00:00:60Z",
            "1969-12-31T23:59:59Z",
            "+026-11-28T00:00:00Z",
        ] {
            assert_eq!(utc_parse(bad), None, "{bad}");
        }
        assert_eq!(utc_parse("2024-02-29T12:00:00Z"), Some(1_709_208_000));
    }
}
