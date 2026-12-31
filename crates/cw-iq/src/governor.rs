//! The overload governor of the decoder budgets: the skimmer and the band mode take the number of decoders from the delay of their work.

/// A step is late when the data wait longer than this, s: the budget is cut.
pub const OVERLOAD_LAG_S: f64 = 1.0;
/// Time the lag must stay above [`OVERLOAD_LAG_S`] before the first cut, and between two cuts, s.
pub const CUT_EVERY_S: f64 = 2.0;
/// Size of a cut, percent of the current budget.
pub const CUT_PERCENT: usize = 10;
/// The budget is never cut below this (unless the configured budget is smaller).
pub const FLOOR_TRACKS: usize = 32;
/// The lag under which a step counts as calm, s.
pub const CALM_LAG_S: f64 = 0.3;
/// Seconds of calm before the first raise, and before a raise after one that has held.
pub const CALM_FOR_S: f64 = 60.0;
/// A raise is one step of the budget, given in this many parts.
pub const RAISE_PARTS: usize = 5;
/// Time between two parts of a raise, s.
pub const RAISE_EVERY_S: f64 = 5.0;
/// Time the lag must stay at [`CALM_LAG_S`] or above, while a raise is open, before the raise is taken back, s.
pub const TAKE_BACK_S: f64 = 1.0;
/// The longest time of calm that a raise waits for, however many raises have been taken back, s.
pub const LONGEST_CALM_S: f64 = 960.0;

/// A raise that is being given or watched.
#[derive(Clone, Copy, Debug)]
struct Raise {
    /// The budget before it.
    from: usize,
    /// Parts given so far.
    parts: usize,
    /// Time of the last part.
    part_s: f64,
}

/// The overload governor: it gives the number of decoders from the delay of the work, fed with `(now_s, lag_s)`. It reads no
/// clock.
///
/// **The cut.** A lag that stays above [`OVERLOAD_LAG_S`] for [`CUT_EVERY_S`] s cuts [`CUT_PERCENT`] %, and again every
/// [`CUT_EVERY_S`] s while it lasts, down to [`FLOOR_TRACKS`]. (A shorter spike is left alone: at the start all tracks open at
/// once and decode the seconds before them, which delays the work by a second or so and would cost decoders for minutes.)
///
/// **The way back.** After [`CALM_FOR_S`] s with the lag below [`CALM_LAG_S`] a raise begins: [`CUT_PERCENT`] % of the
/// configured budget, given in [`RAISE_PARTS`] parts, one every [`RAISE_EVERY_S`] s, a part only while the lag is below
/// [`CALM_LAG_S`]. The raise stays open until [`CALM_FOR_S`] s after its last part. While it is open, a lag of [`CALM_LAG_S`] or
/// more for [`TAKE_BACK_S`] s takes it back (the budget is what it was before), the time of calm that the next raise waits for
/// doubles (at most [`LONGEST_CALM_S`]), and it counts as a cut. A raise that has held sets that time to [`CALM_FOR_S`] again,
/// and the next one begins at once when the budget is still below the configured one. So a computer that was busy with something
/// else gets its decoders back, and one that is too slow for the number is asked again ever more seldom, and each try is taken
/// back after a second or two of a small delay.
///
/// Without an open raise a lag between the two limits holds the budget and restarts the time of calm.
#[derive(Clone, Debug)]
pub struct Governor {
    max: usize,
    budget: usize,
    /// Since when the lag is too large, or the time of the last cut.
    late_since: Option<f64>,
    calm_since: Option<f64>,
    /// The calm that the next raise waits for, s.
    wait_s: f64,
    raise: Option<Raise>,
    /// Since when the lag is not calm while a raise is open.
    uneasy_since: Option<f64>,
}

impl Governor {
    /// A governor with the configured budget `max`.
    pub fn new(max: usize) -> Governor {
        Governor {
            max,
            budget: max,
            late_since: None,
            calm_since: None,
            wait_s: CALM_FOR_S,
            raise: None,
            uneasy_since: None,
        }
    }

    /// The number of decoders now.
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Takes the lag of the work at the time `now_s` and gives the budget.
    pub fn update(&mut self, now_s: f64, lag_s: f64) -> usize {
        if lag_s <= OVERLOAD_LAG_S {
            self.late_since = None;
        }
        // the take-back comes before the cut
        if self.raise.is_some() && lag_s >= CALM_LAG_S {
            let since = *self.uneasy_since.get_or_insert(now_s);
            if now_s - since >= TAKE_BACK_S {
                self.take_back(now_s, lag_s);
                return self.budget;
            }
        } else {
            self.uneasy_since = None;
        }
        if lag_s > OVERLOAD_LAG_S {
            self.calm_since = None;
            let since = *self.late_since.get_or_insert(now_s);
            if now_s - since >= CUT_EVERY_S {
                let cut = (self.budget * CUT_PERCENT / 100).max(1);
                let floor = FLOOR_TRACKS.min(self.max);
                self.budget = self.budget.saturating_sub(cut).max(floor);
                self.late_since = Some(now_s);
            }
        } else if lag_s < CALM_LAG_S {
            self.calm(now_s);
        } else {
            self.calm_since = None;
        }
        self.budget
    }

    /// An update with a calm lag: the next part of the open raise, its end, or the beginning of one.
    fn calm(&mut self, now_s: f64) {
        if let Some(mut raise) = self.raise {
            if raise.parts < RAISE_PARTS {
                if now_s - raise.part_s >= RAISE_EVERY_S {
                    raise.parts += 1;
                    raise.part_s = now_s;
                    self.give(raise);
                }
                return;
            }
            if now_s - raise.part_s < CALM_FOR_S {
                return;
            }
            // it has held
            self.raise = None;
            self.wait_s = CALM_FOR_S;
            self.calm_since = None;
            if self.budget < self.max {
                self.begin_raise(now_s);
            }
        } else if self.budget < self.max {
            let since = *self.calm_since.get_or_insert(now_s);
            if now_s - since >= self.wait_s {
                self.begin_raise(now_s);
            }
        }
    }

    /// Opens a raise and gives its first part.
    fn begin_raise(&mut self, now_s: f64) {
        self.calm_since = None;
        self.give(Raise {
            from: self.budget,
            parts: 1,
            part_s: now_s,
        });
    }

    /// Sets the budget that the parts given so far make, and keeps the raise open.
    fn give(&mut self, raise: Raise) {
        let up = (self.max * CUT_PERCENT / 100).max(1);
        self.budget = (raise.from + up * raise.parts / RAISE_PARTS).min(self.max);
        self.raise = Some(raise);
    }

    /// Ends the open raise: the budget is what it was before, the next one waits twice as long, and it counts as a cut.
    fn take_back(&mut self, now_s: f64, lag_s: f64) {
        if let Some(raise) = self.raise.take() {
            self.budget = raise.from;
            self.wait_s = (self.wait_s * 2.0).min(LONGEST_CALM_S);
            self.calm_since = None;
            self.uneasy_since = None;
            if lag_s > OVERLOAD_LAG_S {
                self.late_since = Some(now_s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lags of `lag` seconds every 0.5 s from `from` to `to`.
    fn feed(g: &mut Governor, from: f64, to: f64, lag: f64) -> usize {
        let mut t = from;
        while t <= to {
            g.update(t, lag);
            t += 0.5;
        }
        g.budget()
    }

    #[test]
    fn a_lag_that_stays_cuts_ten_percent_every_two_seconds_down_to_the_floor() {
        let mut g = Governor::new(226);
        assert_eq!(g.update(0.0, 0.1), 226);
        assert_eq!(feed(&mut g, 1.0, 2.5, 1.5), 226, "not yet 2 s");
        assert_eq!(g.update(3.0, 1.5), 204);
        assert_eq!(feed(&mut g, 3.5, 4.5, 1.5), 204);
        assert_eq!(g.update(5.0, 1.5), 184);
        assert_eq!(feed(&mut g, 5.5, 90.0, 3.0), 32);
    }

    #[test]
    fn a_short_spike_costs_nothing() {
        let mut g = Governor::new(226);
        for k in 0..20 {
            let t = f64::from(k) * 3.0;
            assert_eq!(feed(&mut g, t, t + 1.5, 1.4), 226);
            g.update(t + 2.0, 1.0);
        }
    }

    /// The budget after one calm update at each of `times`.
    fn calm(g: &mut Governor, times: &[f64]) -> Vec<usize> {
        times.iter().map(|&t| g.update(t, 0.1)).collect()
    }

    /// A governor of 226 cut to 184, calm from 10.0: its first raise begins at 70.0.
    fn cut_and_calm() -> Governor {
        let mut g = Governor::new(226);
        assert_eq!(feed(&mut g, 0.0, 4.0, 2.0), 184);
        assert_eq!(g.update(10.0, 0.1), 184);
        assert_eq!(g.update(69.0, 0.1), 184);
        g
    }

    #[test]
    fn a_minute_of_calm_gives_back_one_step_in_five_parts_and_a_minute_later_the_next() {
        let mut g = cut_and_calm();
        assert_eq!(
            calm(&mut g, &[70.0, 74.5, 75.0, 80.0, 85.0, 90.0, 149.5]),
            [188, 188, 192, 197, 201, 206, 206]
        );
        assert_eq!(
            calm(&mut g, &[150.0, 155.0, 160.0, 165.0, 170.0, 500.0]),
            [210, 214, 219, 223, 226, 226]
        );
    }

    #[test]
    fn a_raise_is_taken_back_after_a_second_of_delay_and_the_next_waits_twice_as_long() {
        // during its parts
        let mut g = cut_and_calm();
        assert_eq!(calm(&mut g, &[70.0, 75.0]), [188, 192]);
        assert_eq!(g.update(76.0, 0.4), 192);
        assert_eq!(g.update(76.5, 0.4), 192);
        assert_eq!(g.update(77.0, 0.4), 184);
        // the second try comes 120 s of calm later
        assert_eq!(calm(&mut g, &[80.0, 199.5, 200.0]), [184, 184, 188]);
        // also 50 s after the last part of that one
        assert_eq!(
            calm(&mut g, &[205.0, 210.0, 215.0, 220.0]),
            [192, 197, 201, 206]
        );
        assert_eq!(feed(&mut g, 270.0, 271.0, 0.4), 184);
        // the third 240 s later, then 480 s and 960 s, and never later than that
        let mut from = 280.0;
        for wait in [240.0, 480.0, 960.0, 960.0] {
            assert_eq!(
                calm(&mut g, &[from, from + wait - 0.5]),
                [184, 184],
                "{wait}"
            );
            assert_eq!(g.update(from + wait, 0.1), 188, "{wait}");
            assert_eq!(feed(&mut g, from + wait + 1.0, from + wait + 2.0, 0.4), 184);
            from += wait + 10.0;
        }
    }

    #[test]
    fn a_raise_that_held_sets_the_wait_back_to_a_minute() {
        let mut g = cut_and_calm();
        assert_eq!(g.update(70.0, 0.1), 188);
        assert_eq!(feed(&mut g, 71.0, 72.0, 0.4), 184);
        assert_eq!(calm(&mut g, &[80.0, 200.0]), [184, 188]);
        // it holds; the next raise begins at the same update, and after a take-back of that one the wait is 120 s again
        assert_eq!(
            calm(&mut g, &[205.0, 210.0, 215.0, 220.0, 280.0]),
            [192, 197, 201, 206, 210]
        );
        assert_eq!(feed(&mut g, 281.0, 282.0, 0.4), 206);
        assert_eq!(calm(&mut g, &[290.0, 409.5, 410.0]), [206, 206, 210]);
    }

    #[test]
    fn a_short_spike_during_a_raise_takes_nothing_back_and_holds_the_part() {
        let mut g = cut_and_calm();
        assert_eq!(g.update(70.0, 0.1), 188);
        assert_eq!(g.update(74.5, 0.5), 188);
        assert_eq!(g.update(75.0, 0.5), 188, "no part in the spike");
        assert_eq!(g.update(75.5, 0.1), 192);
        assert_eq!(g.update(80.5, 0.1), 197);
    }

    #[test]
    fn a_large_lag_during_a_raise_takes_it_back_first_and_cuts_two_seconds_later() {
        let mut g = cut_and_calm();
        assert_eq!(calm(&mut g, &[70.0, 75.0]), [188, 192]);
        assert_eq!(g.update(76.0, 3.0), 192);
        assert_eq!(g.update(77.0, 3.0), 184);
        assert_eq!(g.update(78.5, 3.0), 184);
        assert_eq!(g.update(79.0, 3.0), 166);
    }

    #[test]
    fn a_lag_in_between_holds_the_budget_and_restarts_the_minute() {
        let mut g = Governor::new(226);
        assert_eq!(feed(&mut g, 0.0, 2.0, 2.0), 204);
        g.update(3.0, 0.1);
        g.update(50.0, 0.5);
        assert_eq!(g.update(62.0, 0.1), 204);
        assert_eq!(g.update(121.0, 0.1), 204);
        assert_eq!(g.update(122.0, 0.1), 208);
    }

    #[test]
    fn a_small_budget_has_no_floor_above_itself() {
        let mut g = Governor::new(20);
        assert_eq!(feed(&mut g, 0.0, 10.0, 5.0), 20);
    }
}
