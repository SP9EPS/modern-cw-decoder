//! The speed that the screens show (T67.33f, SPEC §3.1), from the letters of the network and its key mask. It is only read: no rule of
//! decoding uses it.
//!
//! A letter says how many dots long it is, the key mask how many seconds it took. A letter counts only when the last stretches of
//! key-down before it are its own dots and dashes; what noise or another station adds does not fit the letter and is left out.

use cw_core::decoder::KeyRun;
use cw_core::morse;
use std::collections::VecDeque;

/// Letters that the speed is made of.
const LETTERS: usize = 12;
/// Stretches of key-down that are remembered: the longest sign has 8, and one before it.
const RUNS: usize = 12;
/// Limits of a dot, seconds: 67 to 4.6 WPM.
const DOT_S: (f64, f64) = (0.018, 0.26);
/// Limits of a keyed dot, of a dash and of the gap between them, in dots of the letter; wide enough for a bug and a straight key.
const DOT: (f64, f64) = (0.4, 1.9);
const DASH: (f64, f64) = (1.8, 4.8);
const GAP: (f64, f64) = (0.3, 2.2);
/// The dashes of a letter are at least so many times as long as its dots (the means of both).
const DASH_TO_DOT: f64 = 1.5;
/// The least gap before a letter, in its dots: with less, one of its elements is missing or another one was added.
const BEFORE: f64 = 1.6;
/// The network writes a letter three dots after its end, the last one of a word up to seven; later than this it is not the letter.
const LATE: f64 = 9.0;
/// Another station: so many letters in a row, alike within [`ALIKE`], that differ by more than this from those before them (natural
/// logarithms of the ratio of the speeds). A big step needs fewer letters than a small one, which a hand can make too.
const STEPS: [(usize, f64); 2] = [(2, 0.35), (3, 0.25)];
const ALIKE: f64 = 0.15;
/// A letter further than this from the middle one (natural logarithm of the ratio) does not count.
const NEAR: f64 = 0.25;
/// Letters that must agree before there is a speed.
const AGREE: usize = 2;
/// After so many letters in a row that do not fit their key-downs there is no speed: what is heard is noise.
const MISSES: u32 = 3;

/// One letter that fits its key-downs.
#[derive(Clone, Copy, Debug)]
struct Letter {
    /// Its length in dots.
    dots: f64,
    /// Its length in seconds.
    seconds: f64,
}

impl Letter {
    fn dot_ln(&self) -> f64 {
        (self.seconds / self.dots).ln()
    }
}

/// Length of a dot over all of `letters`, natural logarithm.
fn mean_ln<'a>(letters: impl Iterator<Item = &'a Letter>) -> f64 {
    let (dots, seconds) = letters.fold((0.0, 0.0), |(d, s), l| (d + l.dots, s + l.seconds));
    (seconds / dots).ln()
}

/// The speed of the station from its letters and the key-downs they were made of.
#[derive(Debug, Default)]
pub struct Pace {
    runs: VecDeque<KeyRun>,
    letters: VecDeque<Letter>,
    misses: u32,
    wpm: Option<f64>,
}

impl Pace {
    /// A stretch of key-down that is over. They come in order, before the letter they belong to.
    pub fn run(&mut self, run: KeyRun) {
        if self.runs.len() == RUNS {
            self.runs.pop_front();
        }
        self.runs.push_back(run);
    }

    /// A character of the network and its time (the time base of the key-downs). `E` and `T` say nothing (one element can be a short dash
    /// as well as a long dot), and a space neither.
    pub fn letter(&mut self, token: u8, time_s: f64) {
        let Some(pattern) = morse::pattern(token).filter(|p| p.len() >= 2) else {
            return;
        };
        let Some(letter) = self.fit(pattern, time_s) else {
            self.misses = self.misses.saturating_add(1);
            return;
        };
        self.misses = 0;
        if self.letters.len() == LETTERS {
            self.letters.pop_front();
        }
        self.letters.push_back(letter);
        self.forget_the_last_station();
        self.wpm = self.speed();
    }

    /// The speed in WPM, `None` before two letters agree and while the letters do not fit what is heard.
    pub fn wpm(&self) -> Option<f64> {
        self.wpm.filter(|_| self.misses < MISSES)
    }

    /// The letter, when the last key-downs before `time_s` are those of `pattern`.
    fn fit(&self, pattern: &str, time_s: f64) -> Option<Letter> {
        let heard = self.runs.iter().take_while(|r| r.t_end <= time_s).count();
        let first = heard.checked_sub(pattern.len())?;
        let own = || self.runs.iter().take(heard).skip(first);
        let (start, end) = (own().next()?.t_start, own().next_back()?.t_end);
        let dots = morse_dots(pattern);
        let seconds = end - start;
        let dot = seconds / dots;
        let within = |x: f64, (lo, hi): (f64, f64)| (lo..=hi).contains(&x);
        let marks = own().zip(pattern.bytes()).all(|(r, e)| {
            within(
                (r.t_end - r.t_start) / dot,
                if e == b'-' { DASH } else { DOT },
            )
        });
        // the pieces of a dash that noise cut are all alike
        let mean = |element: u8| {
            let these = || own().zip(pattern.bytes()).filter(|(_, e)| *e == element);
            let sum: f64 = these().map(|(r, _)| r.t_end - r.t_start).sum();
            (these().count() > 0).then(|| sum / these().count() as f64)
        };
        let kinds = match (mean(b'-'), mean(b'.')) {
            (Some(dash), Some(dot)) => dash >= DASH_TO_DOT * dot,
            _ => true,
        };
        let gaps = own()
            .zip(own().skip(1))
            .all(|(a, b)| within((b.t_start - a.t_end) / dot, GAP));
        let alone = first
            .checked_sub(1)
            .and_then(|i| self.runs.get(i))
            .is_none_or(|r| (start - r.t_end) / dot >= BEFORE);
        let fits =
            within(dot, DOT_S) && marks && kinds && gaps && alone && time_s - end <= LATE * dot;
        fits.then_some(Letter { dots, seconds })
    }

    /// Drops the letters before the last few when these are those of another station.
    fn forget_the_last_station(&mut self) {
        for (n, step) in STEPS {
            let Some(old) = self.letters.len().checked_sub(n).filter(|o| *o > 0) else {
                continue;
            };
            let new = mean_ln(self.letters.iter().skip(old));
            let before = mean_ln(self.letters.iter().take(old));
            let alike = |l: &Letter| (l.dot_ln() - new).abs() < ALIKE;
            if (new - before).abs() > step && self.letters.iter().skip(old).all(alike) {
                self.letters.drain(..old);
            }
        }
    }

    fn speed(&self) -> Option<f64> {
        let mut all: Vec<f64> = self.letters.iter().map(Letter::dot_ln).collect();
        all.sort_by(f64::total_cmp);
        let middle = *all.get(all.len() / 2)?;
        let near = || {
            self.letters
                .iter()
                .filter(|l| (l.dot_ln() - middle).abs() < NEAR)
        };
        let n = near().count();
        (n >= AGREE && 2 * n >= all.len()).then(|| 1.2 / mean_ln(near()).exp())
    }
}

/// Length of a letter in dots: its elements and the gaps between them.
fn morse_dots(pattern: &str) -> f64 {
    let elements: usize = pattern.bytes().map(|e| if e == b'-' { 3 } else { 1 }).sum();
    (elements + pattern.len().saturating_sub(1)) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Keys `text` at `wpm` from `t` on, as the network hears it: each letter comes three dots after its end. `mark` changes the key-downs.
    fn key(p: &mut Pace, t: &mut f64, text: &str, wpm: f64, mark: impl Fn(KeyRun) -> Vec<KeyRun>) {
        let dot = morse::dit_seconds(wpm);
        for token in encode(text).unwrap() {
            if token == SPACE {
                *t += 4.0 * dot;
                p.letter(SPACE, *t);
                continue;
            }
            for e in morse::pattern(token).unwrap().bytes() {
                let len = if e == b'-' { 3.0 } else { 1.0 } * dot;
                let run = KeyRun {
                    t_start: *t,
                    t_end: *t + len,
                };
                mark(run).into_iter().for_each(|r| p.run(r));
                *t += len + dot;
            }
            *t += 2.0 * dot;
            p.letter(token, *t);
        }
    }

    fn whole(r: KeyRun) -> Vec<KeyRun> {
        vec![r]
    }

    #[test]
    fn the_speed_of_a_machine_is_exact_from_the_second_letter() {
        for wpm in [8.0, 12.0, 28.0, 45.0] {
            let (mut p, mut t) = (Pace::default(), 0.0);
            key(&mut p, &mut t, "C", wpm, whole);
            assert_eq!(p.wpm(), None, "one letter agrees with nothing");
            key(&mut p, &mut t, "Q TEST", wpm, whole);
            assert!((p.wpm().unwrap() - wpm).abs() < 1e-6, "{wpm}");
        }
    }

    #[test]
    fn e_and_t_say_nothing() {
        let (mut p, mut t) = (Pace::default(), 0.0);
        key(&mut p, &mut t, "EE TT ETE", 20.0, whole);
        assert_eq!((p.wpm(), p.misses), (None, 0));
    }

    #[test]
    fn letters_cut_by_noise_do_not_count_and_noise_takes_the_speed_away() {
        let (mut p, mut t) = (Pace::default(), 0.0);
        key(&mut p, &mut t, "CQ DL", 28.0, whole);
        // every dash has a hole: the pieces look like dots of a far faster station
        let cut = |r: KeyRun| {
            let third = (r.t_end - r.t_start) / 3.0;
            if third < 0.02 {
                return vec![r];
            }
            let part = |a: f64, b: f64| KeyRun {
                t_start: r.t_start + a * third,
                t_end: r.t_start + b * third,
            };
            vec![part(0.0, 1.0), part(2.0, 3.0)]
        };
        key(&mut p, &mut t, "KN", 28.0, cut);
        assert!((p.wpm().unwrap() - 28.0).abs() < 1e-6);
        key(&mut p, &mut t, "Y", 28.0, cut);
        assert_eq!(p.wpm(), None, "three in a row do not fit");
        key(&mut p, &mut t, "R", 28.0, whole);
        assert!((p.wpm().unwrap() - 28.0).abs() < 1e-6, "and it is back");
    }

    #[test]
    fn another_station_is_followed_after_two_letters_and_a_pause_changes_nothing() {
        let (mut p, mut t) = (Pace::default(), 0.0);
        key(&mut p, &mut t, "CQ CQ DL1ABC", 18.0, whole);
        t += 30.0;
        assert!((p.wpm().unwrap() - 18.0).abs() < 1e-6);
        key(&mut p, &mut t, "C", 36.0, whole);
        assert!(
            (p.wpm().unwrap() - 18.0).abs() < 1e-6,
            "one letter is not a station"
        );
        key(&mut p, &mut t, "Q", 36.0, whole);
        assert!((p.wpm().unwrap() - 36.0).abs() < 1e-6);
        key(&mut p, &mut t, "DL1ABC", 36.0, whole);
        // a smaller step takes three
        key(&mut p, &mut t, "UR", 27.0, whole);
        assert!((p.wpm().unwrap() - 27.0).abs() > 3.0);
        key(&mut p, &mut t, "N", 27.0, whole);
        assert!((p.wpm().unwrap() - 27.0).abs() < 1e-6);
    }

    #[test]
    fn a_letter_must_be_alone_and_in_time() {
        let run = |a: f64, b: f64| KeyRun {
            t_start: a,
            t_end: b,
        };
        let i = encode("I").unwrap()[0];
        let fit = |runs: &[KeyRun], at: f64| {
            let mut p = Pace::default();
            runs.iter().for_each(|r| p.run(*r));
            p.letter(i, at);
            p.letters.len()
        };
        let dots = [run(1.0, 1.05), run(1.1, 1.15)];
        assert_eq!(fit(&dots, 1.3), 1);
        assert_eq!(fit(&dots, 1.12), 0, "its second dot is not over yet");
        assert_eq!(fit(&dots, 1.7), 0, "far too late");
        assert_eq!(fit(&[run(0.9, 0.95), dots[0], dots[1]], 1.3), 0, "an S");
        assert_eq!(fit(&[], 1.3), 0);
    }

    #[test]
    fn the_memory_does_not_grow() {
        let (mut p, mut t) = (Pace::default(), 0.0);
        for _ in 0..50 {
            key(&mut p, &mut t, "PARIS ", 25.0, whole);
        }
        assert!(p.runs.len() <= RUNS && p.letters.len() <= LETTERS);
    }
}
