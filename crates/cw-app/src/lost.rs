//! The sound that an SDR lost, as the strips say it (T44.45 h): how long it was, and whether holes come so often that callsigns are missing.

use std::collections::VecDeque;

use crate::strings::{fill, s as txt};

/// This many holes within [`WINDOW_S`] say that the receiver loses sound.
const HOLES: usize = 5;
/// The seconds of the stream in which the holes count.
const WINDOW_S: f64 = 60.0;

/// Watches the count of losses of a receiver. Losses within one second of the stream are one hole, so one stall is not many.
#[derive(Debug, Default)]
pub(crate) struct LostWatch {
    seen: u64,
    /// The seconds of the stream that had a hole, the oldest first.
    holes: VecDeque<f64>,
}

impl LostWatch {
    /// The counter of losses (overflows of the driver and of the ring) as it stands at the second `now_s` of the stream. True while at least
    /// [`HOLES`] holes came in the last [`WINDOW_S`]; with fewer, it goes false [`WINDOW_S`] after the last one.
    pub(crate) fn look(&mut self, count: u64, now_s: f64) -> bool {
        // another receiver or a new start counts from zero
        if count < self.seen || self.holes.back().is_some_and(|t| now_s < *t) {
            (self.seen, self.holes) = (0, VecDeque::new());
        }
        let second = now_s.floor();
        if count > self.seen && self.holes.back() != Some(&second) {
            self.holes.push_back(second);
        }
        self.seen = count;
        // the sentence stays until the last hole is WINDOW_S old, so what made it stays with it
        if self.holes.back().is_some_and(|t| now_s - *t >= WINDOW_S) {
            self.holes.clear();
        }
        let mut dense = false;
        for i in HOLES - 1..self.holes.len() {
            dense |= self.holes[i] - self.holes[i + 1 - HOLES] < WINDOW_S;
        }
        // what can no longer be one of HOLES within the window goes
        while self.holes.len() > HOLES * 4 {
            self.holes.pop_front();
        }
        dense
    }
}

/// "lost sound: 5.2 s": `frames` at `rate` frames a second. Under 10 s with one decimal and at least 0.1, under 120 s whole seconds, from there
/// minutes. `comma` is the decimal mark of the language.
pub(crate) fn lost_text(frames: u64, rate: u32, comma: bool) -> String {
    let s = frames as f64 / f64::from(rate.max(1));
    if s < 9.95 {
        let value = format!("{:.1}", s.max(0.1));
        let value = if comma {
            value.replace('.', ",")
        } else {
            value
        };
        fill(txt().sdr_lost, &[&value])
    } else if s < 119.5 {
        fill(txt().sdr_lost, &[&format!("{s:.0}")])
    } else {
        fill(txt().sdr_lost_min, &[&format!("{:.0}", s / 60.0)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{with_lang, Lang};

    #[test]
    fn lost_sound_is_said_in_seconds_and_minutes() {
        let text = |frames| lost_text(frames, 96_000, false);
        with_lang(Lang::En, || {
            assert_eq!(text(1), "lost sound: 0.1 s");
            assert_eq!(text(501_120), "lost sound: 5.2 s");
            assert_eq!(text(96_000 * 10), "lost sound: 10 s");
            assert_eq!(text(96_000 * 119), "lost sound: 119 s");
            assert_eq!(text(96_000 * 180), "lost sound: 3 min");
        });
        with_lang(Lang::Pl, || {
            assert_eq!(lost_text(501_120, 96_000, true), "utracony dźwięk: 5,2 s");
        });
    }

    #[test]
    fn five_holes_within_a_minute_say_that_sound_is_lost_and_one_stall_does_not() {
        let mut w = LostWatch::default();
        // one stall: many drops within a second
        assert!(!w.look(3, 10.1));
        assert!(!w.look(40, 10.6));
        for (i, t) in [20.0, 30.0, 40.0].into_iter().enumerate() {
            assert!(!w.look(41 + i as u64, t), "{t}");
        }
        assert!(w.look(44, 50.0), "the fifth");
        assert!(w.look(44, 109.9), "until 60 s after the last one");
        assert!(!w.look(44, 110.0));
        // too far apart
        let mut w = LostWatch::default();
        assert!((1..12).all(|i| !w.look(i, 16.0 * i as f64)));
        // a new start counts from zero
        let mut w = LostWatch::default();
        for i in 1..=5 {
            w.look(i, 2.0 * i as f64);
        }
        assert!(!w.look(0, 0.5));
    }
}
