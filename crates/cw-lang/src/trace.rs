//! The trace of speed and strength under the last row of the Learn area (M49, T49.15): two thin lines, the speed (WPM) and the strength
//! (`snr_db`) of the station over the time of the over, so that a learner sees that a station speeds up or fades. A click on the line
//! gives the stream time of the point: the replay starts there.
//!
//! The data are the readings of `ChannelInfo.wpm` and `snr_db` of every status (one per 0,5 s of the stream). The raw readings jump when the
//! signal fades (a weak signal with a fade reads the speed wrong by up to 99 % for a moment), so a point of the trace is the median of three
//! consecutive readings. The thresholds were written before the code (`docs/QUESTIONS.md`, entry "T49.14 do T49.16"); the measurement is
//! `docs/results/m49-e5-wyniki.md`. Both editions use this code: the program directly, the page through the session.

use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// The seconds of history kept per channel (the same as the replay buffer of the monitor).
pub const HISTORY_S: f64 = 330.0;
/// The longest time the trace shows, seconds (the last over, but not longer than this).
pub const WINDOW_S: f64 = 120.0;
/// The seconds between two readings (the status of the engine).
pub const STEP_S: f64 = 0.5;
/// The most readings of a channel (330 s at 0,5 s is 660).
pub const MAX_POINTS: usize = 700;
/// The most channels kept: as many as the engine can have open, else the open ones would push each other out at every status.
pub const MAX_CHANNELS: usize = 32;

/// One reading: the stream time, the speed and the strength of the channel (each can be missing).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TracePoint {
    /// Stream time of the status, seconds.
    pub t: f64,
    /// Speed, WPM.
    pub wpm: Option<f32>,
    /// Strength, dB.
    pub snr_db: Option<f32>,
}

/// The median of the readings that exist among `v` (the upper middle one of an even count); `None` when none exists.
fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The points of the trace as the screen draws them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trace {
    /// The channel.
    pub channel: u32,
    /// The stream time of the left edge, seconds.
    pub t0: f64,
    /// The stream time of the right edge, seconds.
    pub t1: f64,
    /// The points, oldest first, each the median of three readings.
    pub points: Vec<TracePoint>,
}

/// The ticks of the time axis of the trace (M66, T66.8b): how many seconds before the right edge each stands, newest first, at a round step
/// (5, 10, 20, 30 or 60 s) chosen so that at most six fit in `span_s`; the right edge itself (0) is not in the list.
pub fn axis_ticks(span_s: f64) -> Vec<f64> {
    if !span_s.is_finite() || span_s < 5.0 {
        return Vec::new();
    }
    let step = [5.0, 10.0, 20.0, 30.0, 60.0]
        .into_iter()
        .find(|st| span_s / st <= 6.0)
        .unwrap_or(60.0);
    let mut v = Vec::new();
    let mut k = 1.0;
    while k * step < span_s - step * 0.25 {
        v.push(k * step);
        k += 1.0;
    }
    v
}

impl Trace {
    /// The stream time of a click at `x` (0 = the left edge of the trace, 1 = the right edge; values outside are clamped).
    pub fn time_at(&self, x: f64) -> f64 {
        let x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.t0 + x * (self.t1 - self.t0)
    }

    /// The range of the values of the speed or of the strength (`pick`), widened to at least `min_span` around its middle so that a flat
    /// line does not fill the whole height; `None` without a value.
    pub fn range(
        &self,
        pick: impl Fn(&TracePoint) -> Option<f32>,
        min_span: f32,
    ) -> Option<(f32, f32)> {
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for v in self.points.iter().filter_map(&pick) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        if !lo.is_finite() {
            return None;
        }
        if hi - lo < min_span {
            let mid = 0.5 * (lo + hi);
            lo = mid - 0.5 * min_span;
            hi = mid + 0.5 * min_span;
        }
        Some((lo, hi))
    }
}

/// The readings of every channel.
#[derive(Clone, Debug, Default)]
pub struct TraceBoard {
    chans: BTreeMap<u32, VecDeque<TracePoint>>,
}

impl TraceBoard {
    /// An empty board.
    pub fn new() -> Self {
        TraceBoard::default()
    }

    /// Forgets everything (a new session, the text was cleared).
    pub fn clear(&mut self) {
        self.chans.clear();
    }

    /// A status of the engine at stream time `t`: `(channel, speed, strength)` of the open channels. Readings older than [`HISTORY_S`] and
    /// beyond [`MAX_POINTS`] are dropped; one more than [`MAX_CHANNELS`] replaces the one that was heard longest ago.
    pub fn on_status(
        &mut self,
        t: f64,
        channels: impl IntoIterator<Item = (u32, Option<f32>, Option<f32>)>,
    ) {
        for (id, wpm, snr_db) in channels {
            if !self.chans.contains_key(&id) && self.chans.len() >= MAX_CHANNELS {
                let oldest = self
                    .chans
                    .iter()
                    .min_by(|a, b| {
                        let ta = a.1.back().map_or(f64::NEG_INFINITY, |p| p.t);
                        let tb = b.1.back().map_or(f64::NEG_INFINITY, |p| p.t);
                        ta.total_cmp(&tb)
                    })
                    .map(|(k, _)| *k);
                if let Some(k) = oldest {
                    self.chans.remove(&k);
                }
            }
            let q = self.chans.entry(id).or_default();
            if q.back().is_some_and(|p| p.t >= t) {
                continue; // the same status twice, or time going back (a new file): not a new reading
            }
            q.push_back(TracePoint { t, wpm, snr_db });
            while q.front().is_some_and(|p| t - p.t > HISTORY_S) || q.len() > MAX_POINTS {
                q.pop_front();
            }
        }
    }

    /// The number of readings kept for `channel`.
    pub fn len(&self, channel: u32) -> usize {
        self.chans.get(&channel).map_or(0, VecDeque::len)
    }

    /// True when no reading is kept.
    pub fn is_empty(&self) -> bool {
        self.chans.values().all(VecDeque::is_empty)
    }

    /// The latest status time of `channel`.
    pub fn latest(&self, channel: u32) -> Option<f64> {
        self.chans.get(&channel)?.back().map(|p| p.t)
    }

    /// The trace of `channel` from `from` (the start of the last row; not earlier than [`WINDOW_S`] before `to`) to `to`; `None` while
    /// there are fewer than three readings in it. Each point is the median of the reading and its two neighbours.
    pub fn trace(&self, channel: u32, from: f64, to: f64) -> Option<Trace> {
        let q = self.chans.get(&channel)?;
        let from = from.max(to - WINDOW_S);
        let raw: Vec<&TracePoint> = q.iter().filter(|p| p.t >= from && p.t <= to).collect();
        if raw.len() < 3 {
            return None;
        }
        let pick = |i: usize, f: &dyn Fn(&TracePoint) -> Option<f32>| {
            let lo = i.saturating_sub(1);
            let hi = (i + 1).min(raw.len() - 1);
            median(raw[lo..=hi].iter().filter_map(|p| f(p)).collect())
        };
        let points = (0..raw.len())
            .map(|i| TracePoint {
                t: raw[i].t,
                wpm: pick(i, &|p| p.wpm),
                snr_db: pick(i, &|p| p.snr_db),
            })
            .collect();
        Some(Trace {
            channel,
            t0: raw[0].t,
            t1: raw[raw.len() - 1].t,
            points,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(b: &mut TraceBoard, n: usize, wpm: impl Fn(usize) -> f32, snr: impl Fn(usize) -> f32) {
        for i in 0..n {
            b.on_status(i as f64 * STEP_S, [(0, Some(wpm(i)), Some(snr(i)))]);
        }
    }

    #[test]
    fn a_point_is_the_median_of_three_so_a_spike_is_gone() {
        let mut b = TraceBoard::new();
        feed(
            &mut b,
            20,
            |i| if i == 10 { 99.0 } else { 20.0 },
            |i| if i == 5 { -30.0 } else { 15.0 },
        );
        let t = b.trace(0, 0.0, 9.5).unwrap();
        assert_eq!(t.points.len(), 20);
        assert!(
            t.points
                .iter()
                .all(|p| p.wpm == Some(20.0) && p.snr_db == Some(15.0)),
            "{:?}",
            t.points
        );
        // a step stays a step: the median does not smear it
        let mut b = TraceBoard::new();
        feed(&mut b, 20, |i| if i < 10 { 12.0 } else { 24.0 }, |_| 10.0);
        let t = b.trace(0, 0.0, 9.5).unwrap();
        assert!(t
            .points
            .iter()
            .all(|p| p.wpm == Some(12.0) || p.wpm == Some(24.0)));
        assert_eq!(t.points[9].wpm, Some(12.0));
        assert_eq!(t.points[10].wpm, Some(24.0));
    }

    #[test]
    fn a_missing_reading_does_not_hide_the_others() {
        let mut b = TraceBoard::new();
        b.on_status(0.0, [(0, Some(20.0), None)]);
        b.on_status(0.5, [(0, None, None)]);
        b.on_status(1.0, [(0, Some(20.0), None)]);
        let t = b.trace(0, 0.0, 1.0).unwrap();
        assert_eq!(t.points[1].wpm, Some(20.0));
        assert_eq!(t.points[1].snr_db, None);
        assert!(b.trace(0, 0.0, 0.5).is_none(), "fewer than three readings");
    }

    #[test]
    fn the_window_is_the_last_row_and_at_most_two_minutes() {
        let mut b = TraceBoard::new();
        feed(&mut b, 300, |_| 18.0, |_| 12.0); // 150 s
        let t = b.trace(0, 100.0, 149.5).unwrap();
        assert!((t.t0 - 100.0).abs() < 1e-9 && (t.t1 - 149.5).abs() < 1e-9);
        let long = b.trace(0, 0.0, 149.5).unwrap();
        assert!(
            long.t1 - long.t0 <= WINDOW_S + 1e-9,
            "{} .. {}",
            long.t0,
            long.t1
        );
    }

    #[test]
    fn a_click_gives_the_time_of_its_point_within_half_a_second() {
        // F4: a trace of 120 s drawn 400 px wide; the click at the middle of pixel k is within half a second of the time of that pixel
        let t = Trace {
            channel: 0,
            t0: 30.0,
            t1: 150.0,
            points: Vec::new(),
        };
        let w = 400.0;
        for k in 0..400 {
            let exact = t.t0 + (f64::from(k) + 0.5) / w * (t.t1 - t.t0);
            let got = t.time_at((f64::from(k) + 0.5) / w);
            assert!((got - exact).abs() < 1e-9);
            // and the pixel itself covers 0,3 s: the time of any point of the pixel is within 0,5 s of the click
            assert!((t.time_at(f64::from(k) / w) - got).abs() <= 0.5);
        }
        assert_eq!(t.time_at(-1.0), 30.0);
        assert_eq!(t.time_at(2.0), 150.0);
        assert_eq!(t.time_at(f64::NAN), 150.0);
    }

    #[test]
    fn sixteen_open_channels_all_keep_their_history() {
        let mut b = TraceBoard::new();
        for k in 0..20 {
            let t = f64::from(k) * STEP_S;
            b.on_status(t, (0..16).map(|ch| (ch, Some(20.0), Some(10.0))));
        }
        assert!((0..16).all(|ch| b.len(ch) == 20));
    }

    #[test]
    fn the_memory_is_bounded() {
        let mut b = TraceBoard::new();
        feed(&mut b, 3000, |_| 18.0, |_| 12.0);
        assert!(b.len(0) <= MAX_POINTS);
        assert!(b.len(0) as f64 * STEP_S <= HISTORY_S + 1.0);
        for ch in 1..50 {
            b.on_status(2000.0, [(ch, Some(10.0), Some(10.0))]);
        }
        assert!(b.chans.len() <= MAX_CHANNELS);
        // time going back does not add readings
        let n = b.len(49);
        b.on_status(1.0, [(49, Some(10.0), Some(10.0))]);
        assert_eq!(b.len(49), n);
        b.clear();
        assert!(b.is_empty());
    }

    #[test]
    fn the_range_is_widened_for_a_flat_line() {
        let mut b = TraceBoard::new();
        feed(&mut b, 10, |_| 18.0, |i| 10.0 + i as f32);
        let t = b.trace(0, 0.0, 5.0).unwrap();
        let (lo, hi) = t.range(|p| p.wpm, 4.0).unwrap();
        assert!((hi - lo - 4.0).abs() < 1e-6 && (lo + hi - 36.0).abs() < 1e-6);
        let (lo, hi) = t.range(|p| p.snr_db, 4.0).unwrap();
        assert!(hi - lo >= 4.0);
        assert!(t.range(|_| None, 1.0).is_none());
        assert_eq!(b.latest(0), Some(4.5));
    }

    #[test]
    fn the_axis_has_round_ticks_and_never_more_than_six() {
        assert!(axis_ticks(2.0).is_empty());
        assert_eq!(axis_ticks(30.0), vec![5.0, 10.0, 15.0, 20.0, 25.0]);
        assert_eq!(axis_ticks(120.0), vec![20.0, 40.0, 60.0, 80.0, 100.0]);
        assert!(axis_ticks(f64::NAN).is_empty());
        for span in [8.0, 45.0, 120.0, 330.0] {
            assert!(axis_ticks(span).len() <= 6, "{span}");
        }
    }
}
