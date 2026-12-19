//! The rectangle of an IQ file that the wide-band view shows and its axes (T43.3c/T43.3d, M43): extent, zoom and pan, the
//! steps and labels of the frequency axis (kHz of the radio frequency) and of the time axis (UTC). One implementation for the
//! program (`cw-app`) and the page (`cw-web`, through wasm), so that both draw the same axes; the vectors
//! `testdata/ui/wide-wf-vectors.json` are checked by both.

use crate::pyramid::{Geometry, Plane, View};

/// The shortest time span of a view, seconds (below it a pixel would be smaller than a row of the spectrum).
pub const MIN_SPAN_S: f64 = 2.0;
/// The narrowest band of a view, Hz.
pub const MIN_SPAN_HZ: f64 = 200.0;
/// A step of an arrow key moves the view by this part of it.
pub const KEY_STEP: f64 = 0.1;
/// A page key moves the view by this part of it.
pub const PAGE_STEP: f64 = 0.9;
/// One press of a zoom key changes the span by this factor.
pub const ZOOM_STEP: f64 = 1.5;
/// Time ticks may be this many at most (a guard, the step is chosen so that the labels fit).
const MAX_TICKS: usize = 200;

/// The steps of the time axis, seconds: 1, 2, 5, 10, 15, 30 s, 1, 2, 5, 10, 15, 30 min, 1, 2, 4, 6, 12, 24 h.
pub const TIME_STEPS_S: [f64; 18] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0,
    14400.0, 21600.0, 43200.0, 86400.0,
];

/// The steps of the frequency axis, Hz: 1, 2, 5 times a power of ten from 1 Hz to 50 MHz.
pub fn freq_steps_hz() -> Vec<f64> {
    let mut v = Vec::new();
    let mut p = 1.0;
    for _ in 0..8 {
        for m in [1.0, 2.0, 5.0] {
            v.push(m * p);
        }
        p *= 10.0;
    }
    v
}

/// What a file is, for the axes and the limits of a view.
#[derive(Clone, Debug, PartialEq)]
pub struct Extent {
    /// Length of the file, seconds.
    pub duration_s: f64,
    /// Sample rate: the band is `±fs/2`, Hz.
    pub fs_hz: f64,
    /// Half of the usable band, Hz (what is outside is dimmed).
    pub usable_hz: f64,
    /// Radio frequency of the centre, Hz, when it is known.
    pub center_hz: Option<f64>,
    /// UTC of the first frame, Unix seconds, when it is known.
    pub start_unix: Option<f64>,
}

impl Extent {
    /// The extent of the file a pyramid describes, with the centre frequency to use (the typed one when the file has none).
    pub fn of(geometry: &Geometry, center_hz: Option<f64>) -> Self {
        let fs = f64::from(geometry.sample_rate);
        Extent {
            duration_s: geometry.frames as f64 / fs,
            fs_hz: fs,
            usable_hz: geometry.usable_hz,
            center_hz: center_hz.filter(|c| c.is_finite()),
            start_unix: geometry.start_unix,
        }
    }

    /// The extent can bound a view: a positive finite length and sample rate (a hostile file or a request without them has none).
    pub fn is_valid(&self) -> bool {
        self.duration_s.is_finite()
            && self.duration_s > 0.0
            && self.fs_hz.is_finite()
            && self.fs_hz > 0.0
    }

    fn min_span_s(&self) -> f64 {
        MIN_SPAN_S.min(self.duration_s)
    }

    fn min_span_hz(&self) -> f64 {
        MIN_SPAN_HZ.min(self.fs_hz)
    }
}

/// The rectangle of the file that is shown: seconds from the first frame and baseband Hz (the radio frequency is `center + f`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WideView {
    /// Start, seconds.
    pub t0: f64,
    /// End, seconds.
    pub t1: f64,
    /// Lowest baseband frequency, Hz.
    pub f0: f64,
    /// Highest baseband frequency, Hz.
    pub f1: f64,
}

/// What the keys and the buttons ask of the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewAct {
    /// Move in time by a part of the view (positive: later).
    PanTime(f64),
    /// Move in frequency by a part of the view (positive: higher).
    PanFreq(f64),
    /// Zoom the time (a factor below 1 zooms in) about the middle.
    ZoomTime(f64),
    /// Zoom the frequency about the middle.
    ZoomFreq(f64),
    /// The whole file and the whole band.
    Whole,
    /// The view comes to the cursor and follows it again.
    ToCursor,
    /// The view goes to the start of the file.
    Start,
}

/// Where in the view (as a part of its time span, from the oldest edge) a following cursor may be at the latest.
pub const FOLLOW_AHEAD: f64 = 0.8;
/// A cursor that went back to before this part of the span puts the view back (the cursor stands at `1 - FOLLOW_AHEAD`).
pub const FOLLOW_BEHIND: f64 = 0.05;

impl WideView {
    /// The whole file × the whole band.
    pub fn whole(e: &Extent) -> Self {
        WideView {
            t0: 0.0,
            t1: e.duration_s,
            f0: -e.fs_hz / 2.0,
            f1: e.fs_hz / 2.0,
        }
    }

    /// Seconds shown.
    pub fn span_t(&self) -> f64 {
        self.t1 - self.t0
    }

    /// Hz shown.
    pub fn span_f(&self) -> f64 {
        self.f1 - self.f0
    }

    /// The view brought inside the file and the band, with spans between the least ([`MIN_SPAN_S`], [`MIN_SPAN_HZ`]) and the
    /// whole; the middle moves in, the span is kept where it can be.
    pub fn clamped(mut self, e: &Extent) -> Self {
        if !e.is_valid() {
            return self;
        }
        fn fit(a: &mut f64, b: &mut f64, lo: f64, hi: f64, min_span: f64) {
            let max = hi - lo;
            let span = (*b - *a).clamp(min_span.min(max), max);
            let mid = 0.5 * (*a + *b);
            let mut s = mid - 0.5 * span;
            s = s.clamp(lo, hi - span);
            *a = s;
            *b = s + span;
        }
        if !(self.t0.is_finite()
            && self.t1.is_finite()
            && self.f0.is_finite()
            && self.f1.is_finite())
        {
            return Self::whole(e);
        }
        fit(
            &mut self.t0,
            &mut self.t1,
            0.0,
            e.duration_s,
            e.min_span_s(),
        );
        fit(
            &mut self.f0,
            &mut self.f1,
            -e.fs_hz / 2.0,
            e.fs_hz / 2.0,
            e.min_span_hz(),
        );
        self
    }

    /// Moves the view in time by `frac` of it.
    pub fn pan_time(self, frac: f64, e: &Extent) -> Self {
        let d = frac * self.span_t();
        WideView {
            t0: self.t0 + d,
            t1: self.t1 + d,
            ..self
        }
        .clamped(e)
    }

    /// Moves the view in frequency by `frac` of it.
    pub fn pan_freq(self, frac: f64, e: &Extent) -> Self {
        let d = frac * self.span_f();
        WideView {
            f0: self.f0 + d,
            f1: self.f1 + d,
            ..self
        }
        .clamped(e)
    }

    /// Zooms the time by `factor` (below 1 zooms in) keeping the instant at `anchor` (`0..=1` of the span from `t0`) in place.
    pub fn zoom_time(self, factor: f64, anchor: f64, e: &Extent) -> Self {
        if !e.is_valid() || !factor.is_finite() {
            return self;
        }
        let span = (self.span_t() * factor).clamp(e.min_span_s(), e.duration_s.max(e.min_span_s()));
        let at = self.t0 + anchor.clamp(0.0, 1.0) * self.span_t();
        let t0 = at - anchor.clamp(0.0, 1.0) * span;
        WideView {
            t0,
            t1: t0 + span,
            ..self
        }
        .clamped(e)
    }

    /// Zooms the frequency by `factor` keeping the frequency at `anchor` in place.
    pub fn zoom_freq(self, factor: f64, anchor: f64, e: &Extent) -> Self {
        if !e.is_valid() || !factor.is_finite() {
            return self;
        }
        let span = (self.span_f() * factor).clamp(e.min_span_hz(), e.fs_hz);
        let at = self.f0 + anchor.clamp(0.0, 1.0) * self.span_f();
        let f0 = at - anchor.clamp(0.0, 1.0) * span;
        WideView {
            f0,
            f1: f0 + span,
            ..self
        }
        .clamped(e)
    }

    /// The view that has `t` in its middle (the span kept).
    pub fn centred_on(self, t: f64, e: &Extent) -> Self {
        let h = 0.5 * self.span_t();
        WideView {
            t0: t - h,
            t1: t + h,
            ..self
        }
        .clamped(e)
    }

    /// Does what a key or a button asks (about the middle of the view; `cursor_s` is where "to the cursor" goes).
    pub fn act(self, a: ViewAct, cursor_s: f64, e: &Extent) -> Self {
        match a {
            ViewAct::PanTime(f) => self.pan_time(f, e),
            ViewAct::PanFreq(f) => self.pan_freq(f, e),
            ViewAct::ZoomTime(k) => self.zoom_time(k, 0.5, e),
            ViewAct::ZoomFreq(k) => self.zoom_freq(k, 0.5, e),
            ViewAct::Whole => Self::whole(e),
            ViewAct::ToCursor => self.centred_on(cursor_s, e),
            ViewAct::Start => self.pan_time(-1e9, e),
        }
    }

    /// The view that follows a cursor: it moves smoothly, so that the cursor stays inside it and not at the very edge: a cursor later
    /// than 80 % of the way to the newest edge pulls the view along (the cursor stays at 80 %), one that went back past the oldest
    /// 5 % puts the view so that it stands at 20 %. The span is kept.
    pub fn following(self, cursor_s: f64, e: &Extent) -> Self {
        let span = self.span_t();
        let t0 = if cursor_s > self.t0 + FOLLOW_AHEAD * span {
            cursor_s - FOLLOW_AHEAD * span
        } else if cursor_s < self.t0 + FOLLOW_BEHIND * span {
            cursor_s - (1.0 - FOLLOW_AHEAD) * span
        } else {
            return self;
        };
        WideView {
            t0,
            t1: t0 + span,
            ..self
        }
        .clamped(e)
    }

    /// The `View` of the pyramid for `px_time × px_freq` pixels.
    pub fn to_pyramid(self, px_time: usize, px_freq: usize, plane: Plane) -> View {
        View {
            t0_s: self.t0,
            t1_s: self.t1,
            f0_hz: self.f0,
            f1_hz: self.f1,
            px_time: px_time.clamp(1, crate::pyramid::MAX_VIEW_PX),
            px_freq: px_freq.clamp(1, crate::pyramid::MAX_VIEW_PX),
            plane,
        }
    }
}

/// The first step (of the ascending `steps`) whose ticks are far enough apart for their labels: `step / span * len_px` must be at
/// least `label_px(step) + gap`. The last step when none is.
pub fn pick_step(
    steps: &[f64],
    span: f64,
    len_px: f32,
    label_px: impl Fn(f64) -> f32,
    gap: f32,
) -> f64 {
    let last = steps.last().copied().unwrap_or(1.0);
    if !(span.is_finite() && span > 0.0) {
        return last;
    }
    steps
        .iter()
        .copied()
        .find(|&s| (s / span) as f32 * len_px >= label_px(s) + gap)
        .unwrap_or(last)
}

/// The baseband frequencies of the ticks of the frequency axis: multiples of `step` of the radio frequency (of the offset
/// from the centre when the centre is not known).
pub fn freq_ticks(f0: f64, f1: f64, center_hz: Option<f64>, step: f64) -> Vec<f64> {
    if !(step.is_finite() && step > 0.0 && f1 > f0) {
        return Vec::new();
    }
    let c = center_hz.unwrap_or(0.0);
    let a = ((c + f0) / step).ceil();
    let b = ((c + f1) / step).floor();
    if !(a.is_finite() && b.is_finite()) || b < a || b - a > MAX_TICKS as f64 {
        return Vec::new();
    }
    (a as i64..=b as i64).map(|k| k as f64 * step - c).collect()
}

/// A frequency tick label: kHz of the radio frequency (`14025`, `14025.5`), or the signed offset from the centre with a real
/// minus sign when the centre is not known. The decimals follow the step (none from 1 kHz, 1 from 100 Hz, 2 from 10 Hz, else 3);
/// the text carries a point (the editions put the decimal mark of the language).
pub fn freq_label(f_bb: f64, center_hz: Option<f64>, step_hz: f64) -> String {
    let khz = (center_hz.unwrap_or(0.0) + f_bb) / 1000.0;
    let dec = if step_hz >= 1000.0 {
        0
    } else if step_hz >= 100.0 {
        1
    } else if step_hz >= 10.0 {
        2
    } else {
        3
    };
    let t = format!("{khz:.dec$}");
    match t.strip_prefix('-') {
        Some(rest) if rest.chars().any(|c| c.is_ascii_digit() && c != '0') => {
            format!("\u{2212}{rest}")
        }
        Some(rest) => rest.to_string(),
        None => t,
    }
}

/// The times of the ticks of the time axis, seconds from the first frame: multiples of `step` of the UTC time when it is known
/// (so a tick falls on a whole minute), else of the time from the start.
pub fn time_ticks(t0: f64, t1: f64, start_unix: Option<f64>, step: f64) -> Vec<f64> {
    if !(step.is_finite() && step > 0.0 && t1 > t0) {
        return Vec::new();
    }
    let u = start_unix.unwrap_or(0.0);
    let a = ((u + t0) / step).ceil();
    let b = ((u + t1) / step).floor();
    if !(a.is_finite() && b.is_finite()) || b < a || b - a > MAX_TICKS as f64 {
        return Vec::new();
    }
    (a as i64..=b as i64).map(|k| k as f64 * step - u).collect()
}

/// A time tick label: UTC `hh:mm:ss` when the start is known (the plan, 4.2), else the time from the start, `+mm:ss` and
/// `+h:mm:ss` from an hour. `step_s` is kept for the callers (the label does not depend on it).
pub fn time_label(t_s: f64, _step_s: f64, start_unix: Option<f64>) -> String {
    match start_unix {
        Some(u) => {
            let s = (u + t_s).round() as i64;
            let sod = s.rem_euclid(86_400);
            format!("{:02}:{:02}:{:02}", sod / 3600, sod % 3600 / 60, sod % 60)
        }
        None => {
            let s = t_s.max(0.0).round() as i64;
            if s >= 3600 {
                format!("+{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
            } else {
                format!("+{:02}:{:02}", s / 60, s % 60)
            }
        }
    }
}

/// `12:34:56 UTC` (the time with seconds, for the indicator), or `+0:15:20` without a known start.
pub fn clock_text(t_s: f64, start_unix: Option<f64>) -> String {
    match start_unix {
        Some(u) => {
            let s = (u + t_s).floor() as i64;
            let sod = s.rem_euclid(86_400);
            format!(
                "{:02}:{:02}:{:02} UTC",
                sod / 3600,
                sod % 3600 / 60,
                sod % 60
            )
        }
        None => time_label(t_s.max(0.0).floor(), 1.0, None),
    }
}

/// `15:20` or `1:02:03`: a length of time or the position of the cursor, whole seconds rounded down like the clock of the
/// cursor ([`clock_text`]), so that the two never differ by a second.
pub fn length_text(t_s: f64) -> String {
    let s = t_s.max(0.0).floor() as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
/// How far the dark end of the scale of a row of the wide view is raised above the audio waterfall's, dB: the noise of a whole
/// band is nearly black and the tracks spread over the whole palette (T43.3e).
pub const LIFT_DB: f32 = 5.0;

/// The narrowest span of a scale after the lift, dB.
pub const MIN_LIFTED_SPAN_DB: f32 = 12.0;

/// The scale `(dark end, span)` of a row of the wide view from the one of the audio waterfall: the dark end is `LIFT_DB` higher, the
/// bright end stays where it was (the span is at least [`MIN_LIFTED_SPAN_DB`]).
pub fn lifted_scale(lo: f32, span: f32) -> (f32, f32) {
    let new_span = (span - LIFT_DB).max(MIN_LIFTED_SPAN_DB.min(span));
    (lo + (span - new_span), new_span)
}

/// A column of the picture wider than this many Hz is a thin track: its neighbours are lightened (see [`widen_row`]).
pub const WIDEN_ABOVE_HZ_PER_PX: f64 = 50.0;

/// The weight of a neighbour's level when a thin track is widened by a pixel.
pub const WIDEN_WEIGHT: f32 = 0.6;

/// Widens the thin tracks of one row of levels (`None` = no power) by a pixel: a cell takes the larger of its own level and
/// [`WIDEN_WEIGHT`] times the level of a neighbour. Used when a pixel is wider than [`WIDEN_ABOVE_HZ_PER_PX`], so that a track of
/// one column does not melt into the noise.
pub fn widen_row(row: &[Option<f32>]) -> Vec<Option<f32>> {
    let at = |i: isize| -> f32 {
        if i < 0 {
            return 0.0;
        }
        row.get(i as usize).copied().flatten().unwrap_or(0.0)
    };
    (0..row.len())
        .map(|i| {
            let i = i as isize;
            let side = WIDEN_WEIGHT * at(i - 1).max(at(i + 1));
            match row[i as usize] {
                Some(u) => Some(u.max(side)),
                None => (side > 0.0).then_some(side),
            }
        })
        .collect()
}

/// How busy every row of a grid is, `0..=1`: the share of the cells that stand `OCCUPIED_DB` above the noise floor of the row; `-1`
/// for a row without any power (a gap). The map of the wide view draws it as a strip of time (T43.3e). `codes` are `h` rows of `w`
/// codes, `floor_db` the noise level of every row, `offset_db` the offset of the index (`level = offset + code / 2`).
pub fn occupancy(codes: &[u8], w: usize, h: usize, floor_db: &[f32], offset_db: f32) -> Vec<f32> {
    (0..h)
        .map(|y| {
            let row = &codes[(y * w).min(codes.len())..((y + 1) * w).min(codes.len())];
            if row.is_empty() || row.iter().all(|&c| c == 0) {
                return -1.0;
            }
            let floor = floor_db.get(y).copied().unwrap_or(-200.0);
            let n = row
                .iter()
                .filter(|&&c| c != 0 && offset_db + f32::from(c) * 0.5 >= floor + OCCUPIED_DB)
                .count();
            n as f32 / row.len() as f32
        })
        .collect()
}

/// A cell is occupied when it stands this many dB above the noise floor of its row.
pub const OCCUPIED_DB: f32 = 6.0;

/// Narrower than this many pixels a gap is drawn as a line, not hatched (a hatch of a thin strip is a dotted line).
pub const HATCH_MIN_PX: f32 = 6.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lifted_scale_keeps_the_bright_end() {
        let (lo, span) = lifted_scale(-100.0, 45.0);
        assert!((lo - -95.0).abs() < 1e-6 && (span - 40.0).abs() < 1e-6);
        assert!((lo + span - -55.0).abs() < 1e-6);
        let (lo, span) = lifted_scale(0.0, 14.0);
        assert!((span - 12.0).abs() < 1e-6 && (lo + span - 14.0).abs() < 1e-6);
        let (_, narrow) = lifted_scale(0.0, 8.0);
        assert!((narrow - 8.0).abs() < 1e-6);
    }

    #[test]
    fn a_thin_track_is_widened_by_a_pixel_with_less_weight() {
        let row = [None, None, Some(1.0), None, None];
        let w = widen_row(&row);
        assert_eq!(w[2], Some(1.0));
        assert!(
            (w[1].unwrap() - WIDEN_WEIGHT).abs() < 1e-6
                && (w[3].unwrap() - WIDEN_WEIGHT).abs() < 1e-6
        );
        assert_eq!((w[0], w[4]), (None, None));
        assert!(widen_row(&[]).is_empty());
    }

    #[test]
    fn occupancy_counts_cells_above_the_floor_and_marks_gaps() {
        // offset -100: code 100 = -50 dB; floor -60: 10 dB above = occupied; code 20 = -90 dB: not
        let codes = [100u8, 20, 20, 20, 0, 0, 0, 0, 100, 100, 20, 20];
        let occ = occupancy(&codes, 4, 3, &[-60.0, -60.0, -60.0], -100.0);
        assert!((occ[0] - 0.25).abs() < 1e-6);
        assert_eq!(occ[1], -1.0);
        assert!((occ[2] - 0.5).abs() < 1e-6);
        assert!(occupancy(&[], 4, 0, &[], 0.0).is_empty());
    }

    #[test]
    fn an_extent_that_is_not_a_length_does_not_panic_and_leaves_the_view() {
        let v = WideView {
            t0: 1.0,
            t1: 5.0,
            f0: -10.0,
            f1: 10.0,
        };
        for duration_s in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            let e = Extent {
                duration_s,
                fs_hz: 96_000.0,
                usable_hz: 40_000.0,
                center_hz: None,
                start_unix: None,
            };
            assert!(!e.is_valid());
            assert_eq!(v.clamped(&e), v);
            assert_eq!(v.zoom_time(0.5, 0.5, &e), v);
            assert_eq!(v.zoom_freq(0.5, 0.5, &e), v);
            assert_eq!(v.pan_time(0.1, &e).t0, 1.0 + 0.4);
        }
        let nan_fs = Extent {
            duration_s: 10.0,
            fs_hz: f64::NAN,
            usable_hz: 1.0,
            center_hz: None,
            start_unix: None,
        };
        assert_eq!(v.clamped(&nan_fs), v);
    }

    #[test]
    fn the_clock_and_the_position_round_the_same_way_and_the_axis_has_seconds() {
        let u = Some(1_796_000_000.0);
        assert_eq!(clock_text(1234.9, u), "01:13:54 UTC");
        assert_eq!(length_text(1234.9), "20:34");
        assert_eq!(clock_text(75.9, None), "+01:15");
        assert_eq!(length_text(75.9), "1:15");
        assert_eq!(time_label(1200.0, 600.0, u), "01:13:20");
    }
}
