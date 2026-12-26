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
/// Seconds of calm before the budget grows by one step.
pub const CALM_FOR_S: f64 = 60.0;

/// The overload governor: it gives the number of decoders from the delay of the work, fed with `(now_s, lag_s)`. It reads no
/// clock.
///
/// A lag that stays above [`OVERLOAD_LAG_S`] for [`CUT_EVERY_S`] s cuts [`CUT_PERCENT`] %, and again every [`CUT_EVERY_S`] s
/// while it lasts, down to [`FLOOR_TRACKS`]. (A shorter spike is left alone: at the start all tracks open at once and decode
/// the seconds before them, which delays the work by a second or so and would cost decoders for minutes.) After [`CALM_FOR_S`] s with the lag below [`CALM_LAG_S`] the budget grows by [`CUT_PERCENT`] % of the
/// configured budget, and the minute starts again: the way back is slow on purpose, so that a budget that was too large is not
/// taken back in one jump. A lag between the two limits holds the budget and restarts the minute.
#[derive(Clone, Debug)]
pub struct Governor {
    max: usize,
    budget: usize,
    /// Since when the lag is too large, or the time of the last cut.
    late_since: Option<f64>,
    calm_since: Option<f64>,
}

impl Governor {
    /// A governor with the configured budget `max`.
    pub fn new(max: usize) -> Governor {
        Governor {
            max,
            budget: max,
            late_since: None,
            calm_since: None,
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
        if lag_s > OVERLOAD_LAG_S {
            self.calm_since = None;
            let since = *self.late_since.get_or_insert(now_s);
            if now_s - since >= CUT_EVERY_S {
                let cut = (self.budget * CUT_PERCENT / 100).max(1);
                let floor = FLOOR_TRACKS.min(self.max);
                self.budget = self.budget.saturating_sub(cut).max(floor);
                self.late_since = Some(now_s);
            }
        } else if lag_s < CALM_LAG_S && self.budget < self.max {
            match self.calm_since {
                None => self.calm_since = Some(now_s),
                Some(t) if now_s - t >= CALM_FOR_S => {
                    let up = (self.max * CUT_PERCENT / 100).max(1);
                    self.budget = (self.budget + up).min(self.max);
                    self.calm_since = Some(now_s);
                }
                Some(_) => {}
            }
        } else {
            self.calm_since = None;
        }
        self.budget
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

    #[test]
    fn a_minute_of_calm_gives_back_one_step_at_a_time() {
        let mut g = Governor::new(226);
        assert_eq!(feed(&mut g, 0.0, 4.0, 2.0), 184);
        assert_eq!(g.update(10.0, 0.1), 184);
        assert_eq!(g.update(69.0, 0.1), 184);
        assert_eq!(g.update(70.0, 0.1), 206);
        assert_eq!(g.update(129.0, 0.1), 206, "the minute starts again");
        assert_eq!(g.update(130.0, 0.1), 226);
        assert_eq!(g.update(500.0, 0.1), 226);
    }

    #[test]
    fn a_lag_in_between_holds_the_budget_and_restarts_the_minute() {
        let mut g = Governor::new(226);
        assert_eq!(feed(&mut g, 0.0, 2.0, 2.0), 204);
        g.update(3.0, 0.1);
        g.update(50.0, 0.5);
        assert_eq!(g.update(62.0, 0.1), 204);
        assert_eq!(g.update(121.0, 0.1), 204);
        assert_eq!(g.update(122.0, 0.1), 226);
    }

    #[test]
    fn a_small_budget_has_no_floor_above_itself() {
        let mut g = Governor::new(20);
        assert_eq!(feed(&mut g, 0.0, 10.0, 5.0), 20);
    }
}
