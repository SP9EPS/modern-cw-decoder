//! Which second readings of a live channel still come in time (SPEC §35, "Spóźniony odczyt"; T67.33e). A slow computer or phone may need longer for a
//! reading than the station for a part. A reading that would come too late is left out, and the first reading stays: nothing waits for it.

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// A reading that has taken longer (s) shows a machine on which the next stretch would come too late for a word that waits (T67.79): none waits then.
const SLOW_S: f64 = 1.0;

/// The clock of a channel (s): that of the machine where the readings are made on threads, because a file may run faster than on the air; that of the
/// sound where another worker makes them, because there the sound waits for nothing.
#[derive(Debug)]
enum Clock {
    Machine(Instant),
    Sound,
}

#[derive(Debug, Default)]
struct Times {
    /// How far the sound is.
    sound_s: f64,
    /// Until when the text of the newest stretch may come.
    newest_s: f64,
    /// How long the last reading took, with its wait; one that was left out took at least that long.
    took_s: f64,
}

/// What the readings of one channel know about the time.
#[derive(Debug)]
pub(crate) struct Pace {
    clock: Clock,
    times: Mutex<Times>,
}

impl Pace {
    /// `threads`: the readings are made on threads of their own.
    pub fn new(threads: bool) -> Pace {
        Pace {
            clock: match threads {
                true => Clock::Machine(Instant::now()),
                false => Clock::Sound,
            },
            times: Mutex::default(),
        }
    }

    /// The sound of the channel has come so far (s).
    pub fn sound(&self, now_s: f64) {
        self.with(|t| t.sound_s = now_s);
    }

    /// Now, on the clock of the channel.
    pub fn now_s(&self) -> f64 {
        match self.clock {
            Clock::Machine(start) => start.elapsed().as_secs_f64(),
            Clock::Sound => self.with(|t| t.sound_s),
        }
    }

    /// Another stretch is over; its text may come in the next `left_s`. Returns until when that is.
    pub fn stretch(&self, left_s: f64) -> f64 {
        let due_s = self.now_s() + left_s;
        self.with(|t| t.newest_s = due_s);
        due_s
    }

    /// Whether the time of a text that may come until `due_s` is over.
    pub fn is_over(&self, due_s: f64) -> bool {
        self.now_s() >= due_s
    }

    /// Whether a reading for that text is worth to begin: it will be there in time when it takes as long as the last one. The newest stretch is tried in
    /// any case. Without this rule a slow machine would begin every reading too late and end none.
    pub fn is_worth(&self, due_s: f64) -> bool {
        self.is_worth_by(due_s, due_s)
    }

    /// [`Pace::is_worth`] for a text that has to come until `by_s` already, earlier than its stretch alone asks (`due_s`), which tells whether it is the
    /// newest one.
    pub fn is_worth_by(&self, due_s: f64, by_s: f64) -> bool {
        let left_s = by_s - self.now_s();
        left_s > 0.0 && self.with(|t| due_s >= t.newest_s || left_s >= t.took_s)
    }

    /// Whether the last reading took so long that no word should wait for the next stretch ([`SLOW_S`]).
    pub fn is_slow(&self) -> bool {
        self.with(|t| t.took_s > SLOW_S)
    }

    /// A reading that began at `from_s` is over, or was `left` out.
    pub fn took(&self, from_s: f64, left: bool) {
        let took_s = self.now_s() - from_s;
        self.with(|t| t.took_s = if left { t.took_s.max(took_s) } else { took_s });
    }

    fn with<T>(&self, f: impl FnOnce(&mut Times) -> T) -> T {
        f(&mut self.times.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_begins_only_when_it_can_come_in_time_or_is_the_newest() {
        let pace = Pace::new(false);
        pace.sound(10.0);
        let first = pace.stretch(6.0);
        assert!(pace.is_worth(first) && !pace.is_over(first));
        pace.sound(13.0);
        let second = pace.stretch(6.0);
        // nobody knows yet how long a reading takes
        assert!(pace.is_worth(first) && pace.is_worth(second));
        pace.took(9.0, false);
        // it takes four seconds: the first one has three left, and the newest is tried
        assert!(!pace.is_worth(first) && pace.is_worth(second));
        pace.sound(17.0);
        assert!(pace.is_over(first) && !pace.is_worth(first));
        assert!(pace.is_worth(second), "the newest");
        pace.stretch(6.0);
        assert!(!pace.is_worth(second) && !pace.is_over(second));
        // one that was left out after a second says only that it takes longer than that; one that came in time tells it
        pace.took(16.0, true);
        assert!(!pace.is_worth(second));
        pace.took(16.0, false);
        assert!(pace.is_worth(second));
    }

    #[test]
    fn a_text_that_is_due_early_needs_the_time_until_then_and_a_slow_reading_is_told() {
        let pace = Pace::new(false);
        pace.sound(10.0);
        let (first, newest) = (pace.stretch(6.0), pace.stretch(8.0));
        assert!(!pace.is_slow());
        // due 4 s early, before now
        assert!(pace.is_worth(newest) && !pace.is_worth_by(newest, 9.0));
        pace.took(7.0, false);
        assert!(pace.is_slow(), "3 s");
        // the newest stretch is told by the time without the word: it is tried although less than 3 s are left
        assert!(pace.is_worth_by(newest, 11.0) && !pace.is_worth_by(first, 11.0));
        pace.took(9.5, false);
        assert!(!pace.is_slow(), "0.5 s");
    }

    #[test]
    fn on_threads_the_clock_of_the_machine_counts() {
        let pace = Pace::new(true);
        // a file that runs faster than on the air
        pace.sound(1000.0);
        let due_s = pace.stretch(60.0);
        pace.sound(2000.0);
        assert!(pace.now_s() < 60.0 && pace.is_worth(due_s));
        assert!(pace.is_over(pace.stretch(0.0)));
    }
}
