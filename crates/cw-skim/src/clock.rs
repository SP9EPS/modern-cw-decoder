//! From seconds of a band's stream to Unix time (SPEC §32). A pure structure: the caller brings every time.

use std::collections::VecDeque;

/// Length of the stretch of the stream whose earliest arrival the live map follows, seconds.
pub const WINDOW_S: f64 = 120.0;
/// Most seconds the offset of a live map grows per second of the stream (frames lost before the source accumulate).
pub const RISE_PER_S: f64 = 0.02;
/// Most seconds the offset of a live map shrinks per second of the stream (an arrival cannot be early, so an earlier one is
/// believed quickly; below 1, so the mapped time never goes back).
pub const FALL_PER_S: f64 = 0.5;
/// Spacing of the points of a live map, seconds of the stream.
const POINT_EVERY_S: f64 = 1.0;
/// Stretch of the stream whose points are kept, seconds.
const KEEP_S: f64 = 3600.0;
/// Segments kept.
const KEEP_SEGMENTS: usize = 64;
/// Two segment borders closer than this are one.
const SAME_S: f64 = 1e-6;

#[derive(Clone, Debug, Default)]
struct Segment {
    /// Stream time this segment starts at.
    from_s: f64,
    /// `(stream time, Unix time - stream time)`, ascending in stream time.
    points: VecDeque<(f64, f64)>,
    /// Candidates of the offset that can still become the earliest of the window: ascending in both members.
    lows: VecDeque<(f64, f64)>,
}

/// Maps seconds of one stream to Unix time, segment by segment: a segment starts where the stream lost an unknown length of
/// time (silence, a new file). Inside a segment the mapped time never goes back.
#[derive(Clone, Debug, Default)]
pub struct ClockMap {
    segments: Vec<Segment>,
}

impl ClockMap {
    /// A map that knows nothing yet.
    pub fn new() -> ClockMap {
        ClockMap::default()
    }

    /// Starts a segment at `from_s` whose first frame has Unix time `unix_s`, exactly (a recording).
    pub fn anchor(&mut self, from_s: f64, unix_s: f64) {
        self.start(from_s);
        if let Some(s) = self.segments.last_mut() {
            s.points.clear();
            s.lows.clear();
            s.points.push_back((from_s, unix_s - from_s));
        }
    }

    /// A segment starts at `from_s`; the next [`ClockMap::observe`] places it. Calling it again for the same time changes
    /// nothing.
    pub fn start(&mut self, from_s: f64) {
        if self
            .segments
            .last()
            .is_some_and(|s| from_s <= s.from_s + SAME_S)
        {
            return;
        }
        self.segments.push(Segment {
            from_s,
            ..Segment::default()
        });
        if self.segments.len() > KEEP_SEGMENTS {
            self.segments.remove(0);
        }
    }

    /// Live: at Unix time `arrival_s` the stream had arrived up to `stream_s`. Data can only be late, so the offset follows the
    /// earliest arrival of the last [`WINDOW_S`] of the stream, never the mean: a source that delivers a backlog faster than
    /// real time does not move it, and it grows slowly as lost frames accumulate.
    pub fn observe(&mut self, arrival_s: f64, stream_s: f64) {
        if !(arrival_s.is_finite() && stream_s.is_finite()) {
            return;
        }
        if self.segments.is_empty() {
            self.start(0.0);
        }
        let n = self.segments.len();
        // a new segment does not start before the time the one before it had reached
        let floor = n
            .checked_sub(2)
            .and_then(|i| self.segments[i].points.back())
            .map(|p| p.1);
        let Some(seg) = self.segments.last_mut() else {
            return;
        };
        let cand = arrival_s - stream_s;
        while seg.lows.back().is_some_and(|l| l.1 >= cand) {
            seg.lows.pop_back();
        }
        seg.lows.push_back((stream_s, cand));
        while seg.lows.front().is_some_and(|l| l.0 < stream_s - WINDOW_S) {
            seg.lows.pop_front();
        }
        let target = seg.lows.front().map_or(cand, |l| l.1);
        let Some(&(last_s, off)) = seg.points.back() else {
            let first = floor.map_or(target, |f| target.max(f));
            seg.points.push_back((stream_s, first));
            return;
        };
        let ds = stream_s - last_s;
        if ds <= 0.0 {
            return;
        }
        let next = if target < off {
            target.max(off - FALL_PER_S * ds)
        } else {
            target.min(off + RISE_PER_S * ds)
        };
        // points are not closer than a second apart, but for the newest one, which moves
        let n = seg.points.len();
        if n >= 2 && last_s - seg.points[n - 2].0 < POINT_EVERY_S {
            seg.points.pop_back();
        }
        seg.points.push_back((stream_s, next));
        while seg.points.front().is_some_and(|p| p.0 < stream_s - KEEP_S) && seg.points.len() > 1 {
            seg.points.pop_front();
        }
    }

    /// The Unix time of `stream_s`; `None` while nothing was anchored or observed.
    pub fn unix(&self, stream_s: f64) -> Option<f64> {
        let placed = |s: &&Segment| !s.points.is_empty();
        let seg = self
            .segments
            .iter()
            .rev()
            .filter(placed)
            .find(|s| s.from_s < stream_s - SAME_S)
            .or_else(|| self.segments.iter().find(placed))?;
        let p = &seg.points;
        let k = p.partition_point(|x| x.0 < stream_s);
        let off = if k == 0 {
            p.front()?.1
        } else if k == p.len() {
            p.back()?.1
        } else {
            let (a, b) = (p[k - 1], p[k]);
            a.1 + (b.1 - a.1) * (stream_s - a.0) / (b.0 - a.0)
        };
        Some(stream_s + off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_800_000_000.0;

    fn at(m: &ClockMap, s: f64) -> f64 {
        m.unix(s).unwrap() - T0
    }

    #[test]
    fn a_recording_is_exact_and_every_file_is_a_segment() {
        let mut m = ClockMap::new();
        assert!(m.unix(1.0).is_none());
        m.anchor(0.0, T0);
        m.anchor(100.0, T0 + 7_200.0);
        assert!((at(&m, 0.0)).abs() < 1e-6);
        assert!((at(&m, 99.0) - 99.0).abs() < 1e-6);
        assert!((at(&m, 100.0) - 100.0).abs() < 1e-6); // the last frame of the first file
        assert!((at(&m, 101.0) - 7_201.0).abs() < 1e-6);
        m.start(100.0); // again: nothing changes
        assert!((at(&m, 101.0) - 7_201.0).abs() < 1e-6);
    }

    /// Observes every 0.1 s of wall time; `lag(t)` is how late the frame at wall time `t` of its own signal arrives.
    fn run(m: &mut ClockMap, from: &mut f64, secs: f64, lag: impl Fn(f64) -> f64) -> Vec<f64> {
        let mut mapped = Vec::new();
        for _ in 0..(secs * 10.0).round() as usize {
            *from += 0.1;
            let s = *from;
            m.observe(T0 + s + lag(s), s);
            mapped.push(at(m, s));
        }
        mapped
    }

    #[test]
    fn a_backlog_at_the_start_is_left_behind_quickly_and_does_not_move_a_settled_map() {
        let mut m = ClockMap::new();
        let mut s = 0.0;
        // 6 s behind at first, delivered 1.6 times faster than real time until it has caught up, then a jitter of 50 ms
        let lag = |s: f64| {
            (6.0 - 0.375 * s).max(0.0)
                + if ((s * 10.0) as u64).is_multiple_of(3) {
                    0.0
                } else {
                    0.05
                }
        };
        let mapped = run(&mut m, &mut s, 30.0, lag);
        assert!((mapped[mapped.len() - 1] - 30.0).abs() < 0.02, "{mapped:?}");
        assert!(mapped.windows(2).all(|w| w[1] > w[0]), "never backwards");
        // later the source stalls and catches up again: the earliest arrivals of the window hold the map
        let mapped = run(&mut m, &mut s, 60.0, |t| {
            (6.0 - 0.375 * (t - 30.0)).clamp(0.0, 6.0)
        });
        assert!((mapped[mapped.len() - 1] - 90.0).abs() < 0.05);
        assert!((at(&m, 45.0) - 45.0).abs() < 0.05);
    }

    #[test]
    fn frames_lost_before_the_source_are_taken_up_slowly() {
        let mut m = ClockMap::new();
        let mut s = 0.0;
        run(&mut m, &mut s, 100.0, |_| 0.0);
        // 0.6 s of signal lost: from now on the stream is 0.6 s behind the wall
        let mapped = run(&mut m, &mut s, 300.0, |_| 0.6);
        let off: Vec<f64> = mapped
            .iter()
            .enumerate()
            .map(|(i, u)| u - (100.0 + 0.1 * (i + 1) as f64))
            .collect();
        assert!(off[0].abs() < 1e-3, "no jump");
        assert!(off
            .windows(2)
            .all(|w| w[1] - w[0] <= RISE_PER_S * 0.1 + 1e-6));
        assert!((off[off.len() - 1] - 0.6).abs() < 1e-3);
        // what was mapped before is mapped the same
        assert!((at(&m, 50.0) - 50.0).abs() < 1e-3);
    }

    #[test]
    fn a_silence_starts_a_segment_and_keeps_the_earlier_times() {
        let mut m = ClockMap::new();
        let mut s = 0.0;
        run(&mut m, &mut s, 20.0, |_| 0.0);
        m.start(s);
        // an hour of silence, which the stream time does not contain
        let before = s;
        run(&mut m, &mut s, 20.0, |_| 3_600.0);
        assert!((at(&m, 10.0) - 10.0).abs() < 1e-3);
        assert!((at(&m, before) - before).abs() < 1e-3);
        assert!((at(&m, before + 5.0) - (before + 3_605.0)).abs() < 1e-3);
    }
}
