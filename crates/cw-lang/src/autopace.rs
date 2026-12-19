//! The automatic pace of the Learn area (M49, T49.16): one switch "Auto" that slows the sound down to the speed the learner reads
//! (`max_wpm / station speed`, in steps of 5 %) and catches up on the delay this makes by cutting out the silence between elements.
//! A pure policy: both editions feed it the same readings and ask it for the same plan (the program directly, the page through the port in
//! `web/autopace.js`; the shared vectors are `testdata/learn/autopace-vectors.json`).
//!
//! The rules and thresholds were written before the code (`docs/QUESTIONS.md`, entries "T49.14 do T49.16" and "T49.16: doprecyzowanie
//! reguły"); the measurement is `docs/results/m49-e5-wyniki.md`:
//! - **speed**: `r = max_wpm / used speed`, rounded down to 0,05, kept between 0,35 and 1; the used speed is the median of the last fifteen
//!   readings (one per 0,5 s), chosen after the first three and changed only when the median stays more than 30 % away from it for ten
//!   readings in a row (the first rule, five readings, 15 % and three readings, failed P3: a fade makes the readings drift and jump);
//! - **slowing from the live sound** starts 0,1 s before the live edge (a replay, nothing cut out);
//! - **catching up**: in a silence of at least 1,5 s the sound skips to 0,35 s before the next element and keeps 0,35 s of the silence
//!   after the last one; a silence that is still open is known only up to 1,2 s before the live edge (the key mask reports late and a
//!   running element is not reported at all);
//! - **the limit**: from a delay of 30 s the slowing is off until the delay falls below 24 s;
//! - the sound goes back to live only when nothing is slowed and the delay is at most 0,5 s; a longer delay stays and the button "Live" is
//!   the way out.

use crate::keybar::Gap;
use std::collections::VecDeque;

/// The slowest speed of the replay.
pub const MIN_SPEED: f32 = 0.35;
/// The speeds are multiples of this step.
pub const SPEED_STEP: f32 = 0.05;
/// A slowing from the live sound starts this far before the live edge, seconds.
pub const SLOW_LEAD_S: f64 = 0.1;
/// The shortest silence that is cut, seconds.
pub const GAP_MIN_S: f64 = 1.5;
/// What stays of a cut silence at its beginning and at its end, seconds.
pub const GAP_KEEP_S: f64 = 0.35;
/// The silence is known only up to this far before the live edge, seconds.
pub const KNOWN_EDGE_S: f64 = 1.2;
/// A skip in a silence that is open must gain at least this, seconds.
pub const OPEN_MIN_GAIN_S: f64 = 0.3;
/// The sound goes back to live at a delay of at most this, seconds (when nothing is slowed).
pub const LIVE_LAG_S: f64 = 0.5;
/// From this delay the slowing is off, seconds.
pub const LAG_LIMIT_S: f64 = 30.0;
/// The slowing is on again below this delay, seconds.
pub const LAG_RESUME_S: f64 = 24.0;
/// The readings the median is taken of.
pub const MEDIAN_READINGS: usize = 15;
/// The readings before the first speed is chosen.
pub const FIRST_READINGS: usize = 3;
/// The used speed changes when the median is further away than this (a fraction of the used speed) …
pub const DEVIATION: f32 = 0.30;
/// … for this many readings in a row.
pub const CONFIRM_READINGS: u8 = 10;
/// A new speed is taken only when it differs from the speed the pace asked for last by at least this (two steps); the first choice, the
/// limit of the delay and the return to 1 are not held back.
pub const SPEED_HYSTERESIS: f32 = 0.10;

/// The speed of the sound for a station at `wpm` and a learner who reads up to `max_wpm`: 1 for a station that is not faster, else
/// `max_wpm / wpm` rounded down to [`SPEED_STEP`] and not below [`MIN_SPEED`]. Without a valid value 1.
pub fn speed_for(wpm: f32, max_wpm: f32) -> f32 {
    if !(wpm.is_finite() && max_wpm.is_finite()) || wpm <= 0.0 || max_wpm <= 0.0 || wpm <= max_wpm {
        return 1.0;
    }
    // the small epsilon keeps 0,4 = 10/25 from falling to 0,35 by the rounding of the division
    let r = ((max_wpm / wpm / SPEED_STEP) + 1e-4).floor() * SPEED_STEP;
    r.clamp(MIN_SPEED, 1.0)
}

fn median(v: &VecDeque<f32>) -> f32 {
    let mut s: Vec<f32> = v.iter().copied().collect();
    s.sort_by(f32::total_cmp);
    s[s.len() / 2]
}

/// What the sound is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The live sound.
    Live,
    /// A replay (also the slowed sound).
    Replay,
    /// A pause: the automatic pace does nothing.
    Paused,
    /// A loop: the automatic pace does nothing.
    Looping,
}

/// What the policy is told about the sound at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// What the sound is doing.
    pub mode: Mode,
    /// The moment of the stream that is heard (a replay), seconds.
    pub heard_s: Option<f64>,
    /// The live edge of the stream, seconds.
    pub head_s: f64,
    /// The speed the sound has now.
    pub speed: f32,
    /// The highest speed the learner reads, WPM.
    pub max_wpm: f32,
    /// The silence around the heard moment (from the key track of the followed channel).
    pub gap: Option<Gap>,
}

/// What to do now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plan {
    /// A new speed.
    pub speed: Option<f32>,
    /// Play on from this stream time (no lead).
    pub seek: Option<f64>,
    /// Go back to the live sound.
    pub live: bool,
}

/// The state of the automatic pace of one learner: the readings of the speed of the followed station and the limit.
#[derive(Clone, Debug)]
pub struct Pacer {
    readings: VecDeque<f32>,
    used: Option<f32>,
    deviating: u8,
    limited: bool,
    /// The speed the pace asked for last (1 at the start).
    asked: f32,
    /// The first choice of the speed was made (it is not held back by the hysteresis).
    chosen: bool,
}

impl Default for Pacer {
    fn default() -> Self {
        Pacer {
            readings: VecDeque::new(),
            used: None,
            deviating: 0,
            limited: false,
            asked: 1.0,
            chosen: false,
        }
    }
}

impl Pacer {
    /// A pacer that has seen nothing.
    pub fn new() -> Self {
        Pacer::default()
    }

    /// Forgets the readings (another station is followed, a new session).
    pub fn clear(&mut self) {
        *self = Pacer::default();
    }

    /// The speed of the station that the pace goes by, WPM (`None` before the first choice).
    pub fn used_wpm(&self) -> Option<f32> {
        self.used
    }

    /// The slowing is switched off by the limit of the delay.
    pub fn limited(&self) -> bool {
        self.limited
    }

    /// A reading of the speed of the followed station (every 0,5 s of stream time); a missing or invalid reading is skipped.
    pub fn on_reading(&mut self, wpm: Option<f32>) {
        let Some(w) = wpm.filter(|w| w.is_finite() && *w > 0.0) else {
            return;
        };
        self.readings.push_back(w);
        while self.readings.len() > MEDIAN_READINGS {
            self.readings.pop_front();
        }
        let m = median(&self.readings);
        match self.used {
            None => {
                if self.readings.len() >= FIRST_READINGS {
                    self.used = Some(m);
                }
            }
            Some(u) => {
                if (m - u).abs() > DEVIATION * u {
                    self.deviating += 1;
                    if self.deviating >= CONFIRM_READINGS {
                        self.used = Some(m);
                        self.deviating = 0;
                    }
                } else {
                    self.deviating = 0;
                }
            }
        }
    }

    /// The speed the pace asks for at a delay of `lag_s` (1 before the first choice and while the limit holds); a change smaller than
    /// [`SPEED_HYSTERESIS`] is not taken.
    pub fn wanted_speed(&mut self, max_wpm: f32, lag_s: f64) -> f32 {
        let was_limited = self.limited;
        if lag_s >= LAG_LIMIT_S {
            self.limited = true;
        } else if lag_s < LAG_RESUME_S {
            self.limited = false;
        }
        let raw = match (self.used, self.limited) {
            (Some(u), false) => speed_for(u, max_wpm),
            _ => 1.0,
        };
        let first = self.used.is_some() && !self.chosen;
        if first {
            self.chosen = true;
        }
        if first
            || self.limited != was_limited
            || raw >= 1.0
            || (raw - self.asked).abs() >= SPEED_HYSTERESIS - 1e-4
        {
            self.asked = raw;
        }
        self.asked
    }

    /// The plan for this moment (called every frame): the speed, the skip over a silence, or the return to the live sound.
    pub fn plan(&mut self, inp: &Input) -> Plan {
        let mut plan = Plan::default();
        let lag = match inp.mode {
            Mode::Live => 0.0,
            _ => inp.heard_s.map_or(0.0, |h| (inp.head_s - h).max(0.0)),
        };
        let r = self.wanted_speed(inp.max_wpm, lag);
        match inp.mode {
            Mode::Paused | Mode::Looping => {}
            Mode::Live => {
                if r < 1.0 {
                    plan.speed = Some(r);
                    plan.seek = Some(inp.head_s - SLOW_LEAD_S);
                }
            }
            Mode::Replay => {
                if (inp.speed - r).abs() > 1e-3 {
                    plan.speed = Some(r);
                }
                if r >= 1.0 && lag <= LIVE_LAG_S {
                    plan.live = true;
                    return plan;
                }
                if let (Some(h), Some(g)) = (inp.heard_s, inp.gap) {
                    plan.seek = catch_up(h, inp.head_s, g);
                }
            }
        }
        plan
    }
}

/// The skip over a silence: to 0,35 s before the next element when the silence is at least 1,5 s long and the sound is 0,35 s into it; in
/// a silence that is open, to 0,35 s before the end of what is known of it. `None` when nothing is cut.
pub fn catch_up(heard_s: f64, head_s: f64, gap: Gap) -> Option<f64> {
    if heard_s < gap.from + GAP_KEEP_S {
        return None;
    }
    match gap.to {
        Some(next) => {
            let target = next - GAP_KEEP_S;
            (next - gap.from >= GAP_MIN_S && heard_s < target).then_some(target)
        }
        None => {
            let known = head_s - KNOWN_EDGE_S;
            let target = known - GAP_KEEP_S;
            (known - gap.from >= GAP_MIN_S && target - heard_s >= OPEN_MIN_GAIN_S).then_some(target)
        }
    }
}

/// A deterministic model of the sound and of the pace that goes by this policy, for the measurements P4 to P6 of `docs/QUESTIONS.md` (the
/// program and the page have the real transport; this model has the same arithmetic: every frame the heard moment advances by `speed · dt`
/// and the live edge by `dt`).
pub mod sim {
    use super::{Input, Mode, Pacer};
    use crate::keybar::KeyBar;

    /// The frame of the model, seconds.
    pub const FRAME_S: f64 = 0.02;

    /// What the model is given.
    pub struct SimInput<'a> {
        /// The highest speed the learner reads, WPM.
        pub max_wpm: f32,
        /// The key-down stretches `(start, end, reported_at)` in stream time, `reported_at` being when the key track delivered it.
        pub runs: &'a [(f64, f64, f64)],
        /// The readings of the speed `(time, wpm)`, one per 0,5 s.
        pub readings: &'a [(f64, f32)],
        /// The seconds to run.
        pub duration_s: f64,
    }

    /// A skip over a silence: the heard moment before and after (stream time).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Skip {
        /// Where the sound was.
        pub from: f64,
        /// Where it went on.
        pub to: f64,
    }

    /// What the model did.
    #[derive(Debug, Default)]
    pub struct SimResult {
        /// The skips over silences (a slowing that starts at the live edge is not one).
        pub skips: Vec<Skip>,
        /// The changes of the speed `(time, speed)`, the first of them being the first choice.
        pub speed_changes: Vec<(f64, f32)>,
        /// The delay of the sound every 0,5 s `(time, seconds)`.
        pub lag: Vec<(f64, f64)>,
        /// The greatest delay.
        pub max_lag: f64,
        /// The returns to the live sound.
        pub live_jumps: u32,
    }

    /// Runs the model: the sound is live at the start; the pace slows it down and catches up as the policy says.
    pub fn simulate(i: &SimInput) -> SimResult {
        let mut pacer = Pacer::new();
        let mut keys = KeyBar::new();
        let mut out = SimResult::default();
        let (mut next_run, mut next_reading) = (0usize, 0usize);
        let mut heard: Option<f64> = None;
        let mut speed = 1.0f32;
        let mut t = 0.0f64;
        let mut next_lag = 0.0f64;
        while t < i.duration_s {
            while i.readings.get(next_reading).is_some_and(|r| r.0 <= t) {
                pacer.on_reading(Some(i.readings[next_reading].1));
                next_reading += 1;
            }
            while i.runs.get(next_run).is_some_and(|r| r.2 <= t) {
                let r = i.runs[next_run];
                keys.on_run(0, r.0, r.1);
                next_run += 1;
            }
            let mode = if heard.is_some() {
                Mode::Replay
            } else {
                Mode::Live
            };
            let plan = pacer.plan(&Input {
                mode,
                heard_s: heard,
                head_s: t,
                speed,
                max_wpm: i.max_wpm,
                gap: heard.and_then(|h| keys.gap_at(0, h)),
            });
            if let Some(s) = plan.speed {
                if (s - speed).abs() > 1e-3 {
                    out.speed_changes.push((t, s));
                }
                speed = s;
            }
            if plan.live {
                heard = None;
                out.live_jumps += 1;
            } else if let Some(to) = plan.seek {
                if let Some(h) = heard {
                    out.skips.push(Skip { from: h, to });
                }
                heard = Some(to.min(t));
            }
            t += FRAME_S;
            if let Some(h) = heard.as_mut() {
                *h = (*h + f64::from(speed) * FRAME_S).min(t);
            }
            let lag = heard.map_or(0.0, |h| t - h);
            out.max_lag = out.max_lag.max(lag);
            if t >= next_lag {
                out.lag.push((t, lag));
                next_lag = t + 0.5;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(p: &mut Pacer, w: &[f32]) {
        for x in w {
            p.on_reading(Some(*x));
        }
    }

    #[test]
    fn the_speed_is_the_ratio_rounded_down_and_not_below_the_slowest() {
        assert_eq!(speed_for(18.0, 18.0), 1.0);
        assert_eq!(speed_for(12.0, 18.0), 1.0, "a slower station is not slowed");
        assert!((speed_for(25.0, 10.0) - 0.40).abs() < 1e-6);
        assert!((speed_for(30.0, 18.0) - 0.60).abs() < 1e-6);
        assert!((speed_for(24.0, 18.0) - 0.75).abs() < 1e-6);
        assert!(
            (speed_for(26.0, 18.0) - 0.65).abs() < 1e-6,
            "0,692 rounds down to 0,65"
        );
        assert!((speed_for(60.0, 10.0) - MIN_SPEED).abs() < 1e-6);
        for bad in [f32::NAN, 0.0, -3.0] {
            assert_eq!(speed_for(bad, 18.0), 1.0);
            assert_eq!(speed_for(30.0, bad), 1.0);
        }
    }

    #[test]
    fn the_used_speed_is_chosen_after_three_readings_and_follows_a_lasting_change_only() {
        let mut p = Pacer::new();
        feed(&mut p, &[20.0, 20.0]);
        assert_eq!(p.used_wpm(), None);
        feed(&mut p, &[21.0]);
        assert_eq!(p.used_wpm(), Some(20.0));
        // a spike of two readings (a fade) changes nothing
        feed(&mut p, &[40.0, 40.0, 20.0, 20.0, 20.0]);
        assert_eq!(p.used_wpm(), Some(20.0));
        // 14 % away is no change; a median more than 30 % away that lasts for ten readings (5 s) is
        feed(&mut p, &[22.8, 22.8, 22.8, 22.8, 22.8]);
        assert_eq!(p.used_wpm(), Some(20.0));
        feed(&mut p, &[30.0; 12]);
        assert_eq!(p.used_wpm(), Some(20.0), "the median needs the new speed in more than half of the readings and then ten readings");
        feed(&mut p, &[30.0; 8]);
        assert_eq!(p.used_wpm(), Some(30.0));
        // missing and invalid readings are skipped
        p.on_reading(None);
        p.on_reading(Some(f32::NAN));
        p.on_reading(Some(-1.0));
        assert_eq!(p.used_wpm(), Some(30.0));
        p.clear();
        assert_eq!(p.used_wpm(), None);
    }

    fn input(mode: Mode, heard: Option<f64>, head: f64, speed: f32, gap: Option<Gap>) -> Input {
        Input {
            mode,
            heard_s: heard,
            head_s: head,
            speed,
            max_wpm: 10.0,
            gap,
        }
    }

    #[test]
    fn a_slowing_from_the_live_sound_starts_just_before_the_edge() {
        let mut p = Pacer::new();
        // before the first choice: nothing
        assert_eq!(
            p.plan(&input(Mode::Live, None, 50.0, 1.0, None)),
            Plan::default()
        );
        feed(&mut p, &[25.0; 3]);
        let plan = p.plan(&input(Mode::Live, None, 50.0, 1.0, None));
        assert_eq!(plan.speed.map(|s| (s * 100.0).round()), Some(40.0));
        assert_eq!(plan.seek, Some(50.0 - SLOW_LEAD_S));
        assert!(!plan.live);
        // a slower station than the learner: the live sound stays live
        let mut q = Pacer::new();
        feed(&mut q, &[8.0; 3]);
        assert_eq!(
            q.plan(&input(Mode::Live, None, 50.0, 1.0, None)),
            Plan::default()
        );
        // a pause and a loop are the learner's
        for m in [Mode::Paused, Mode::Looping] {
            assert_eq!(
                p.plan(&input(m, Some(40.0), 50.0, 0.5, None)),
                Plan::default()
            );
        }
    }

    #[test]
    fn a_silence_is_cut_to_the_edge_of_the_next_element_and_a_short_one_is_not() {
        // a closed silence of 3 s: from 10.0 to 13.0
        let g = Gap {
            from: 10.0,
            to: Some(13.0),
        };
        assert_eq!(
            catch_up(10.2, 30.0, g),
            None,
            "0,35 s of the silence are kept first"
        );
        assert_eq!(catch_up(10.35, 30.0, g), Some(12.65));
        assert_eq!(catch_up(11.5, 30.0, g), Some(12.65));
        assert_eq!(catch_up(12.7, 30.0, g), None, "the last 0,35 s are kept");
        // a silence below 1,5 s (a word gap at 20 WPM is 0,35 s) is not cut
        assert_eq!(
            catch_up(
                10.5,
                30.0,
                Gap {
                    from: 10.0,
                    to: Some(11.4)
                }
            ),
            None
        );
        assert_eq!(
            catch_up(
                10.5,
                30.0,
                Gap {
                    from: 10.0,
                    to: Some(11.5)
                }
            ),
            Some(11.15)
        );
        // an open silence is known up to 1,2 s before the edge
        let open = Gap {
            from: 10.0,
            to: None,
        };
        let t = catch_up(10.5, 20.0, open).unwrap();
        assert!((t - 18.45).abs() < 1e-9, "{t}");
        assert_eq!(
            catch_up(18.3, 20.0, open),
            None,
            "a gain below 0,3 s is not worth a jump"
        );
        assert_eq!(
            catch_up(10.5, 11.5, open),
            None,
            "the known part of the silence is below 1,5 s"
        );
        assert_eq!(
            catch_up(10.2, 20.0, open),
            None,
            "0,35 s are kept at the beginning"
        );
    }

    use super::sim::{simulate, SimInput};

    /// Readings of a constant speed every 0,5 s.
    fn readings(wpm: f32, secs: f64) -> Vec<(f64, f32)> {
        (0..(secs / 0.5) as usize)
            .map(|k| (k as f64 * 0.5, wpm))
            .collect()
    }

    #[test]
    fn every_silence_of_at_least_one_and_a_half_seconds_shortens_the_delay_by_its_length_less_0_7_s(
    ) {
        // P5: a long burst of dots (0,1 s on, 0,1 s off) so that the sound is far behind, then bursts of 5 s, each followed by a silence of
        // 1,6, 2, 3, 5, 1,5 or 4 s; a station at 25 WPM, a learner at 10 WPM. The silences are closed when the sound reaches them (the delay
        // is more than the silence and the 0,5 s the key track needs), so the rule of the closed silence is the one measured
        let mut runs = Vec::new();
        let mut t = 1.0;
        let mut gaps = Vec::new();
        for (k, g) in [1.6, 2.0, 3.0, 5.0, 1.45, 4.0].into_iter().enumerate() {
            for _ in 0..(if k == 0 { 200 } else { 25 }) {
                runs.push((t, t + 0.1, t + 0.1 + 0.4));
                t += 0.2;
            }
            gaps.push((t - 0.1, g)); // the silence began at the end of the last dot
            t += g - 0.1;
        }
        for _ in 0..25 {
            runs.push((t, t + 0.1, t + 0.1 + 0.4)); // a last burst closes the last silence
            t += 0.2;
        }
        let end = t + 40.0; // the sound is behind by up to the limit: it needs the time to reach the last silence
        let r = simulate(&SimInput {
            max_wpm: 10.0,
            runs: &runs,
            readings: &readings(25.0, end),
            duration_s: end,
        });
        assert!(!r.skips.is_empty());
        for (from, len) in gaps {
            let skip = r
                .skips
                .iter()
                .find(|s| s.from >= from && s.from < from + len);
            if len < GAP_MIN_S {
                assert!(skip.is_none(), "{len} s is not cut: {skip:?}");
                continue;
            }
            let s = skip.unwrap_or_else(|| panic!("the silence of {len} s at {from} is cut"));
            let gain = s.to - s.from;
            assert!(
                (gain - (len - 0.7)).abs() <= 0.15,
                "the silence of {len} s gains {gain} s, not {}",
                len - 0.7
            );
        }
    }

    #[test]
    fn the_delay_never_passes_the_limit_in_ten_minutes_of_continuous_sending() {
        // P6: 20 s of 0,4 s marks with 0,1 s spaces (80 % key down), then 5 s of silence, for 10 minutes; a station at 25 WPM, a learner at 10
        let mut runs = Vec::new();
        let mut t = 0.5;
        while t < 600.0 {
            for _ in 0..40 {
                runs.push((t, t + 0.4, t + 0.8));
                t += 0.5;
            }
            t += 5.0;
        }
        let r = simulate(&SimInput {
            max_wpm: 10.0,
            runs: &runs,
            readings: &readings(25.0, 600.0),
            duration_s: 600.0,
        });
        assert!(r.max_lag <= 31.0, "the delay reached {} s", r.max_lag);
        assert!(
            r.max_lag >= 29.0,
            "the test must reach the limit: {} s",
            r.max_lag
        );
        assert!(
            r.speed_changes.len() >= 3,
            "the limit switches the slowing off and on: {:?}",
            r.speed_changes
        );
    }

    #[test]
    fn a_slowed_sound_of_a_steady_station_changes_its_speed_only_at_the_limit() {
        // P2 in the model: the first choice, then nothing, for 120 s
        let r = simulate(&SimInput {
            max_wpm: 10.0,
            runs: &[],
            readings: &readings(20.0, 120.0),
            duration_s: 120.0,
        });
        // the first choice (0,5), and at a delay of 30 s (after 60 s of 0,5 s per second) the limit switches the slowing off: no other change
        assert_eq!(r.speed_changes.len(), 2, "{:?}", r.speed_changes);
        assert!(
            (r.speed_changes[0].1 - 0.5).abs() < 1e-6 && (r.speed_changes[1].1 - 1.0).abs() < 1e-6
        );
        assert!(
            (r.speed_changes[1].0 - 61.0).abs() < 1.5,
            "{:?}",
            r.speed_changes
        );
        assert!(r.max_lag > 29.0 && r.max_lag < 31.0, "{}", r.max_lag);
    }

    /// The vectors both editions must give (`testdata/learn/autopace-vectors.json`; the page's `web/autopace.js` is tested against them too).
    #[test]
    fn autopace_vectors() {
        let v: serde_json::Value = serde_json::from_str(include_str!(
            "../../../testdata/learn/autopace-vectors.json"
        ))
        .unwrap();
        let num = |x: &serde_json::Value| x.as_f64();
        for case in v["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let mut p = Pacer::new();
            for (i, st) in case["steps"].as_array().unwrap().iter().enumerate() {
                if let Some(w) = st.get("reading") {
                    p.on_reading(w.as_f64().map(|x| x as f32));
                    continue;
                }
                let pl = &st["plan"];
                let mode = match pl["mode"].as_str().unwrap() {
                    "live" => Mode::Live,
                    "replay" => Mode::Replay,
                    "paused" => Mode::Paused,
                    _ => Mode::Looping,
                };
                let gap = pl["gap"].as_object().map(|g| Gap {
                    from: g["from"].as_f64().unwrap(),
                    to: g["to"].as_f64(),
                });
                let got = p.plan(&Input {
                    mode,
                    heard_s: num(&pl["heard"]),
                    head_s: pl["head"].as_f64().unwrap(),
                    speed: pl["speed"].as_f64().unwrap() as f32,
                    max_wpm: pl["max_wpm"].as_f64().unwrap_or(10.0) as f32,
                    gap,
                });
                let e = &st["expect"];
                let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
                    (None, None) => true,
                    (Some(x), Some(y)) => (x - y).abs() < 1e-6,
                    _ => false,
                };
                assert!(
                    same(got.speed.map(f64::from), num(&e["speed"])),
                    "{name} step {i}: speed {:?} vs {}",
                    got.speed,
                    e["speed"]
                );
                assert!(
                    same(got.seek, num(&e["seek"])),
                    "{name} step {i}: seek {:?} vs {}",
                    got.seek,
                    e["seek"]
                );
                assert_eq!(
                    got.live,
                    e["live"].as_bool().unwrap(),
                    "{name} step {i}: live"
                );
            }
        }
    }
}
