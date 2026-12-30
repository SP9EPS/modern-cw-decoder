//! A hole in the sound of a channel (T44.43, SPEC §9.4a "Dziura w dźwięku"): the receiver went away for a while and came back. The word that is open there is
//! cut at its end, and the first word after the hole is judged like the first word of a channel ([`FirstWord`]).

use crate::cut_start::{FirstWord, CUT_GAP_DOTS, LATE_S};
use cw_core::rng::Rng;
use std::collections::VecDeque;

/// A loss of sound up to this long is no hole, seconds: a dot takes as long. Measured (T44.43b, `docs/results/t4443b/short-table.md`): with one hole about every
/// 10 s the rule removes at least as many false entries from the list, cards, spots and logger as it takes good ones at every length from 0.04 s to 1 s, so
/// no longer limit is worth having.
pub const SHORT_HOLE_S: f64 = 0.05;
/// A hole up to this long can be one of a dense row, seconds ([`Told`]).
pub const DENSE_HOLE_S: f64 = 0.3;
/// Four short holes within this time are a dense row, seconds ([`Told`]). At that rate nearly every callsign has a hole in it, and the rule would empty the
/// list of callsigns and the logger: a receiver on a weak USB port is heard better with its holes than not at all (T44.43c).
pub const DENSE_WITHIN_S: f64 = 20.0;
/// The holes of a dense row: the newest one and so many before it.
const DENSE_BEFORE: usize = 3;
/// A silence between two key-downs that is no space between letters (three dots) any more, in dots.
const CLEAR_GAP_DOTS: f64 = 5.0;
/// The last letter from before the hole comes at most so long after the hole began, seconds.
const LAST_LETTER_S: f64 = 1.5;
/// Two holes with less sound between them are one, seconds.
const ONE_PLACE_S: f64 = 0.01;
/// Key-downs with less between them are one, seconds.
const ONE_ELEMENT_S: f64 = 0.012;
/// The most key-downs kept: those of a letter or two and of the word after it.
const DOWNS_KEPT: usize = 32;

/// Seed of the noise in a hole (`cw_core::rng`, SPEC §4), new for every hole.
const HOLE_SEED: u64 = 0x484F_4C45_5F46_494C;

/// The noise that the channels hear in the place of the silence of a hole (T44.46, SPEC §9.4a): the samples `from..to` of the engine's 8 kHz stream,
/// noise of the level that the sound had before. Without it the zeros pull the noise level of the features to the floor, and the noise after the return
/// looks like a key that is down.
#[derive(Debug)]
pub(crate) struct Fill {
    pub(crate) from: u64,
    pub(crate) to: u64,
    sigma: f64,
    rng: Rng,
}

impl Fill {
    /// Noise of standard deviation `sigma` for the samples `from..to`.
    pub(crate) fn new(from: u64, to: u64, sigma: f64) -> Self {
        Fill {
            from,
            to,
            sigma,
            rng: Rng::from_seed(HOLE_SEED),
        }
    }

    /// Adds the noise to the samples of `sound` that are in the hole; `at` is the number of the first one. One draw for each of them, in order, so the
    /// result does not depend on how the sound is cut into blocks.
    pub(crate) fn add(&mut self, at: u64, sound: &mut [f32]) {
        let skip = self.from.saturating_sub(at).min(sound.len() as u64) as usize;
        let upto = self.to.saturating_sub(at).min(sound.len() as u64) as usize;
        for x in sound.get_mut(skip..upto).unwrap_or_default() {
            *x += (self.sigma * self.rng.normal()) as f32;
        }
    }
}

/// From where to where the sound is missing, in stream time: `to_s` is where the sound goes on, after the silence that was put in the place of the missing
/// one (none: the same time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hole {
    pub(crate) from_s: f64,
    pub(crate) to_s: f64,
}

impl Hole {
    /// The time that parts the letters from before the hole and from after it: they come late, and the last one may be stamped a moment after its end.
    pub(crate) fn border_s(&self) -> f64 {
        let half_s = (self.to_s - self.from_s) / 2.0;
        self.from_s + half_s.min(LAST_LETTER_S)
    }
}

/// The holes that the engine was told of, to know when they come so often that they are left out (T44.43c).
#[derive(Debug, Default)]
pub(crate) struct Told {
    /// Where the newest ones end in stream time, and their lengths, the oldest first. Only the short ones since the last long one.
    short: VecDeque<(f64, f64)>,
}

impl Told {
    /// A hole at `from_s` with `filled_s` seconds of silence (0: nothing is known of its length, which is no short hole). Whether it is one of a dense row:
    /// it and the [`DENSE_BEFORE`] before it are each at most [`DENSE_HOLE_S`] long and end within [`DENSE_WITHIN_S`]. A longer one ends the row.
    pub(crate) fn dense(&mut self, from_s: f64, filled_s: f64) -> bool {
        let (mut end_s, mut len_s) = (from_s + filled_s, filled_s);
        // (a second one without sound in between makes the one before it longer)
        if let Some(last) = self.short.pop_back_if(|h| from_s <= h.0 + ONE_PLACE_S) {
            (end_s, len_s) = (end_s.max(last.0), len_s + last.1);
        }
        if filled_s <= 0.0 || len_s > DENSE_HOLE_S + 1e-9 {
            self.short.clear();
            return false;
        }
        self.short.push_back((end_s, len_s));
        if self.short.len() > DENSE_BEFORE + 1 {
            self.short.pop_front();
        }
        self.short.len() > DENSE_BEFORE
            && self
                .short
                .front()
                .is_some_and(|h| end_s - h.0 <= DENSE_WITHIN_S)
    }
}

/// Notes `hole` in `holes`; one that begins where the last one ends makes that one longer.
pub(crate) fn note(holes: &mut VecDeque<Hole>, hole: Hole) {
    match holes.back_mut() {
        Some(last) if hole.from_s <= last.to_s + ONE_PLACE_S => {
            last.to_s = last.to_s.max(hole.to_s);
        }
        _ => holes.push_back(hole),
    }
}

/// The holes of one channel.
#[derive(Debug, Default)]
pub(crate) struct ChannelHoles {
    /// Those that the sound has not reached yet.
    ahead: VecDeque<Hole>,
    /// The one that was reached, until the first character after it comes.
    now: Option<Now>,
    /// The newest key-downs that the level of the sound shows.
    downs: VecDeque<(f64, f64)>,
}

#[derive(Debug)]
struct Now {
    hole: Hole,
    /// The first word after it.
    after: FirstWord,
    /// The key-downs of the mask from before it.
    runs: Vec<(f64, f64)>,
}

impl ChannelHoles {
    /// The holes of a channel whose sound begins at `start_s`: `holes` are those of the engine.
    pub(crate) fn after(start_s: f64, holes: &VecDeque<Hole>) -> Self {
        ChannelHoles {
            ahead: (holes.iter())
                .filter(|h| h.to_s > start_s)
                .copied()
                .collect(),
            ..ChannelHoles::default()
        }
    }

    /// A hole was reached, and the first word after it has not come yet.
    pub(crate) fn waits(&self) -> bool {
        self.now.is_some()
    }

    /// A hole that the sound of the channel comes to.
    pub(crate) fn add(&mut self, hole: Hole) {
        match &mut self.now {
            // (the place of the one before it, now with its silence)
            Some(now) if hole.from_s <= now.hole.to_s + ONE_PLACE_S => {
                now.hole.to_s = now.hole.to_s.max(hole.to_s);
                now.after = FirstWord::after_hole(now.hole.to_s);
            }
            _ => note(&mut self.ahead, hole),
        }
    }

    /// The sound is at `t`: whether a hole begins here.
    pub(crate) fn reached(&mut self, t: f64) -> bool {
        if self.ahead.front().is_none_or(|h| t < h.from_s) {
            return false;
        }
        if let Some(hole) = self.ahead.pop_front() {
            let after = FirstWord::after_hole(hole.to_s);
            self.now = Some(Now {
                hole,
                after,
                runs: Vec::new(),
            });
        }
        true
    }

    /// The level of the sound says that the key was down from `from_s` to `to_s`, which is also told while it is still down.
    pub(crate) fn level(&mut self, from_s: f64, to_s: f64) {
        match self.downs.back_mut() {
            Some(last) if from_s - last.1 < ONE_ELEMENT_S => last.1 = last.1.max(to_s),
            _ => {
                if self.downs.len() == DOWNS_KEPT {
                    self.downs.pop_front();
                }
                self.downs.push_back((from_s, to_s));
            }
        }
        if let Some(now) = &mut self.now {
            if to_s > now.hole.to_s {
                now.after.level(from_s.max(now.hole.to_s), to_s);
            }
        }
    }

    /// The key mask says that the key was down from `from_s` to `to_s`.
    pub(crate) fn key(&mut self, from_s: f64, to_s: f64) {
        let Some(now) = &mut self.now else {
            return;
        };
        if to_s > now.hole.to_s {
            now.after.key(from_s.max(now.hole.to_s), to_s);
        } else {
            now.runs.push((from_s, to_s));
        }
    }

    /// The next character has the time `t`: its first word when it is the first one after the hole.
    pub(crate) fn passed(&mut self, t: f64) -> Option<FirstWord> {
        let now = self.now.take_if(|n| t > n.hole.border_s())?;
        Some(now.after)
    }

    /// Whether the word of a letter that ended at about `end_s`, before the hole, is still open where the sound ends; dots of `dot_s`.
    pub(crate) fn cuts(&self, end_s: f64, dot_s: f64) -> bool {
        let Some(now) = &self.now else {
            return false;
        };
        let (from_s, clear_s) = (now.hole.from_s, CLEAR_GAP_DOTS * dot_s);
        // a silence is one that neither the level nor the mask fills
        let mut downs: Vec<(f64, f64)> = (self.downs.iter().chain(&now.runs))
            .filter(|d| d.0 < from_s)
            .copied()
            .collect();
        downs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut up_s = None;
        // (a letter is told up to `LATE_S` after its end, also when the next word has begun: the key tells where the open word begins)
        let mut word_s = f64::NEG_INFINITY;
        for (from, to) in downs {
            match up_s {
                Some(up) if from - up >= clear_s => word_s = from,
                None if from - end_s >= clear_s => word_s = from,
                _ => {}
            }
            up_s = Some(up_s.map_or(to, |up: f64| up.max(to)));
        }
        match up_s.filter(|up| *up >= end_s - LATE_S) {
            Some(up) => from_s - up < clear_s && end_s > word_s + dot_s,
            None => from_s - end_s < CUT_GAP_DOTS * dot_s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: f64 = 0.05;

    fn hole(from_s: f64, to_s: f64) -> Hole {
        Hole { from_s, to_s }
    }

    #[test]
    fn the_noise_of_a_hole_is_the_same_however_the_sound_is_cut() {
        let filled = |block: usize| {
            let mut fill = Fill::new(1000, 5000, 0.1);
            let mut sound = vec![0.0f32; 6000];
            for (k, b) in sound.chunks_mut(block).enumerate() {
                fill.add((k * block) as u64, b);
            }
            sound
        };
        let whole = filled(6000);
        for block in [1, 160, 256, 4000] {
            assert_eq!(filled(block), whole, "{block}");
        }
        assert!(whole[..1000]
            .iter()
            .chain(&whole[5000..])
            .all(|x| *x == 0.0));
        let rms = (whole[1000..5000].iter().map(|x| x * x).sum::<f32>() / 4000.0).sqrt();
        assert!((rms - 0.1).abs() < 0.005, "{rms}");
    }

    #[test]
    fn four_short_holes_close_together_are_a_dense_row() {
        let dense = |at: &[(f64, f64)]| {
            let mut told = Told::default();
            at.iter().map(|h| told.dense(h.0, h.1)).collect::<Vec<_>>()
        };
        let every = |s: f64, n: usize| (1..=n).map(|k| (s * k as f64, 0.06)).collect::<Vec<_>>();
        assert_eq!(
            dense(&every(3.3, 6)),
            [false, false, false, true, true, true]
        );
        assert_eq!(dense(&every(10.0, 6)), [false; 6]);
        // a long one cuts, and the short ones are counted anew; so does one of unknown length
        for long_s in [3.0, 0.0] {
            let mut at = every(3.3, 3);
            at.push((13.2, long_s));
            at.extend((5..9).map(|k| (3.3 * f64::from(k), 0.06)));
            assert_eq!(
                dense(&at),
                [false, false, false, false, false, false, false, true],
                "{long_s}"
            );
        }
        // two without sound in between are one, and too long together
        let at = [(3.0, 0.06), (6.0, 0.06), (9.0, 0.2), (9.2, 0.2)];
        assert_eq!(dense(&at), [false; 4]);
    }

    #[test]
    fn holes_at_one_place_are_one_and_a_later_channel_gets_those_it_hears() {
        let mut all = VecDeque::new();
        note(&mut all, hole(10.0, 10.0)); // the receiver goes away
        note(&mut all, hole(10.0, 13.0)); // and comes back
        note(&mut all, hole(20.0, 20.5));
        assert_eq!(all, [hole(10.0, 13.0), hole(20.0, 20.5)]);
        assert_eq!(ChannelHoles::after(9.0, &all).ahead.len(), 2);
        assert_eq!(ChannelHoles::after(12.0, &all).ahead.len(), 2);
        assert_eq!(ChannelHoles::after(13.5, &all).ahead.len(), 1);
    }

    /// A key-down of a dash that ended `dots` before the hole at 10 s, with the letter read at its end; then the hole.
    fn before(dots: f64, by_level: bool) -> ChannelHoles {
        let mut h = ChannelHoles::default();
        h.add(hole(10.0, 13.0));
        let up = 10.0 - dots * DOT;
        if by_level {
            h.level(up - 3.0 * DOT, up);
        }
        assert!(!h.reached(9.99) && !h.waits());
        assert!(h.reached(10.0) && h.waits() && !h.reached(10.01));
        if !by_level {
            h.key(up - 3.0 * DOT, up); // (the mask comes late)
        }
        h
    }

    #[test]
    fn a_word_is_open_at_the_hole_until_a_clear_gap_has_passed() {
        for by_level in [true, false] {
            for (dots, open) in [(0.0, true), (3.0, true), (4.5, true), (5.5, false)] {
                let h = before(dots, by_level);
                let end_s = 10.0 - dots * DOT + 0.02;
                assert_eq!(h.cuts(end_s, DOT), open, "{dots} dots, level {by_level}");
            }
            // a letter two words before: the key-down of another word stands between it and the hole
            let mut h = before(0.0, by_level);
            assert!(!h.cuts(9.4, DOT), "level {by_level}");
            assert!(h.cuts(9.75, DOT), "the letter before it, level {by_level}");
            // what comes from after the hole is not of that word
            assert!(h.passed(11.0).is_none());
            assert!(h.passed(13.2).is_some_and(|w| w.is_fresh()) && !h.waits());
            assert!(!h.cuts(9.99, DOT), "it is over");
        }
        // a letter that is told late, when the next word has begun: only the second one is cut
        let mut h = ChannelHoles::default();
        h.add(hole(10.0, 13.0));
        h.level(9.3, 9.45);
        h.level(9.8, 9.95);
        assert!(h.reached(10.0));
        assert!(!h.cuts(9.8, DOT) && h.cuts(10.2, DOT));
        // no key-down is known: the time of the letter alone
        let mut h = ChannelHoles::default();
        h.add(hole(10.0, 10.0));
        assert!(h.reached(10.0) && h.cuts(9.7, DOT) && !h.cuts(9.6, DOT));
    }

    #[test]
    fn the_first_word_after_the_hole_is_judged_by_the_key_after_it() {
        for (rest, is_cut) in [(1.0, true), (8.0, false)] {
            let mut h = before(0.0, true);
            // (the silence of the receiver that comes back is told a moment after the hole)
            h.add(hole(13.0, 13.5));
            let at = 13.5 + rest * DOT;
            h.key(at, at + 3.0 * DOT);
            let mut first = h.passed(at + 3.0 * DOT).unwrap();
            let cut = first.letter("-", at, at + 3.0 * DOT, DOT);
            assert_eq!(cut, is_cut, "{rest} dots");
        }
    }
}
