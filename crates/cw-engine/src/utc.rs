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

/// The most points a [`StreamClock`] keeps; the oldest go first.
const CLOCK_POINTS: usize = 4096;

/// What hour it was at each moment of a sound: "at this second of the stream it was this Unix time", once for its start and once more for
/// every time the receiver came back after it had brought nothing (T44.41). The time of the stream stands still while there is no sound, so
/// one start alone would leave every hour after an outage too early by its length.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamClock {
    /// (seconds of the stream, Unix seconds), by the time of the stream; never empty.
    points: Vec<(f64, f64)>,
}

impl From<f64> for StreamClock {
    fn from(unix_s: f64) -> Self {
        StreamClock::new(unix_s)
    }
}

impl StreamClock {
    /// A clock of a stream that began at the Unix time `unix_s`.
    pub fn new(unix_s: f64) -> Self {
        StreamClock {
            points: vec![(0.0, unix_s)],
        }
    }

    /// From the second `t_s` of the stream on the clock goes from `unix_s`. What is before `t_s` keeps its hours. A number that is not
    /// finite changes nothing.
    pub fn set(&mut self, t_s: f64, unix_s: f64) {
        if !t_s.is_finite() || !unix_s.is_finite() {
            return;
        }
        let keep = self.points.partition_point(|(t, _)| *t < t_s);
        self.points.truncate(keep);
        self.points.push((t_s, unix_s));
        if self.points.len() > CLOCK_POINTS {
            self.points.remove(0);
        }
    }

    /// The point that holds at `t_s`.
    fn point(&self, t_s: f64) -> (f64, f64) {
        let after = self.points.partition_point(|(t, _)| *t <= t_s);
        let i = after.saturating_sub(1);
        self.points.get(i).copied().unwrap_or((0.0, 0.0))
    }

    /// The Unix time of the second `t_s` of the stream.
    pub fn at(&self, t_s: f64) -> f64 {
        self.start_at(t_s) + t_s
    }

    /// The Unix time at which the stream would have begun if it had run without a break up to `t_s`: what is near `t_s` has its hour by adding
    /// its time to this.
    pub fn start_at(&self, t_s: f64) -> f64 {
        let (t, unix) = self.point(t_s);
        unix - t
    }

    /// The second of the stream at the Unix time `unix_s`, by the newest point.
    pub fn stream_time(&self, unix_s: f64) -> f64 {
        let (t, unix) = self.point(f64::INFINITY);
        t + (unix_s - unix)
    }

    /// Whether the receiver came back between `from_s` and `to_s`: one text does not go on across it.
    pub fn breaks(&self, from_s: f64, to_s: f64) -> bool {
        let back = self.points.get(1..).unwrap_or_default();
        back.iter().any(|(t, _)| *t > from_s && *t <= to_s)
    }

    /// When the receiver came back for the first time after `after_s`.
    pub fn next_break(&self, after_s: f64) -> Option<f64> {
        let back = self.points.get(1..).unwrap_or_default();
        back.iter().map(|(t, _)| *t).find(|t| *t > after_s)
    }

    /// The seconds between two moments of the stream that it does not have: how long the receiver was away between them. Exactly 0 without an outage.
    pub fn away_s(&self, from_s: f64, to_s: f64) -> f64 {
        if to_s > from_s {
            (self.start_at(to_s) - self.start_at(from_s)).max(0.0)
        } else {
            0.0
        }
    }

    /// Whether this is the clock `before` with points that were added to it, and not the clock of another stream.
    pub fn goes_on(&self, before: &StreamClock) -> bool {
        self.points.starts_with(&before.points)
    }
}

/// How old something of a sound is: the time on the clock since it was sent, not the seconds of the sound, which stand still while the receiver is
/// away (T44.41). Every age that is shown, or that changes how something is shown, is worked out here; without an outage it is `now - t`, bit for bit.
#[derive(Clone, Debug, Default)]
pub struct Ages {
    clock: Option<StreamClock>,
    away_s: f64,
}

impl Ages {
    /// The ages by the `clock` of the stream (`None`: it has no hours, so nothing is known of an outage), while the receiver has been away for `away_s`
    /// ([`Outage::look`]; 0 while it works).
    pub fn new(clock: Option<&StreamClock>, away_s: f64) -> Self {
        Ages {
            clock: clock.cloned(),
            away_s,
        }
    }

    /// What the second `t_s` of the stream is older at `now_s` than the sound between the two is long.
    pub fn more(&self, t_s: f64, now_s: f64) -> f64 {
        let clock = self.clock.as_ref();
        clock.map_or(0.0, |c| c.away_s(t_s, now_s)) + self.away_s
    }

    /// How old the second `t_s` of the stream is at its second `now_s`.
    pub fn of(&self, t_s: f64, now_s: f64) -> f64 {
        now_s - t_s + self.more(t_s, now_s)
    }

    /// The second at which `t_s` would lie if the sound had gone on to `now_s` without a break: for what takes an age as `now_s` less a time.
    pub fn as_if(&self, t_s: f64, now_s: f64) -> f64 {
        t_s - self.more(t_s, now_s)
    }
}

/// Without a point of the clock a receiver that sounds again for so long was not away: no longer than the silence that stands for an outage.
const BACK_FOR_S: f64 = 3.0;

/// How long the receiver has been away, by the clock of the computer, until the clock of the stream knows it ([`StreamClock::set`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Outage {
    /// (stream time, clock of the computer) when the sound came last.
    last: Option<(f64, f64)>,
    /// The same, of the outage that goes on.
    since: Option<(f64, f64)>,
}

impl Outage {
    /// One look: `lost` = the receiver brings nothing, `stream_s` = how far the sound is, `wall_s` = any steady clock in seconds. Returns the seconds
    /// that are missing from the sound and not in `clock` yet.
    pub fn look(
        &mut self,
        lost: bool,
        stream_s: f64,
        wall_s: f64,
        clock: Option<&StreamClock>,
    ) -> f64 {
        if self.last.is_none_or(|(s, _)| s != stream_s) {
            self.last = Some((stream_s, wall_s));
        }
        let Some((s, wall)) = self.since else {
            self.since = self.last.filter(|_| lost);
            return self.since.map_or(0.0, |(_, wall)| (wall_s - wall).max(0.0));
        };
        let known = clock.is_some_and(|c| c.breaks(s, stream_s));
        if known || stream_s < s || !lost && stream_s - s > BACK_FOR_S {
            self.since = None;
            return 0.0;
        }
        (wall_s - wall - (stream_s - s)).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t4441_an_age_counts_the_time_without_a_receiver() {
        let mut c = StreamClock::new(1_766_992_000.3);
        let plain = Ages::new(Some(&c), 0.0);
        for (t, now) in [(3.7, 28.123), (0.1, 0.3), (12.0, 5.0)] {
            // without an outage: bit for bit what it was
            let was: f64 = now - t;
            assert_eq!(plain.of(t, now).to_bits(), was.to_bits());
            assert_eq!(Ages::default().of(t, now).to_bits(), was.to_bits());
            assert_eq!(plain.as_if(t, now).to_bits(), t.to_bits());
        }
        // the receiver was away for 40 s when the sound was at 30 s
        c.set(30.0, c.at(30.0) + 40.0);
        let ages = Ages::new(Some(&c), 0.0);
        assert!((ages.of(28.0, 33.0) - 45.0).abs() < 1e-6);
        assert!((ages.of(31.0, 33.0) - 2.0).abs() < 1e-6, "sent after it");
        assert!((ages.of(20.0, 28.0) - 8.0).abs() < 1e-6, "both before it");
        assert!((33.0 - ages.as_if(28.0, 33.0) - 45.0).abs() < 1e-6);
        // and it is away again, for 7 s so far
        assert!((Ages::new(Some(&c), 7.0).of(28.0, 33.0) - 52.0).abs() < 1e-6);
        // a clock of the computer that was set back makes nothing younger than its sound
        c.set(40.0, 1_766_992_000.0);
        assert!((Ages::new(Some(&c), 0.0).of(39.0, 41.0) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn t4441_the_time_without_a_receiver_goes_on_with_the_clock_of_the_computer() {
        let mut c = StreamClock::new(5000.0);
        let mut o = Outage::default();
        for i in 0..20 {
            // the sound comes in steps of half a second: that is no outage
            let wall = f64::from(i) * 0.25;
            assert_eq!(
                o.look(false, (wall * 2.0).floor() / 2.0, wall, Some(&c)),
                0.0
            );
        }
        // the last sound came at 4.5 s; the loss is noticed 1.5 s later
        assert_eq!(o.look(false, 4.5, 5.5, Some(&c)), 0.0);
        assert!((o.look(true, 4.5, 6.0, Some(&c)) - 1.5).abs() < 1e-9);
        assert!((o.look(true, 4.5, 40.5, Some(&c)) - 36.0).abs() < 1e-9);
        // it is back: 3 s of silence stand for the outage, and the hour in their middle takes over
        assert!((o.look(false, 5.0, 44.6, Some(&c)) - 39.6).abs() < 1e-9);
        c.set(6.0, 5000.0 + 44.5 - 1.5);
        assert!((o.look(false, 5.5, 44.7, Some(&c)) - 39.2).abs() < 1e-9);
        assert_eq!(o.look(false, 7.5, 44.8, Some(&c)), 0.0);
        assert!((Ages::new(Some(&c), 0.0).of(4.5, 7.5) - 40.0).abs() < 1e-9);
        assert_eq!(o.look(false, 8.0, 45.3, Some(&c)), 0.0);
        // a loss that brings no new hour ends with the sound; another session begins anew
        assert!(o.look(true, 8.0, 47.3, None) > 1.9);
        assert!(o.look(false, 9.0, 47.4, None) > 0.0);
        assert_eq!(o.look(false, 11.5, 50.0, None), 0.0);
        assert!(o.look(true, 11.5, 52.0, None) > 1.9);
        assert_eq!(o.look(true, 0.0, 53.0, None), 0.0);
    }

    #[test]
    fn t4441_the_clock_of_a_stream_goes_on_from_the_hour_the_receiver_came_back_at() {
        let mut c = StreamClock::new(1000.0);
        assert!((c.at(25.0) - 1025.0).abs() < 1e-9);
        let before = c.clone();
        // the sound stood at 30 s; the receiver was away for 40 s
        c.set(30.0, 1070.0);
        for (t, unix) in [
            (0.0, 1000.0),
            (29.9, 1029.9),
            (30.0, 1070.0),
            (45.0, 1085.0),
        ] {
            assert!((c.at(t) - unix).abs() < 1e-9, "{t}: {}", c.at(t));
        }
        assert!((c.start_at(45.0) - 1040.0).abs() < 1e-9);
        assert!((c.stream_time(1085.0) - 45.0).abs() < 1e-9);
        assert!(c.breaks(29.0, 31.0) && !c.breaks(31.0, 99.0) && !c.breaks(0.0, 29.0));
        assert!(!c.breaks(-1.0, 1.0), "the start is no break");
        assert_eq!(c.next_break(0.0), Some(30.0));
        assert_eq!((c.next_break(30.0), before.next_break(0.0)), (None, None));
        assert!(c.goes_on(&before) && !before.goes_on(&c));
        assert!(!StreamClock::new(1070.0).goes_on(&before));
        c.set(f64::NAN, 1.0);
        c.set(50.0, 1200.0);
        assert!((c.at(45.0) - 1085.0).abs() < 1e-9 && (c.at(51.0) - 1201.0).abs() < 1e-9);
    }

    #[test]
    fn a_cable_that_falls_out_for_days_does_not_fill_the_memory() {
        let mut c = StreamClock::new(0.0);
        for i in 1..10_000 {
            c.set(f64::from(i), f64::from(i) * 3.0);
        }
        assert_eq!(c.points.len(), CLOCK_POINTS);
        assert!((c.at(9_999.5) - 29_997.5).abs() < 1e-9);
    }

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
