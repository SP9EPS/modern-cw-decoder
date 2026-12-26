//! The guard of the own CQ frequency (FUNC4.4a): has another station begun to call next to it?
//!
//! Nothing is heard during the own transmission, and the stations that answer the CQ also send close to the own frequency. What tells
//! them apart is the rhythm: a caller waits for the end of the own transmission, a station with a CQ of its own does not. So a station
//! that is already on the air at the moment the receiver opens, again and again, is no caller. Farther off than callers are, sending
//! for long is enough. The guard only says so; it sends nothing and tunes nothing.
//! Measure and limits: `docs/QUESTIONS.md`, "2026-12-23 — FUNC4.4a".

/// The values of the guard.
#[derive(Clone, Debug, PartialEq)]
pub struct GuardConfig {
    /// A station farther off than this is left alone, Hz.
    pub near_hz: f64,
    /// Up to this distance a station may be a caller, Hz.
    pub caller_hz: f64,
    /// A signal heard this soon after the end of the own transmission was on the air before it, seconds.
    pub already_s: f64,
    /// So many ends of own transmissions within [`GuardConfig::window_s`] must find the station on the air.
    pub times: usize,
    /// The time in which they count, seconds.
    pub window_s: f64,
    /// Among them only signals this close in frequency (Hz) and level (dB) are the same station: many callers lie close together.
    pub alike_hz: f64,
    /// See [`GuardConfig::alike_hz`].
    pub alike_db: f64,
    /// One more time is needed for every `1 / times_crowd` other signals that were on the air at those ends: in a pile-up many begin
    /// too early.
    pub times_crowd: f64,
    /// Beyond [`GuardConfig::caller_hz`]: seconds of sending ...
    pub long_s: f64,
    /// ... and this much more for every second all others near the own frequency sent ...
    pub long_crowd: f64,
    /// ... within this many seconds.
    pub long_window_s: f64,
}

impl Default for GuardConfig {
    fn default() -> Self {
        GuardConfig {
            near_hz: 400.0,
            caller_hz: 150.0,
            already_s: 0.2,
            times: 3,
            window_s: 120.0,
            alike_hz: 20.0,
            alike_db: 6.0,
            times_crowd: 0.5,
            long_s: 8.0,
            long_crowd: 0.05,
            long_window_s: 60.0,
        }
    }
}

/// Two signals this close are one station, Hz.
const SAME_STATION_HZ: f64 = 40.0;
/// The same frequency is warned of at most once in this time, seconds.
pub const REPEAT_S: f64 = 300.0;

/// A stretch of one signal heard between two own transmissions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardSignal {
    /// Beginning, seconds of the stream.
    pub t0: f64,
    /// End, seconds of the stream.
    pub t1: f64,
    /// Frequency, Hz.
    pub freq_hz: f64,
    /// Level, dB.
    pub level_db: f64,
}

/// Why the guard warns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// It was on the air again and again when the own transmission ended.
    OwnRhythm,
    /// It sends for long, farther off than callers are.
    SendsLong,
}

/// Somebody works next to the own frequency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuardWarning {
    /// Time, seconds of the stream.
    pub t: f64,
    /// Its frequency minus the own one, Hz.
    pub offset_hz: f64,
    /// Level of the newest signal, dB.
    pub level_db: f64,
    /// Why.
    pub sign: Sign,
}

/// Watches one own frequency.
#[derive(Clone, Debug)]
pub struct CqGuard {
    cfg: GuardConfig,
    own_hz: f64,
    /// End of the newest own transmission.
    opened_s: Option<f64>,
    heard: Vec<(HeardSignal, bool)>,
    warned: Vec<(f64, f64)>,
}

impl CqGuard {
    /// A guard of the frequency `own_hz`; a new one is made when the operator moves.
    pub fn new(cfg: GuardConfig, own_hz: f64) -> Self {
        CqGuard {
            cfg,
            own_hz,
            opened_s: None,
            heard: Vec::new(),
            warned: Vec::new(),
        }
    }

    /// The own transmission ended at `t`.
    pub fn own_end(&mut self, t: f64) {
        self.opened_s = Some(t);
    }

    /// A signal ended (or was cut by the own transmission), in order of the ends; `own_end` of the transmission before it came first.
    pub fn hear(&mut self, h: &HeardSignal) -> Option<GuardWarning> {
        let c = &self.cfg;
        let offset_hz = h.freq_hz - self.own_hz;
        let good = h.t1 > h.t0 && h.t1.is_finite() && offset_hz.abs() <= c.near_hz;
        if !good {
            return None;
        }
        let already = self
            .opened_s
            .is_some_and(|o| h.t0 >= o && h.t0 - o <= c.already_s);
        let keep = c.window_s.max(c.long_window_s);
        self.heard.retain(|x| x.0.t1 > h.t1 - keep);
        self.warned.retain(|x| x.0 > h.t1 - REPEAT_S);
        self.heard.push((*h, already));
        let alike = |x: &&(HeardSignal, bool)| {
            (x.0.freq_hz - h.freq_hz).abs() <= c.alike_hz
                && (x.0.level_db - h.level_db).abs() <= c.alike_db
        };
        let early = || {
            self.heard
                .iter()
                .filter(|x| x.1 && x.0.t1 > h.t1 - c.window_s)
        };
        let times = early().filter(alike).count();
        let others = early().count() - times;
        let enough = times as f64 >= c.times as f64 + c.times_crowd * others as f64;
        let from = h.t1 - c.long_window_s;
        let sent = |x: &(HeardSignal, bool)| (x.0.t1 - x.0.t0.max(from)).max(0.0);
        let all: f64 = self.heard.iter().map(sent).sum();
        let its: f64 = self.heard.iter().filter(alike).map(sent).sum();
        let long = its > c.long_s + c.long_crowd * (all - its);
        let sign = if already && enough {
            Sign::OwnRhythm
        } else if offset_hz.abs() >= c.caller_hz && long {
            Sign::SendsLong
        } else {
            return None;
        };
        let told = |w: &(f64, f64)| (w.1 - h.freq_hz).abs() <= 2.0 * SAME_STATION_HZ;
        if self.warned.iter().any(told) {
            return None;
        }
        self.warned.push((h.t1, h.freq_hz));
        Some(GuardWarning {
            t: h.t1,
            offset_hz,
            level_db: h.level_db,
            sign,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: f64 = 14_030_000.0;

    fn sig(t0: f64, t1: f64, offset: f64) -> HeardSignal {
        HeardSignal {
            t0,
            t1,
            freq_hz: F + offset,
            level_db: 20.0,
        }
    }

    /// Ten rounds of 5 s own CQ and 5 s of listening; `delay` = how long after our end the other is heard, for 1.5 s.
    fn rounds(delay: f64, offset: f64) -> Vec<GuardWarning> {
        let mut g = CqGuard::new(GuardConfig::default(), F);
        (0..10)
            .filter_map(|k| {
                let end = f64::from(k) * 10.0 + 5.0;
                g.own_end(end);
                g.hear(&sig(end + delay, end + delay + 1.5, offset))
            })
            .collect()
    }

    #[test]
    fn a_caller_that_waits_for_the_end_is_no_intruder() {
        assert!(rounds(0.6, 30.0).is_empty());
    }

    #[test]
    fn a_station_that_is_on_the_air_again_and_again_is_told_once() {
        let w = rounds(0.05, 30.0);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].sign, Sign::OwnRhythm);
        assert!((w[0].t - 26.55).abs() < 1e-9 && (w[0].offset_hz - 30.0).abs() < 1e-6);
        assert!((w[0].level_db - 20.0).abs() < 1e-9);
    }

    #[test]
    fn different_callers_that_begin_too_early_are_no_intruder() {
        let mut g = CqGuard::new(GuardConfig::default(), F);
        for k in 0..10 {
            let end = f64::from(k) * 10.0 + 5.0;
            g.own_end(end);
            // Every time another level at nearly the same frequency.
            let h = HeardSignal {
                level_db: 10.0 + f64::from(k % 3) * 10.0,
                ..sig(end, end + 1.5, f64::from(k % 5) * 25.0 - 50.0)
            };
            assert!(g.hear(&h).is_none());
        }
    }

    #[test]
    fn long_sending_counts_only_beyond_the_callers() {
        let one =
            |offset: f64| CqGuard::new(GuardConfig::default(), F).hear(&sig(10.0, 60.0, offset));
        assert!(one(100.0).is_none());
        assert_eq!(one(-200.0).map(|w| w.sign), Some(Sign::SendsLong));
        assert!(one(450.0).is_none());
        assert!(one(f64::NAN).is_none());
    }

    #[test]
    fn the_warning_comes_again_after_five_minutes() {
        let mut g = CqGuard::new(GuardConfig::default(), F);
        assert!(g.hear(&sig(0.0, 20.0, 200.0)).is_some());
        assert!(g.hear(&sig(30.0, 50.0, 200.0)).is_none());
        assert!(g.hear(&sig(400.0, 420.0, 200.0)).is_some());
    }
}
