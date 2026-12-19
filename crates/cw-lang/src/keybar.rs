//! The dots-and-dashes bar of the learning view (M49, T49.6): the key-down stretches of the key mask of the decoder
//! (`EngineEvent::KeyRun`, in stream time) of the channel the learner follows, cut to a window that ends at the moment of the sound the
//! learner hears. The bar is a pattern of real times (dot, dash, gaps), not text: it names no letter. Both editions use this logic (the
//! program directly, the page's script does the same arithmetic on the runs the session passes on).
//!
//! The key mask reports a stretch a third of a second after it ended ([`KEY_BAR_LAG_S`], measured in
//! `docs/results/m49-t496-rozpoznanie.md`), so with the live sound the bar ends that much behind it; with a replay or a pause the whole
//! past is known and the bar ends exactly at the moment of the sound.

use std::collections::{BTreeMap, VecDeque};

/// How long the key mask needs to report an element, seconds: with the live sound the bar ends this far behind it.
pub const KEY_BAR_LAG_S: f64 = 0.4;
/// How far back the runs are kept, seconds (the replay buffer holds five minutes).
pub const KEEP_S: f64 = 330.0;
/// The seconds the bar shows by default.
pub const DEFAULT_WIDTH_S: f64 = 6.0;
/// The most runs kept per channel (a noisy key mask cannot grow the memory).
const MAX_RUNS: usize = 4000;

/// One key-down stretch cut to the window of the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarRun {
    /// Seconds from the left edge of the window.
    pub from: f64,
    /// Seconds from the left edge of the window.
    pub to: f64,
}

/// A silence between two key-down stretches (see [`KeyBar::gap_at`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// Stream time the silence began (the end of the stretch before it).
    pub from: f64,
    /// Stream time the next stretch began; `None` while it is not known (the silence is open to the live edge).
    pub to: Option<f64>,
}

/// The key-down stretches of the channels.
#[derive(Clone, Debug, Default)]
pub struct KeyBar {
    chans: BTreeMap<u32, VecDeque<(f64, f64)>>,
}

impl KeyBar {
    /// An empty bar.
    pub fn new() -> Self {
        KeyBar::default()
    }

    /// A key-down stretch of `channel` (stream times). A stretch that is not finite or ends before it begins is dropped.
    pub fn on_run(&mut self, channel: u32, t_start: f64, t_end: f64) {
        if !(t_start.is_finite() && t_end.is_finite() && t_end > t_start) {
            return;
        }
        let q = self.chans.entry(channel).or_default();
        q.push_back((t_start, t_end));
        while q.front().is_some_and(|&(_, e)| e < t_end - KEEP_S) || q.len() > MAX_RUNS {
            q.pop_front();
        }
    }

    /// Forgets everything (a new session, the text was cleared).
    pub fn clear(&mut self) {
        self.chans.clear();
    }

    /// The end of the newest stretch of `channel`.
    pub fn latest_end(&self, channel: u32) -> Option<f64> {
        self.chans.get(&channel)?.back().map(|&(_, e)| e)
    }

    /// The moment of the sound the bar ends at: `heard_s` while the sound is a replay or a pause; with the live sound (`None`) the
    /// stream time `now_s` less [`KEY_BAR_LAG_S`], but not before the newest stretch of the channel.
    pub fn right_edge(&self, channel: u32, heard_s: Option<f64>, now_s: f64) -> f64 {
        match heard_s {
            Some(h) => h,
            None => {
                (now_s - KEY_BAR_LAG_S).max(self.latest_end(channel).unwrap_or(f64::NEG_INFINITY))
            }
        }
    }

    /// The silence of `channel` around stream time `t`: from the end of the last stretch that ended by `t` to the start of the next one
    /// (`None` while no later stretch is known: the gap is open to the live edge). `None` when `t` is inside a stretch or the channel has
    /// no stretch before `t` (the start of the gap is unknown).
    pub fn gap_at(&self, channel: u32, t: f64) -> Option<Gap> {
        let q = self.chans.get(&channel)?;
        let idx = q.partition_point(|&(s, _)| s <= t);
        let prev = q.get(idx.checked_sub(1)?)?;
        if prev.1 > t {
            return None;
        }
        Some(Gap {
            from: prev.1,
            to: q.get(idx).map(|&(s, _)| s),
        })
    }

    /// The stretches of `channel` that lie between stream times `from` and `to` (a stretch that is cut by an edge counts only when it is
    /// whole inside: a half stretch would read as a short dot), oldest first, as `(start, end)`.
    pub fn runs_between(&self, channel: u32, from: f64, to: f64) -> Vec<(f64, f64)> {
        self.chans
            .get(&channel)
            .map(|q| {
                q.iter()
                    .copied()
                    .filter(|&(s, e)| s >= from && e <= to)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The stretches of `channel` inside the window `[right_s - width_s, right_s]`, cut to it, oldest first, with times from its left edge.
    pub fn window(&self, channel: u32, right_s: f64, width_s: f64) -> Vec<BarRun> {
        let Some(q) = self.chans.get(&channel) else {
            return Vec::new();
        };
        let left = right_s - width_s;
        q.iter()
            .filter(|&&(s, e)| e > left && s < right_s)
            .map(|&(s, e)| BarRun {
                from: s.max(left) - left,
                to: e.min(right_s) - left,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> KeyBar {
        let mut b = KeyBar::new();
        // a dot, a dash, a dot with the gaps of 20 WPM (60 ms unit)
        b.on_run(3, 10.00, 10.06);
        b.on_run(3, 10.12, 10.30);
        b.on_run(3, 10.36, 10.42);
        b
    }

    #[test]
    fn the_window_cuts_the_runs_and_counts_from_its_left_edge() {
        let b = bar();
        let w = b.window(3, 10.30, 0.30); // [10.00, 10.30]
        assert_eq!(w.len(), 2, "the run after the right edge is not in it");
        assert!((w[0].from - 0.0).abs() < 1e-9 && (w[0].to - 0.06).abs() < 1e-9);
        assert!((w[1].from - 0.12).abs() < 1e-9 && (w[1].to - 0.30).abs() < 1e-9);
        // cut at both edges
        let w = b.window(3, 10.25, 0.20); // [10.05, 10.25]
        assert_eq!(w.len(), 2);
        assert!((w[0].from - 0.0).abs() < 1e-9 && (w[0].to - 0.01).abs() < 1e-9);
        assert!((w[1].from - 0.07).abs() < 1e-9 && (w[1].to - 0.20).abs() < 1e-9);
        // nothing there
        assert!(b.window(3, 20.0, 6.0).is_empty());
        assert!(b.window(4, 10.4, 6.0).is_empty());
    }

    #[test]
    fn the_runs_between_two_times_are_the_whole_ones_inside() {
        let b = bar();
        assert_eq!(b.runs_between(3, 10.0, 10.30).len(), 2);
        assert_eq!(
            b.runs_between(3, 10.05, 10.42),
            vec![(10.12, 10.30), (10.36, 10.42)]
        );
        assert!(b.runs_between(4, 0.0, 99.0).is_empty());
    }

    #[test]
    fn the_bar_ends_at_the_heard_moment_or_a_little_behind_the_live_sound() {
        let b = bar();
        assert_eq!(b.right_edge(3, Some(7.0), 99.0), 7.0);
        // live: the stream time less the lag, but not before what is already known
        assert!((b.right_edge(3, None, 11.0) - (11.0 - KEY_BAR_LAG_S)).abs() < 1e-9);
        assert!((b.right_edge(3, None, 10.5) - 10.42).abs() < 1e-9);
        assert!((b.right_edge(9, None, 11.0) - (11.0 - KEY_BAR_LAG_S)).abs() < 1e-9);
    }

    #[test]
    fn the_gap_around_a_time_has_its_two_ends_or_is_open() {
        let b = bar();
        // between the dot and the dash
        assert_eq!(
            b.gap_at(3, 10.09),
            Some(Gap {
                from: 10.06,
                to: Some(10.12)
            })
        );
        // inside a stretch: no gap
        assert_eq!(b.gap_at(3, 10.2), None);
        // after the last one: open
        assert_eq!(
            b.gap_at(3, 11.0),
            Some(Gap {
                from: 10.42,
                to: None
            })
        );
        // before the first one and on another channel: the beginning is not known
        assert_eq!(b.gap_at(3, 9.0), None);
        assert_eq!(b.gap_at(4, 10.5), None);
    }

    #[test]
    fn bad_runs_are_dropped_and_old_ones_forgotten() {
        let mut b = KeyBar::new();
        b.on_run(0, f64::NAN, 1.0);
        b.on_run(0, 2.0, 1.0);
        assert!(b.latest_end(0).is_none());
        b.on_run(0, 1.0, 1.1);
        b.on_run(0, 1000.0, 1000.1);
        assert_eq!(b.window(0, 1001.0, 2000.0).len(), 1);
        b.clear();
        assert!(b.latest_end(0).is_none());
    }
}
