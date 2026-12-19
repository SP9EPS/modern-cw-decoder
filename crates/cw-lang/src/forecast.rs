//! The forecast of the end of a QSO (M50, T50.5, an experiment): "a probable end in A-B s" for a station that has shown, cycle after cycle,
//! how long it takes from the end of its exchange to the end of its closing (`TU`, `73`, `SK`).
//!
//! What is a fact and what is a supposition: the phases of the stations are the facts of the Radar ([`crate::radar`]); the forecast is
//! a supposition drawn from the earlier cycles of the SAME channel and is shown as such. A channel that has no closings of its own (an
//! ordinary caller) has no history and gets no forecast, and the link between two stations is never made from time or pitch (that is the
//! negative result of `docs/results/pomysly-odrzucone-2026-12-11.md`): the board only reads what a single channel did. Weak evidence is no
//! evidence: with too few cycles, a wide spread of them, a change of speed, or after a repeat there is no forecast.
//!
//! The target is the end of the closing transmission (not its start, not the next CQ). A forecast is never extended: it ends when the
//! closing is over, when something else is heard on the channel, or when the interval has passed. Every issue, withdrawal and outcome is
//! appended to a log (never rewritten), so a later correction cannot improve a result that was already given. The board is a function of
//! what it was fed (no clock, no randomness): the same observations give the same forecasts.
//!
//! The rule and the thresholds were written before the code (`docs/QUESTIONS.md`, "T50.5 i T50.7: pomiar bazowy, kontrakty i progi przed
//! kodem"); the measurement is in `docs/results/` (`qso_end` example). Both editions use this code (the program directly, the page through
//! the session). It is for the CW only: for RTTY there is no measurement, so no forecast.

use crate::radar::{PhaseKind, RadarPhase};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// The fewest earlier cycles of a channel a forecast needs (chosen on the development data: five gave too few forecasts).
pub const MIN_CYCLES: usize = 3;
/// The newest cycles a channel keeps.
pub const HISTORY: usize = 12;
/// The widest interquartile range of the cycles for which a forecast is made, seconds (a station that varies more says nothing).
pub const MAX_IQR_S: f64 = 6.0;
/// The change of speed (the ratio to the speed of the cycles, minus one) from which a forecast is not made or is withdrawn.
pub const TEMPO_CHANGE: f64 = 0.25;
/// The least half-width of the interval, seconds (the quartiles of a few cycles are too narrow).
pub const H_MIN_S: f64 = 1.5;
/// How many times the half of the interquartile range the half-width is at least.
pub const H_IQR_FACTOR: f64 = 1.5;
/// Seconds after the end of the interval the forecast still stands (the closing may be seen a little late).
pub const GRACE_S: f64 = 0.5;
/// A channel not seen for this long is forgotten with its history, seconds.
pub const FORGET_S: f64 = 600.0;
/// The longest log kept.
pub const LOG_MAX: usize = 400;

/// Why a forecast was withdrawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Withdrawn {
    /// A request to repeat was heard on the channel (`AGN`, `?`).
    Repeat,
    /// A CQ was heard on the channel.
    Cq,
    /// A second exchange was heard before the closing.
    SecondExchange,
    /// The speed of the channel changed.
    Tempo,
    /// The channel was closed.
    Closed,
    /// The interval passed and no closing was seen.
    Passed,
}

/// A forecast of the end of a closing, in stream time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Forecast {
    /// The channel it is for.
    pub channel: u32,
    /// The end of the exchange it counts from.
    pub anchor_s: f64,
    /// The stream time the forecast was issued.
    pub issued_s: f64,
    /// The middle (the median of the earlier cycles after the anchor).
    pub mid_s: f64,
    /// The early end of the interval.
    pub lo_s: f64,
    /// The late end of the interval.
    pub hi_s: f64,
    /// The earlier cycles it is drawn from.
    pub cycles: u32,
}

impl Forecast {
    /// What the display says at stream time `now_s`: the seconds that remain to the early and to the late end of the interval (never
    /// negative; the forecast itself is withdrawn when the late end has passed).
    pub fn remaining(&self, now_s: f64) -> (f64, f64) {
        ((self.lo_s - now_s).max(0.0), (self.hi_s - now_s).max(0.0))
    }
}

/// One entry of the log.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum LogEntry {
    /// A forecast was issued.
    Issued {
        /// The channel.
        channel: u32,
        /// When.
        at_s: f64,
        /// Middle, early end and late end.
        mid_s: f64,
        /// Early end.
        lo_s: f64,
        /// Late end.
        hi_s: f64,
    },
    /// A forecast was withdrawn.
    Withdrawn {
        /// The channel.
        channel: u32,
        /// When.
        at_s: f64,
        /// Why.
        reason: Withdrawn,
    },
    /// The closing ended while a forecast stood: how it fared.
    Outcome {
        /// The channel.
        channel: u32,
        /// The observed end of the closing.
        end_s: f64,
        /// The forecast middle.
        mid_s: f64,
        /// The end was inside the interval.
        inside: bool,
    },
}

/// What a channel has shown.
#[derive(Clone, Debug, Default)]
struct Track {
    /// The cycles: (seconds from the end of the exchange to the end of the closing, speed of the channel then).
    cycles: VecDeque<(f64, Option<f32>)>,
    /// The end of the exchange the next closing is counted from, and the speed then; `dirty`: the cycle is not to be used (something else
    /// was heard between).
    anchor: Option<(f64, Option<f32>, bool)>,
    /// The newest transmission end already read (a transmission is read once, when it is over).
    done_t: f64,
    /// The closing whose end is not yet seen (its `t_end` is moving).
    closing_open: bool,
    forecast: Option<Forecast>,
    last_seen_s: f64,
}

/// The board: the cycles of every channel and the forecasts that stand.
#[derive(Clone, Debug, Default)]
pub struct ForecastBoard {
    tracks: BTreeMap<u32, Track>,
    log: VecDeque<LogEntry>,
}

/// The quartiles of `v` (not empty): (q1, median, q3).
fn quartiles(v: &[f64]) -> (f64, f64, f64) {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let at = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    (at(0.25), at(0.5), at(0.75))
}

impl ForecastBoard {
    /// An empty board.
    pub fn new() -> Self {
        ForecastBoard::default()
    }

    /// Forgets everything (a new session, a new tuning).
    pub fn reset(&mut self) {
        self.tracks.clear();
        self.log.clear();
    }

    fn push_log(&mut self, e: LogEntry) {
        if self.log.len() == LOG_MAX {
            self.log.pop_front();
        }
        self.log.push_back(e);
    }

    /// The log, oldest first (issues, withdrawals and outcomes; append only).
    pub fn log(&self) -> impl Iterator<Item = &LogEntry> {
        self.log.iter()
    }

    /// The forecast that stands for `channel`, if any.
    pub fn forecast(&self, channel: u32) -> Option<&Forecast> {
        self.tracks.get(&channel).and_then(|t| t.forecast.as_ref())
    }

    /// The number of earlier cycles of `channel` (what a forecast would draw from).
    pub fn cycles(&self, channel: u32) -> usize {
        self.tracks.get(&channel).map_or(0, |t| t.cycles.len())
    }

    /// Withdraws the forecast of `channel` (if one stands) and logs why.
    fn withdraw(&mut self, channel: u32, at_s: f64, reason: Withdrawn) {
        let had = self
            .tracks
            .get_mut(&channel)
            .and_then(|t| t.forecast.take())
            .is_some();
        if had {
            self.push_log(LogEntry::Withdrawn {
                channel,
                at_s,
                reason,
            });
        }
    }

    /// The channel `channel` was closed at `now_s`: its forecast goes, its history stays for a while.
    pub fn on_closed(&mut self, channel: u32, now_s: f64) {
        self.withdraw(channel, now_s, Withdrawn::Closed);
        if let Some(t) = self.tracks.get_mut(&channel) {
            t.anchor = None;
            t.closing_open = false;
        }
    }

    /// One reading of a channel at stream time `now_s`: its phase (`None`: nothing sure) and speed. Call it for every channel after each
    /// tick of the Radar; the same observations give the same forecasts.
    pub fn observe(
        &mut self,
        channel: u32,
        now_s: f64,
        phase: Option<&RadarPhase>,
        wpm: Option<f32>,
    ) {
        // forget the channels long out of sight
        self.tracks
            .retain(|c, t| *c == channel || now_s - t.last_seen_s <= FORGET_S);
        let t = self.tracks.entry(channel).or_default();
        t.last_seen_s = now_s;
        // a standing forecast: the speed changed, or the interval passed with no closing
        let mut gone: Option<Withdrawn> = None;
        if let (Some(f), Some((_, w0, _))) = (t.forecast, t.anchor) {
            if tempo_changed(w0, wpm) {
                gone = Some(Withdrawn::Tempo);
            } else if now_s > f.hi_s + GRACE_S && !t.closing_open {
                gone = Some(Withdrawn::Passed);
            }
        }
        let Some(p) = phase else {
            if let Some(r) = gone {
                self.withdraw(channel, now_s, r);
            }
            return;
        };
        let mut issue: Option<Forecast> = None;
        let mut outcome: Option<LogEntry> = None;
        let mut hear: Option<Withdrawn> = None;
        match p.kind {
            PhaseKind::Closing => {
                if p.t_end > t.done_t {
                    t.closing_open = true;
                }
                if !p.ongoing && p.t_end > t.done_t {
                    // the closing is over: the cycle is read once
                    t.done_t = p.t_end;
                    t.closing_open = false;
                    if let Some((a, w, dirty)) = t.anchor.take() {
                        if !dirty && p.t_end > a {
                            if t.cycles.len() == HISTORY {
                                t.cycles.pop_front();
                            }
                            t.cycles.push_back((p.t_end - a, w));
                        }
                        if let Some(f) = t.forecast.take() {
                            outcome = Some(LogEntry::Outcome {
                                channel,
                                end_s: p.t_end,
                                mid_s: f.mid_s,
                                inside: p.t_end >= f.lo_s && p.t_end <= f.hi_s,
                            });
                        }
                    }
                    gone = None;
                }
            }
            PhaseKind::Exchange => {
                if !p.ongoing && p.t_end > t.done_t {
                    t.done_t = p.t_end;
                    // a second exchange before a closing: the cycle is broken (a repeat), the new exchange counts from now but is not used
                    let dirty = t.anchor.is_some();
                    if dirty && t.forecast.is_some() {
                        hear = Some(Withdrawn::SecondExchange);
                    }
                    t.anchor = Some((p.t_end, wpm, dirty));
                    if !dirty {
                        issue = Self::make(channel, now_s, p.t_end, wpm, &t.cycles);
                    }
                }
            }
            PhaseKind::Repeat => {
                if p.t_end > t.done_t {
                    // a repeat breaks the cycle: the anchor is not used for a cycle any more
                    if let Some(a) = t.anchor.as_mut() {
                        a.2 = true;
                    }
                    hear = Some(Withdrawn::Repeat);
                    if !p.ongoing {
                        t.done_t = p.t_end;
                    }
                }
            }
            PhaseKind::Cq => {
                if p.t_end > t.done_t {
                    t.anchor = None;
                    hear = Some(Withdrawn::Cq);
                    if !p.ongoing {
                        t.done_t = p.t_end;
                    }
                }
            }
        }
        if let Some(r) = hear.or(gone) {
            self.withdraw(channel, now_s, r);
        }
        if let Some(o) = outcome {
            self.push_log(o);
        }
        if let Some(f) = issue {
            if let Some(t) = self.tracks.get_mut(&channel) {
                t.forecast = Some(f);
            }
            self.push_log(LogEntry::Issued {
                channel,
                at_s: now_s,
                mid_s: f.mid_s,
                lo_s: f.lo_s,
                hi_s: f.hi_s,
            });
        }
    }

    /// The forecast for an exchange that ended at `anchor_s`, or `None` when the evidence is weak: too few cycles, a wide spread, another speed.
    fn make(
        channel: u32,
        now_s: f64,
        anchor_s: f64,
        wpm: Option<f32>,
        cycles: &VecDeque<(f64, Option<f32>)>,
    ) -> Option<Forecast> {
        if cycles.len() < MIN_CYCLES {
            return None;
        }
        // the speed of the channel is the speed of the cycles
        let known: Vec<f64> = cycles
            .iter()
            .filter_map(|(_, w)| w.map(f64::from))
            .collect();
        if let (Some(now), false) = (wpm, known.is_empty()) {
            let (_, med, _) = quartiles(&known);
            if med > 0.0 && (f64::from(now) / med - 1.0).abs() > TEMPO_CHANGE {
                return None;
            }
        }
        let durs: Vec<f64> = cycles.iter().map(|c| c.0).collect();
        let (q1, med, q3) = quartiles(&durs);
        if q3 - q1 > MAX_IQR_S {
            return None;
        }
        let h = H_MIN_S.max(H_IQR_FACTOR * (q3 - q1) / 2.0);
        Some(Forecast {
            channel,
            anchor_s,
            issued_s: now_s,
            mid_s: anchor_s + med,
            lo_s: anchor_s + med - h,
            hi_s: anchor_s + med + h,
            cycles: durs.len() as u32,
        })
    }
}

/// Whether the speed `now` is more than [`TEMPO_CHANGE`] from `then` (both known).
fn tempo_changed(then: Option<f32>, now: Option<f32>) -> bool {
    match (then, now) {
        (Some(a), Some(b)) if a > 0.0 => (f64::from(b) / f64::from(a) - 1.0).abs() > TEMPO_CHANGE,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radar::PhaseSource;

    fn ph(kind: PhaseKind, t_end: f64, ongoing: bool) -> RadarPhase {
        RadarPhase {
            kind,
            source: PhaseSource::Words,
            t_end,
            ongoing,
            quote: String::new(),
        }
    }

    /// One cycle: an exchange that ends at `t`, a closing that ends `d` seconds later.
    fn cycle(b: &mut ForecastBoard, ch: u32, t: f64, d: f64, wpm: Option<f32>) {
        b.observe(ch, t + 0.1, Some(&ph(PhaseKind::Exchange, t, false)), wpm);
        b.observe(
            ch,
            t + d - 0.5,
            Some(&ph(PhaseKind::Closing, t + d - 0.5, true)),
            wpm,
        );
        b.observe(
            ch,
            t + d + 1.6,
            Some(&ph(PhaseKind::Closing, t + d, false)),
            wpm,
        );
    }

    fn trained(n: usize, d: f64) -> (ForecastBoard, f64) {
        let mut b = ForecastBoard::new();
        let mut t = 10.0;
        for i in 0..n {
            cycle(&mut b, 1, t, d + 0.1 * (i % 2) as f64, Some(20.0));
            t += 20.0;
        }
        (b, t)
    }

    #[test]
    fn no_forecast_before_the_required_history_and_one_after_it() {
        let (mut b, t) = trained(MIN_CYCLES - 1, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        assert!(b.forecast(1).is_none(), "two cycles are too few");
        let (mut b, t) = trained(MIN_CYCLES, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        let f = b.forecast(1).expect("a forecast after the history");
        assert!((f.mid_s - (t + 12.0)).abs() < 0.2, "{f:?}");
        assert!(f.lo_s < f.mid_s && f.mid_s < f.hi_s);
        assert!(f.hi_s - f.lo_s >= 2.0 * H_MIN_S - 1e-9);
    }

    #[test]
    fn a_caller_with_no_closings_never_gets_a_forecast() {
        let mut b = ForecastBoard::new();
        for i in 0..8 {
            let t = 10.0 + 20.0 * f64::from(i);
            b.observe(7, t + 0.1, Some(&ph(PhaseKind::Exchange, t, false)), None);
            assert!(b.forecast(7).is_none());
        }
    }

    #[test]
    fn a_wide_spread_or_a_change_of_speed_gives_no_forecast() {
        let mut b = ForecastBoard::new();
        let mut t = 10.0;
        for d in [6.0, 20.0, 9.0, 24.0] {
            cycle(&mut b, 1, t, d, Some(20.0));
            t += 30.0;
        }
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        assert!(b.forecast(1).is_none(), "the cycles vary too much");
        let (mut b, t) = trained(4, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(30.0),
        );
        assert!(b.forecast(1).is_none(), "the speed changed by 50 %");
    }

    #[test]
    fn a_repeat_a_cq_a_second_exchange_or_a_speed_change_withdraws_it() {
        for case in 0..4 {
            let (mut b, t) = trained(4, 12.0);
            b.observe(
                1,
                t + 0.1,
                Some(&ph(PhaseKind::Exchange, t, false)),
                Some(20.0),
            );
            assert!(b.forecast(1).is_some());
            match case {
                0 => b.observe(
                    1,
                    t + 3.0,
                    Some(&ph(PhaseKind::Repeat, t + 2.8, true)),
                    Some(20.0),
                ),
                1 => b.observe(
                    1,
                    t + 3.0,
                    Some(&ph(PhaseKind::Cq, t + 2.8, true)),
                    Some(20.0),
                ),
                2 => b.observe(
                    1,
                    t + 6.0,
                    Some(&ph(PhaseKind::Exchange, t + 5.0, false)),
                    Some(20.0),
                ),
                _ => b.observe(
                    1,
                    t + 3.0,
                    Some(&ph(PhaseKind::Exchange, t, false)),
                    Some(30.0),
                ),
            }
            assert!(b.forecast(1).is_none(), "case {case}");
            assert!(
                b.log().any(|e| matches!(e, LogEntry::Withdrawn { .. })),
                "case {case}: the withdrawal is in the log"
            );
        }
    }

    #[test]
    fn a_repeat_breaks_the_cycle_so_it_is_not_learned() {
        let (mut b, t) = trained(3, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        b.observe(
            1,
            t + 3.0,
            Some(&ph(PhaseKind::Repeat, t + 2.8, false)),
            Some(20.0),
        );
        b.observe(
            1,
            t + 40.0,
            Some(&ph(PhaseKind::Closing, t + 39.0, false)),
            Some(20.0),
        );
        assert_eq!(b.cycles(1), 3, "a cycle with a repeat is not added");
    }

    #[test]
    fn the_interval_passing_withdraws_it_and_it_is_never_extended() {
        let (mut b, t) = trained(4, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        let f = *b.forecast(1).expect("forecast");
        b.observe(
            1,
            f.hi_s + 0.2,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        assert!(b.forecast(1).is_some(), "the grace has not run out");
        b.observe(
            1,
            f.hi_s + GRACE_S + 0.2,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        assert!(b.forecast(1).is_none());
        assert!(b.log().any(|e| matches!(
            e,
            LogEntry::Withdrawn {
                reason: Withdrawn::Passed,
                ..
            }
        )));
    }

    #[test]
    fn the_outcome_is_logged_once_and_the_cycle_is_learned() {
        let (mut b, t) = trained(4, 12.0);
        let before = b
            .log()
            .filter(|e| matches!(e, LogEntry::Outcome { .. }))
            .count();
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        b.observe(
            1,
            t + 11.5,
            Some(&ph(PhaseKind::Closing, t + 11.4, true)),
            Some(20.0),
        );
        assert!(
            b.forecast(1).is_some(),
            "a closing that is going on keeps the forecast"
        );
        b.observe(
            1,
            t + 13.6,
            Some(&ph(PhaseKind::Closing, t + 12.0, false)),
            Some(20.0),
        );
        let outs: Vec<LogEntry> = b
            .log()
            .filter(|e| matches!(e, LogEntry::Outcome { .. }))
            .copied()
            .collect();
        assert_eq!(outs.len(), before + 1);
        assert!(matches!(
            outs.last(),
            Some(LogEntry::Outcome { inside: true, .. })
        ));
        assert_eq!(b.cycles(1), 5);
        // the same reading again changes nothing
        b.observe(
            1,
            t + 14.0,
            Some(&ph(PhaseKind::Closing, t + 12.0, false)),
            Some(20.0),
        );
        assert_eq!(
            b.log()
                .filter(|e| matches!(e, LogEntry::Outcome { .. }))
                .count(),
            before + 1
        );
    }

    #[test]
    fn a_replay_cut_at_the_moment_of_the_forecast_gives_the_same_forecast() {
        let feed = |until: usize| {
            let mut b = ForecastBoard::new();
            let mut t = 10.0;
            let mut n = 0;
            for i in 0..6 {
                let d = 12.0 + 0.2 * (i % 3) as f64;
                let obs = [
                    (t + 0.1, ph(PhaseKind::Exchange, t, false)),
                    (t + d - 0.5, ph(PhaseKind::Closing, t + d - 0.5, true)),
                    (t + d + 1.6, ph(PhaseKind::Closing, t + d, false)),
                ];
                for (at, p) in obs {
                    if n < until {
                        b.observe(1, at, Some(&p), Some(20.0));
                    }
                    n += 1;
                }
                t += 20.0;
            }
            b
        };
        let full = feed(usize::MAX);
        let first_issue = full
            .log()
            .find_map(|e| match e {
                LogEntry::Issued {
                    at_s,
                    mid_s,
                    lo_s,
                    hi_s,
                    ..
                } => Some((*at_s, *mid_s, *lo_s, *hi_s)),
                _ => None,
            })
            .expect("an issue");
        // the observation that issued it is the first exchange after MIN_CYCLES cycles: index 3 * MIN_CYCLES
        let cut = feed(3 * MIN_CYCLES + 1);
        let again = cut
            .log()
            .find_map(|e| match e {
                LogEntry::Issued {
                    at_s,
                    mid_s,
                    lo_s,
                    hi_s,
                    ..
                } => Some((*at_s, *mid_s, *lo_s, *hi_s)),
                _ => None,
            })
            .expect("the same issue in the cut replay");
        assert_eq!(first_issue, again);
    }

    #[test]
    fn a_closed_channel_loses_its_forecast_and_a_silent_one_is_forgotten() {
        let (mut b, t) = trained(4, 12.0);
        b.observe(
            1,
            t + 0.1,
            Some(&ph(PhaseKind::Exchange, t, false)),
            Some(20.0),
        );
        b.on_closed(1, t + 1.0);
        assert!(b.forecast(1).is_none());
        b.observe(2, t + FORGET_S + 10.0, None, None);
        assert_eq!(b.cycles(1), 0, "forgotten with its history");
    }

    #[test]
    fn the_remaining_time_never_goes_below_zero() {
        let f = Forecast {
            channel: 1,
            anchor_s: 0.0,
            issued_s: 0.1,
            mid_s: 12.0,
            lo_s: 10.0,
            hi_s: 14.0,
            cycles: 3,
        };
        assert_eq!(f.remaining(4.0), (6.0, 10.0));
        assert_eq!(f.remaining(12.0), (0.0, 2.0));
        assert_eq!(f.remaining(20.0), (0.0, 0.0));
    }
}
