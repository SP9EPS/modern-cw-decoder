//! The selection of the waterfall and the re-reading of it (M50, T50.7, F08): a rectangle of time and frequency that the listener
//! marks, listens to and has read once more, next to the main reading. This module holds the part that has no sound and no picture in
//! it: the rectangle and its limits, the keys that move it, the mapping between the time and the place on the waterfall, the comparison of
//! the two readings and the number that tells a late result from a current one. The program and the page share it (the page through
//! `cw-web`).

use std::collections::VecDeque;

/// The shortest selection, seconds.
pub const MIN_LEN_S: f64 = 0.5;
/// The longest selection, seconds.
pub const MAX_LEN_S: f64 = 20.0;
/// The narrowest band, Hz.
pub const MIN_BAND_HZ: f64 = 40.0;
/// The widest band, Hz.
pub const MAX_BAND_HZ: f64 = 1000.0;
/// The highest frequency of a selection, Hz (a little below the Nyquist frequency of 4 kHz audio).
pub const MAX_HZ: f64 = 3900.0;
/// The default length of a selection opened by the keyboard, seconds.
pub const DEFAULT_LEN_S: f64 = 6.0;
/// The default half-width of a selection opened by the keyboard, Hz.
pub const DEFAULT_HALF_BAND_HZ: f64 = 150.0;
/// The step of the arrow keys in time, seconds.
pub const STEP_T_S: f64 = 0.5;
/// The step of the arrow keys in frequency, Hz.
pub const STEP_F_HZ: f64 = 10.0;
/// The sound before and after the selection that is cut with it (the filter and the stretcher need it), seconds.
pub const MARGIN_S: f64 = 0.3;

/// A rectangle of the stream time (seconds) and the frequency (Hz).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Selection {
    /// The start, stream time, s.
    pub t0: f64,
    /// The end, stream time, s.
    pub t1: f64,
    /// The lower edge, Hz.
    pub f_lo: f64,
    /// The upper edge, Hz.
    pub f_hi: f64,
}

/// Why a selection cannot be listened to or read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Shorter than [`MIN_LEN_S`].
    TooShort,
    /// Longer than [`MAX_LEN_S`].
    TooLong,
    /// Narrower than [`MIN_BAND_HZ`].
    BandTooNarrow,
    /// Wider than [`MAX_BAND_HZ`].
    BandTooWide,
    /// Above [`MAX_HZ`] or not finite.
    AboveLimit,
    /// The start is older than the buffer of the monitor holds.
    Expired,
    /// There is no sound of that time (nothing was recorded, or the selection is in the future).
    NoSamples,
}

impl Selection {
    /// A selection from two corners given in any order.
    pub fn new(t_a: f64, t_b: f64, f_a: f64, f_b: f64) -> Self {
        Selection {
            t0: t_a.min(t_b),
            t1: t_a.max(t_b),
            f_lo: f_a.min(f_b),
            f_hi: f_a.max(f_b),
        }
    }

    /// The selection that the key opens: the last [`DEFAULT_LEN_S`] seconds up to `now_s`, `+-`[`DEFAULT_HALF_BAND_HZ`] around `centre_hz`.
    pub fn default_around(now_s: f64, centre_hz: f64) -> Self {
        let mut s = Selection::new(
            now_s - DEFAULT_LEN_S,
            now_s,
            centre_hz - DEFAULT_HALF_BAND_HZ,
            centre_hz + DEFAULT_HALF_BAND_HZ,
        );
        s.fit(now_s);
        s
    }

    /// The length, seconds.
    pub fn len_s(&self) -> f64 {
        self.t1 - self.t0
    }

    /// The width of the band, Hz.
    pub fn width_hz(&self) -> f64 {
        self.f_hi - self.f_lo
    }

    /// The middle of the band, Hz.
    pub fn centre_hz(&self) -> f64 {
        0.5 * (self.f_lo + self.f_hi)
    }

    /// Whether `t`, `hz` is inside the rectangle.
    pub fn contains(&self, t: f64, hz: f64) -> bool {
        (self.t0..=self.t1).contains(&t) && (self.f_lo..=self.f_hi).contains(&hz)
    }

    /// Why this selection is refused, if it is: `oldest_s` is the time of the oldest sound the monitor holds, `head_s` the time of the newest.
    pub fn check(&self, oldest_s: f64, head_s: f64) -> Result<(), Refusal> {
        let ok = [self.t0, self.t1, self.f_lo, self.f_hi, oldest_s, head_s]
            .iter()
            .all(|v| v.is_finite());
        if !ok || self.f_hi > MAX_HZ || self.f_lo < 0.0 {
            return Err(Refusal::AboveLimit);
        }
        if self.len_s() < MIN_LEN_S - 1e-9 {
            return Err(Refusal::TooShort);
        }
        if self.len_s() > MAX_LEN_S + 1e-9 {
            return Err(Refusal::TooLong);
        }
        if self.width_hz() < MIN_BAND_HZ - 1e-9 {
            return Err(Refusal::BandTooNarrow);
        }
        if self.width_hz() > MAX_BAND_HZ + 1e-9 {
            return Err(Refusal::BandTooWide);
        }
        if head_s <= oldest_s || self.t0 >= head_s {
            return Err(Refusal::NoSamples);
        }
        if self.t0 < oldest_s - 1e-9 {
            return Err(Refusal::Expired);
        }
        Ok(())
    }

    /// Brings the rectangle into the limits (a selection that is dragged is never refused for its size, only fitted): the length and the
    /// band are widened or cut around their middle, the end is not later than `head_s`, a too long selection loses its older part, the band stays in `0..=`[`MAX_HZ`].
    pub fn fit(&mut self, head_s: f64) {
        if self.t1 > head_s {
            let d = self.t1 - head_s;
            self.t0 -= d;
            self.t1 = head_s;
        }
        let len = self.len_s().clamp(MIN_LEN_S, MAX_LEN_S);
        if self.len_s() > MAX_LEN_S {
            // too long: the older part goes
            self.t0 = self.t1 - len;
        } else {
            self.t1 = self.t0 + len;
        }
        if self.t1 > head_s {
            self.t0 -= self.t1 - head_s;
            self.t1 = head_s;
        }
        let c = self.centre_hz();
        let w = self.width_hz().clamp(MIN_BAND_HZ, MAX_BAND_HZ);
        self.f_lo = c - w / 2.0;
        self.f_hi = c + w / 2.0;
        if self.f_lo < 0.0 {
            self.f_hi -= self.f_lo;
            self.f_lo = 0.0;
        }
        if self.f_hi > MAX_HZ {
            self.f_lo -= self.f_hi - MAX_HZ;
            self.f_hi = MAX_HZ;
        }
    }

    /// Moves the start to `oldest_s` when it is earlier (the buffer does not reach so far back); the end stays, so the selection is only
    /// shorter, and not shorter than [`MIN_LEN_S`] while `head_s` allows it.
    pub fn start_not_before(&mut self, oldest_s: f64, head_s: f64) {
        if self.t0 < oldest_s {
            self.t0 = oldest_s;
            if self.t1 < self.t0 + MIN_LEN_S {
                self.t1 = (self.t0 + MIN_LEN_S).min(head_s.max(self.t1));
            }
        }
    }

    /// Moves the selection in time by `steps` of [`STEP_T_S`] (later is positive), then fits it.
    pub fn move_time(&mut self, steps: i32, head_s: f64) {
        let d = f64::from(steps) * STEP_T_S;
        self.t0 += d;
        self.t1 += d;
        self.fit(head_s);
    }

    /// Moves the selection in frequency by `steps` of [`STEP_F_HZ`] (higher is positive), then fits it.
    pub fn move_freq(&mut self, steps: i32, head_s: f64) {
        let d = f64::from(steps) * STEP_F_HZ;
        self.f_lo += d;
        self.f_hi += d;
        self.fit(head_s);
    }

    /// Makes the selection longer (positive) or shorter by `steps` of [`STEP_T_S`], the start staying where it is, then fits it.
    pub fn resize_time(&mut self, steps: i32, head_s: f64) {
        self.t1 += f64::from(steps) * STEP_T_S;
        self.fit(head_s);
    }

    /// Makes the band wider (positive) or narrower by `steps` of [`STEP_F_HZ`] on each side, then fits it.
    pub fn resize_freq(&mut self, steps: i32, head_s: f64) {
        let d = f64::from(steps) * STEP_F_HZ;
        self.f_lo -= d;
        self.f_hi += d;
        self.fit(head_s);
    }
}

/// The place of the time `t_s` on a strip of the waterfall that spans `span_s` seconds and ends at `head_s`: 0 at the newest edge, 1 at the
/// oldest (values outside 0..=1 are before the strip or after it).
pub fn age_frac(head_s: f64, t_s: f64, span_s: f64) -> f64 {
    if span_s > 0.0 {
        (head_s - t_s) / span_s
    } else {
        0.0
    }
}

/// The time at the place `age` of the strip (the inverse of [`age_frac`]).
pub fn time_at(head_s: f64, age: f64, span_s: f64) -> f64 {
    head_s - age * span_s
}

/// One mark of the comparison of two readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The word.
    pub text: String,
    /// Whether the other reading does not have it (in the same place of the longest common run of words).
    pub differs: bool,
}

/// Compares two readings word by word (the longest common subsequence): the words of `a` that `b` lacks and the words of `b` that `a`
/// lacks are marked. Returns the marked words of `a` and of `b`.
pub fn compare(a: &str, b: &str) -> (Vec<Word>, Vec<Word>) {
    let wa: Vec<&str> = a.split_whitespace().collect();
    let wb: Vec<&str> = b.split_whitespace().collect();
    let (n, m) = (wa.len(), wb.len());
    let mut l = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            l[i][j] = if wa[i] == wb[j] {
                l[i + 1][j + 1] + 1
            } else {
                l[i + 1][j].max(l[i][j + 1])
            };
        }
    }
    let (mut ra, mut rb) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && wa[i] == wb[j] {
            ra.push(Word {
                text: wa[i].into(),
                differs: false,
            });
            rb.push(Word {
                text: wb[j].into(),
                differs: false,
            });
            i += 1;
            j += 1;
        } else if j >= m || (i < n && l[i + 1][j] >= l[i][j + 1]) {
            ra.push(Word {
                text: wa[i].into(),
                differs: true,
            });
            i += 1;
        } else {
            rb.push(Word {
                text: wb[j].into(),
                differs: true,
            });
            j += 1;
        }
    }
    (ra, rb)
}

/// One character of the main reading: when, at what tone, what.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// Stream time, s.
    pub time_s: f64,
    /// The tone of its channel, Hz.
    pub hz: f64,
    /// The text.
    pub text: String,
}

/// The record of the last characters of the main reading with their time and tone, so the part inside a selection can be shown next to the
/// re-reading. It keeps the last [`Heard::KEEP_S`] seconds (the length of the monitor buffer) and is only written to by the caller.
#[derive(Debug, Clone, Default)]
pub struct HeardLog {
    items: VecDeque<Heard>,
}

impl Heard {
    /// How long a character is kept, seconds.
    pub const KEEP_S: f64 = 300.0;
}

impl HeardLog {
    /// An empty record.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a character of the main reading (a space has the text `" "`).
    pub fn push(&mut self, time_s: f64, hz: f64, text: &str) {
        self.items.push_back(Heard {
            time_s,
            hz,
            text: text.to_string(),
        });
        while let Some(f) = self.items.front() {
            if time_s - f.time_s > Heard::KEEP_S {
                self.items.pop_front();
            } else {
                break;
            }
        }
    }

    /// Forgets all (a new source).
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// The text of the main reading inside the selection, spaces trimmed.
    pub fn text_in(&self, sel: &Selection) -> String {
        let s: String = self
            .items
            .iter()
            .filter(|h| sel.contains(h.time_s, h.hz))
            .map(|h| h.text.as_str())
            .collect();
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// The number of the selection that is current: a result that comes with another number is late and is dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Latest {
    n: u64,
}

impl Latest {
    /// A new selection begins: the number that its result has to carry.
    pub fn advance(&mut self) -> u64 {
        self.n += 1;
        self.n
    }

    /// The number of the current selection (0 before the first).
    pub fn current(&self) -> u64 {
        self.n
    }

    /// Whether a result with the number `id` is still wanted.
    pub fn is_current(&self, id: u64) -> bool {
        id == self.n && id != 0
    }

    /// Nothing is wanted (the selection was closed).
    pub fn cancel(&mut self) {
        self.n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_come_in_any_order() {
        let s = Selection::new(10.0, 4.0, 900.0, 700.0);
        assert_eq!((s.t0, s.t1, s.f_lo, s.f_hi), (4.0, 10.0, 700.0, 900.0));
        assert!((s.centre_hz() - 800.0).abs() < 1e-9);
        assert!(s.contains(5.0, 800.0) && !s.contains(5.0, 950.0));
    }

    #[test]
    fn the_default_is_six_seconds_and_300_hz() {
        let s = Selection::default_around(100.0, 700.0);
        assert!((s.len_s() - 6.0).abs() < 1e-9 && (s.width_hz() - 300.0).abs() < 1e-9);
        assert!((s.centre_hz() - 700.0).abs() < 1e-9 && s.t1 == 100.0);
        assert_eq!(s.check(0.0, 100.0), Ok(()));
    }

    #[test]
    fn the_start_does_not_reach_before_the_buffer() {
        let mut s = Selection::default_around(3.5, 700.0);
        s.start_not_before(0.0, 3.5);
        assert!(s.t0 == 0.0 && (s.t1 - 3.5).abs() < 1e-9);
        assert_eq!(s.check(0.0, 3.5), Ok(()));
        let mut late = Selection::default_around(0.2, 700.0);
        late.start_not_before(0.0, 0.2);
        assert_eq!(late.check(0.0, 0.2), Err(Refusal::TooShort));
    }

    #[test]
    fn the_limits_are_refused_one_by_one() {
        let ok = Selection::new(10.0, 14.0, 600.0, 800.0);
        assert_eq!(ok.check(0.0, 20.0), Ok(()));
        assert_eq!(
            Selection::new(10.0, 10.3, 600.0, 800.0).check(0.0, 20.0),
            Err(Refusal::TooShort)
        );
        assert_eq!(
            Selection::new(0.0, 21.0, 600.0, 800.0).check(0.0, 30.0),
            Err(Refusal::TooLong)
        );
        assert_eq!(
            Selection::new(10.0, 14.0, 600.0, 620.0).check(0.0, 20.0),
            Err(Refusal::BandTooNarrow)
        );
        assert_eq!(
            Selection::new(10.0, 14.0, 100.0, 1200.0).check(0.0, 20.0),
            Err(Refusal::BandTooWide)
        );
        assert_eq!(
            Selection::new(10.0, 14.0, 3800.0, 4000.0).check(0.0, 20.0),
            Err(Refusal::AboveLimit)
        );
        assert_eq!(
            Selection {
                t0: 10.0,
                t1: 14.0,
                f_lo: f64::NAN,
                f_hi: 800.0
            }
            .check(0.0, 20.0),
            Err(Refusal::AboveLimit)
        );
        assert_eq!(ok.check(12.0, 20.0), Err(Refusal::Expired));
        assert_eq!(ok.check(0.0, 10.0), Err(Refusal::NoSamples));
        assert_eq!(ok.check(5.0, 5.0), Err(Refusal::NoSamples));
    }

    #[test]
    fn the_keys_move_and_resize_within_the_limits() {
        let mut s = Selection::new(10.0, 14.0, 600.0, 800.0);
        s.move_time(2, 20.0);
        assert!((s.t0 - 11.0).abs() < 1e-9);
        s.move_time(100, 20.0);
        assert!((s.t1 - 20.0).abs() < 1e-9, "never later than the head");
        s.move_freq(-3, 20.0);
        assert!((s.f_lo - 570.0).abs() < 1e-9);
        s.resize_freq(1, 20.0);
        assert!((s.width_hz() - 220.0).abs() < 1e-9);
        for _ in 0..100 {
            s.resize_time(-1, 20.0);
            s.resize_freq(-1, 20.0);
        }
        assert!(s.len_s() >= MIN_LEN_S - 1e-9 && s.width_hz() >= MIN_BAND_HZ - 1e-9);
        for _ in 0..200 {
            s.resize_time(1, 20.0);
            s.resize_freq(1, 20.0);
            s.move_freq(50, 20.0);
        }
        assert!(
            s.len_s() <= MAX_LEN_S + 1e-9
                && s.width_hz() <= MAX_BAND_HZ + 1e-9
                && s.f_hi <= MAX_HZ + 1e-9
        );
        assert_eq!(s.check(0.0, 20.0), Ok(()));
    }

    #[test]
    fn the_time_axis_round_trips() {
        for t in [0.0, 3.3, 27.9] {
            let a = age_frac(30.0, t, 30.0);
            assert!((time_at(30.0, a, 30.0) - t).abs() < 1e-9);
        }
        assert_eq!(age_frac(30.0, 20.0, 0.0), 0.0);
    }

    #[test]
    fn the_comparison_marks_the_words_that_differ() {
        let (a, b) = compare("CQ DX DL1ABC K", "CQ DX DL1ABD K");
        assert_eq!(a.iter().filter(|w| w.differs).count(), 1);
        assert_eq!(b.iter().filter(|w| w.differs).count(), 1);
        assert!(a[2].differs && b[2].differs);
        let (a, b) = compare("", "TEST");
        assert!(a.is_empty() && b[0].differs);
        let (a, b) = compare("A B", "A B");
        assert!(a.iter().chain(b.iter()).all(|w| !w.differs));
    }

    #[test]
    fn the_heard_text_is_what_lies_in_the_rectangle() {
        let mut h = HeardLog::new();
        for (i, c) in "CQ DE W1AW".chars().enumerate() {
            h.push(10.0 + i as f64 * 0.2, 700.0, &c.to_string());
        }
        h.push(10.5, 1500.0, "X");
        let s = Selection::new(10.0, 13.0, 600.0, 800.0);
        assert_eq!(h.text_in(&s), "CQ DE W1AW");
        h.push(400.0, 700.0, "K");
        assert!(h.text_in(&s).is_empty(), "the old ones are forgotten");
    }

    #[test]
    fn a_late_result_is_dropped() {
        let mut l = Latest::default();
        assert!(!l.is_current(0));
        let a = l.advance();
        let b = l.advance();
        assert!(!l.is_current(a) && l.is_current(b) && l.current() == b);
        l.cancel();
        assert!(!l.is_current(b));
    }
}
