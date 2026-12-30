//! Whether the first word of a channel is whole (T67.69, SPEC §9.4a "Ucięty początek słowa"): a channel that begins in the middle of a transmission has
//! `L1ABC` of `HL1ABC`. The word is cut when the program could not hear its beginning ([`crate::EngineEvent::WordCut`]).

use std::collections::VecDeque;

/// A word begins after this silence, in dots (the space between two words), when the silence is the one at the beginning of the sound: before that
/// the key may have been down.
pub(crate) const CUT_GAP_DOTS: f64 = 7.0;
/// The same for a station that is so loud that the level of the sound shows its key: then nothing was sent in that silence, and it is longer than the space
/// between two letters (three dots), so the word after it is whole. It counts from [`SWING_S`] on.
const LOUD_GAP_DOTS: f64 = 3.5;
/// In the first moment of a channel its level is the swing of the filter, seconds: it says nothing of the key.
const SWING_S: f64 = 0.1;
/// A silence between two key-downs that is no space between letters (three dots) any more.
const CLEAR_GAP_DOTS: f64 = 5.0;
/// When the sound before the channel was heard too ([`FirstWord::heard_before`]): the key was down at the first sample.
const DOWN_AT_ONCE_DOTS: f64 = 1.0;
/// The key mask of the network says nothing about the first frames of its sound (its first output looks 52 feature frames ahead), seconds: there the level of the
/// sound tells of the key ([`FirstWord::level`]).
const MASK_FROM_S: f64 = 0.2;
/// After the silence of a hole the level is high whatever is sent, until the channel knows the noise again, and the mask says nothing: at most so long, seconds.
const BLIND_S: f64 = 0.8;
/// The time of a letter is at most so long after the end of its last element, seconds.
pub(crate) const LATE_S: f64 = 0.35;
/// After a hole a key-down of the mask that is shorter than this is a click of the noise, seconds: a dot is longer.
const CLICK_S: f64 = 0.025;
/// Key-downs with less between them are one, seconds.
const ONE_ELEMENT_S: f64 = 0.012;
/// The most key-downs kept: a letter has fewer, and the clicks of the noise before a station come one after another.
const RUNS_KEPT: usize = 32;
/// The dots of a hand between 6 and 80 WPM, seconds: what a letter gives outside of it is no speed.
const DOT_S: std::ops::RangeInclusive<f64> = 0.015..=0.2;

/// Follows the key of a channel until its first word is over. Times are stream times in seconds.
#[derive(Debug)]
pub(crate) struct FirstWord {
    /// When the sound of the channel begins.
    start_s: f64,
    /// The silence at the beginning that is enough, in dots.
    gap_dots: f64,
    /// The newest key-downs: from, to.
    runs: VecDeque<(f64, f64)>,
    /// The newest key-downs that the level of the sound shows.
    loud: VecDeque<(f64, f64)>,
    /// The end of the last key-down that is not kept any more (before that the beginning of the sound), and the longest silence before it.
    old_up_s: f64,
    old_rest_s: Option<f64>,
    /// A letter of the word has come, and whether the word is cut.
    word: Option<bool>,
    over: bool,
    /// The end of the last letter, when a word gap of the key ends the word too, not only the space of the decoder ([`FirstWord::after_hole`]).
    letter_s: Option<f64>,
    by_key: bool,
    /// When the mask showed the first key-down.
    mask_s: Option<f64>,
    /// The decoder read a space after that letter.
    spaced: bool,
}

impl FirstWord {
    /// The first word of a channel whose sound begins at `start_s`.
    pub(crate) fn new(start_s: f64) -> Self {
        FirstWord {
            start_s,
            gap_dots: CUT_GAP_DOTS,
            runs: VecDeque::new(),
            loud: VecDeque::new(),
            old_up_s: start_s,
            old_rest_s: None,
            word: None,
            over: false,
            letter_s: None,
            by_key: false,
            mask_s: None,
            spaced: false,
        }
    }

    /// The first word after a hole in the sound, which goes on at `start_s` (T44.43). The decoder may read the rest of a word and the next one without a
    /// space between them, or a space after the rest of a letter: the key tells where the word ends. After the silence of the hole the network
    /// may also miss some letters, and its mask the key: until the mask shows the first key-down, the level of the sound does.
    pub(crate) fn after_hole(start_s: f64) -> Self {
        FirstWord {
            by_key: true,
            ..FirstWord::new(start_s)
        }
    }

    /// The same for a channel that leaves out sound that the program heard: only a key that is down at the first sample cuts the word.
    pub(crate) fn heard_before(start_s: f64) -> Self {
        FirstWord {
            gap_dots: DOWN_AT_ONCE_DOTS,
            ..FirstWord::new(start_s)
        }
    }

    /// The first word is over: nothing more is asked for.
    pub(crate) fn is_over(&self) -> bool {
        self.over
    }

    /// No letter has come yet.
    pub(crate) fn is_fresh(&self) -> bool {
        self.word.is_none()
    }

    /// The level of the sound says that the key was down from `from_s` to `to_s`, which is also told while the key is still down. It counts as a
    /// key-down only where the key mask cannot tell: noise has such levels too. Elsewhere it says how loud the station is.
    pub(crate) fn level(&mut self, from_s: f64, to_s: f64) {
        if self.over {
            return;
        }
        match self.loud.back_mut() {
            Some(last) if from_s - last.1 < ONE_ELEMENT_S => last.1 = last.1.max(to_s),
            _ => {
                if self.loud.len() == RUNS_KEPT {
                    self.loud.pop_front();
                }
                self.loud.push_back((from_s, to_s));
            }
        }
        let to_s = to_s.min(self.start_s + MASK_FROM_S);
        if from_s < to_s && to_s > self.start_s + SWING_S {
            self.down(from_s, to_s);
        }
    }

    /// The key mask says that the key was down from `from_s` to `to_s`.
    pub(crate) fn key(&mut self, from_s: f64, to_s: f64) {
        if !self.over {
            self.mask_s.get_or_insert(from_s);
            self.down(from_s, to_s);
        }
    }

    /// The key was down from `from_s` to `to_s`.
    fn down(&mut self, from_s: f64, to_s: f64) {
        // (the element at the border of the level and the mask)
        if let Some(last) = self.runs.back_mut() {
            if from_s - last.1 < ONE_ELEMENT_S {
                last.1 = last.1.max(to_s);
                return;
            }
        }
        if self.runs.len() == RUNS_KEPT {
            if let Some((from, to)) = self.runs.pop_front() {
                let rest = from - self.old_up_s;
                self.old_rest_s = Some(self.old_rest_s.map_or(rest, |r| r.max(rest)));
                self.old_up_s = to;
            }
        }
        self.runs.push_back((from_s, to_s));
    }

    /// The letter `pattern` of the channel, sent from about `from_s` to `to_s` at a speed with dots of `dot_s` as far as the decoder knows (the key-downs of
    /// the letter know it better): whether it belongs to a word that is cut. A word that is cut stays so.
    pub(crate) fn letter(&mut self, pattern: &str, from_s: f64, to_s: f64, dot_s: f64) -> bool {
        if self.over {
            return false;
        }
        let before = self.letter_s.replace(to_s).filter(|_| self.by_key);
        if before.is_some_and(|end_s| self.gap_before(pattern, (from_s, to_s), end_s, dot_s)) {
            self.over = true;
            return false;
        }
        self.spaced = false;
        if self.by_key && self.word.is_none() && self.old_rest_s.is_none() {
            self.take_level(pattern, to_s);
        }
        if self.word != Some(true) {
            self.word = Some(!self.whole(pattern, from_s, to_s, dot_s));
        }
        self.word == Some(true)
    }

    /// Whether a word gap stands between the letter `pattern` and the one before it, which ended at about `end_s`.
    fn gap_before(
        &self,
        pattern: &str,
        (from_s, to_s): (f64, f64),
        end_s: f64,
        dot_s: f64,
    ) -> bool {
        // (without a mask, as in the classic decoder, the last key-downs are those of the beginning)
        let known = |n: &(usize, f64)| {
            self.mask_s.is_some()
                && self
                    .runs
                    .get(n.0 - 1)
                    .is_some_and(|r| r.1 >= from_s - LATE_S)
        };
        if let Some((n, dot)) = self.own_runs(pattern, to_s).filter(known) {
            let first = n - pattern.len();
            if first > 0 {
                return self.runs[first].0 - self.runs[first - 1].1 >= CLEAR_GAP_DOTS * dot;
            }
        }
        self.spaced || from_s - end_s >= CUT_GAP_DOTS * dot_s
    }

    /// The key-downs that only the level of the sound shows, before the first one of the mask, are key-downs too ([`FirstWord::after_hole`]). A level that is
    /// high from the first sample on may hide a key. When the mask shows key-downs before those of the first letter `pattern`, which ended at `to_s`, something
    /// was sent that nobody read: up to the end of that level no silence is known then, or up to [`BLIND_S`]. The same when the level falls before the
    /// first key-down of the mask: then it knows the noise, and what it showed until then may have been the key.
    fn take_level(&mut self, pattern: &str, to_s: f64) {
        let mask_s = self.mask_s.unwrap_or(f64::INFINITY);
        self.runs.retain(|r| r.1 >= mask_s);
        let upto_s = self.runs.front().map_or(f64::INFINITY, |r| r.0) - ONE_ELEMENT_S;
        let from_s = self.start_s + SWING_S;
        let high = |r: &&(f64, f64)| r.0 < from_s && r.1 > from_s;
        let high = self.loud.front().filter(high).copied();
        for r in self.loud.iter().skip(usize::from(high.is_some())).rev() {
            if r.1 > from_s && r.1 < upto_s {
                self.runs.push_front(*r);
            }
        }
        let seen_s = self.start_s + MASK_FROM_S;
        let own = self.own_runs(pattern, to_s).map(|(n, _)| n - pattern.len());
        let sent = |r: &&(f64, f64)| r.0 > seen_s && r.1 - r.0 >= CLICK_S;
        let unread = own.is_none_or(|own| self.runs.iter().take(own).any(|r| sent(&r)));
        let key_s = self.runs.iter().find(sent).map_or(f64::INFINITY, |r| r.0);
        if let Some((from, to)) = high.filter(|h| unread || h.1 < key_s) {
            self.runs.push_front((from, to.min(self.start_s + BLIND_S)));
        }
    }

    /// The key-downs of the letter: where they end in `runs`, and the length of its dot. The time of a letter is known to about an element, so the last
    /// ones up to there are tried, and those with the lengths of `pattern` are taken.
    fn own_runs(&self, pattern: &str, upto_s: f64) -> Option<(usize, f64)> {
        let n = self.runs.partition_point(|r| r.0 < upto_s);
        let fit = |end: usize| {
            let own = self.runs.range(end.checked_sub(pattern.len())?..end);
            let dot = (self.runs.get(end - 1)?.1 - own.clone().next()?.0) / morse_dots(pattern);
            let wrong: f64 = own
                .zip(pattern.bytes())
                .map(|(r, e)| ((r.1 - r.0) / dot - element_dots(e)).abs())
                .sum();
            DOT_S.contains(&dot).then_some((wrong, end, dot))
        };
        let tried = (n.saturating_sub(2)..=n).rev().filter(|&end| end > 0);
        let best = tried.filter_map(fit).min_by(|a, b| a.0.total_cmp(&b.0));
        best.map(|(_, end, dot)| (end, dot))
    }

    fn whole(&self, pattern: &str, from_s: f64, to_s: f64, dot_s: f64) -> bool {
        let up_to = self.runs.partition_point(|r| r.0 < to_s);
        let (n, dot) = self.own_runs(pattern, to_s).unwrap_or((up_to, dot_s));
        if n == 0 && self.old_rest_s.is_none() {
            // its key was not seen
            return from_s - self.start_s >= self.gap_dots * dot;
        }
        let mut up_s = self.old_up_s;
        let is_loud = |r: &(f64, f64)| self.loud.iter().any(|l| l.0 < r.1 && l.1 > r.0);
        let first_run = n.saturating_sub(pattern.len());
        let loud = n > 0 && self.runs.range(first_run..n).all(is_loud);
        let mut enough = match self.old_rest_s {
            Some(rest) if rest >= CUT_GAP_DOTS * dot => return true,
            Some(_) => CLEAR_GAP_DOTS,
            None => {
                let seen_s = up_s + SWING_S + LOUD_GAP_DOTS * dot;
                if loud && self.runs.front().is_some_and(|r| r.0 >= seen_s) {
                    return true;
                }
                self.gap_dots
            }
        };
        for &(from, to) in self.runs.iter().take(n) {
            if from - up_s >= enough * dot {
                return true;
            }
            (up_s, enough) = (up_s.max(to), CLEAR_GAP_DOTS);
        }
        false
    }

    /// A space: the first word is over when it had a letter (after a hole the key says it when the next letter comes).
    pub(crate) fn space(&mut self) {
        self.spaced = self.word.is_some();
        self.over |= self.spaced && !self.by_key;
    }
}

/// How long the dots and dashes of `pattern` are, in dots.
pub(crate) fn morse_dots(pattern: &str) -> f64 {
    pattern.bytes().map(element_dots).sum::<f64>() + pattern.len().saturating_sub(1) as f64
}

/// A dot or a dash, in dots.
fn element_dots(element: u8) -> f64 {
    if element == b'-' {
        3.0
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: f64 = 0.04;

    /// Keys `letters` from `t` on, 3 dots apart; returns when each begins and ends.
    fn keyed(w: &mut FirstWord, mut t: f64, letters: &[&str]) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for l in letters {
            let from = t;
            for e in l.bytes() {
                let long = if e == b'-' { 3.0 } else { 1.0 };
                w.key(t, t + long * DOT);
                t += (long + 1.0) * DOT;
            }
            out.push((from, t - DOT));
            t += 2.0 * DOT;
        }
        out
    }

    /// The decoder says 20 WPM (dots of 60 ms) while the station sends at 30.
    fn cut(w: &mut FirstWord, l: &str, (from, to): (f64, f64)) -> bool {
        w.letter(l, from, to + 0.02, 0.06)
    }

    #[test]
    fn a_word_that_the_beginning_of_the_sound_cuts_is_cut_to_its_end() {
        for (rest, is_cut) in [(0.0, true), (3.0, true), (6.5, true), (7.5, false)] {
            let mut w = FirstWord::new(10.0);
            let at = keyed(&mut w, 10.0 + rest * DOT, &[".-..", ".----"]);
            assert_eq!(cut(&mut w, ".-..", at[0]), is_cut, "{rest} dots");
            assert_eq!(cut(&mut w, ".----", at[1]), is_cut);
            assert!(!w.is_over());
            w.space();
            assert!(w.is_over());
            assert!(
                !cut(&mut w, "-", (at[1].1 + 0.1, at[1].1 + 0.2)),
                "the next word"
            );
        }
    }

    #[test]
    fn a_word_after_a_clear_gap_is_whole_whatever_was_before_it() {
        // the rest of a letter that nobody read, then a space between words
        let mut w = FirstWord::new(0.0);
        let rest = keyed(&mut w, 0.0, &["-"]);
        let at = keyed(&mut w, rest[0].1 + 6.0 * DOT, &["-.-"]);
        w.space(); // (no letter yet: this one ends nothing)
        assert!(!cut(&mut w, "-.-", at[0]));
        // a gap after the letter says nothing of the letter
        let mut w = FirstWord::new(0.0);
        let at = keyed(&mut w, 0.0, &["-.-"]);
        keyed(&mut w, at[0].1 + 20.0 * DOT, &["-"]);
        assert!(cut(&mut w, "-.-", at[0]));
    }

    /// T44.43: the decoder may read the rest of a word and the next one without a space between them.
    #[test]
    fn after_a_hole_a_clear_gap_ends_the_cut_word_without_a_space() {
        for by_key in [true, false] {
            let mut w = match by_key {
                true => FirstWord::after_hole(0.0),
                false => FirstWord::new(0.0),
            };
            let rest = keyed(&mut w, 0.0, &["-...", "-..-"]);
            let next = keyed(&mut w, rest[1].1 + 7.0 * DOT, &[".", ".-"]);
            assert!(cut(&mut w, "-...", rest[0]) && cut(&mut w, "-..-", rest[1]));
            assert_eq!(cut(&mut w, ".", next[0]), !by_key);
            assert_eq!(cut(&mut w, ".-", next[1]), !by_key);
            assert_eq!(w.is_over(), by_key);
        }
    }

    /// T44.43: `9A2XBA` without its first dash was read as `M A2XBA`, and `ON6XAY` after the silence of the hole as `Y`.
    #[test]
    fn after_a_hole_the_key_and_not_the_space_ends_the_cut_word() {
        for (gap, is_cut) in [(3.0, true), (7.0, false)] {
            let mut w = FirstWord::after_hole(0.0);
            let rest = keyed(&mut w, 0.0, &["--"]);
            let next = keyed(&mut w, rest[0].1 + gap * DOT, &[".-"]);
            assert!(cut(&mut w, "--", rest[0]));
            w.space();
            assert_eq!(cut(&mut w, ".-", next[0]), is_cut, "{gap} dots");
        }
        for (gap, is_cut) in [(3.0, true), (7.0, false)] {
            let mut w = FirstWord::after_hole(0.0);
            // two letters that only the level shows
            let mut t = 0.01;
            for _ in 0..8 {
                w.level(t, t + 3.0 * DOT);
                t += 4.0 * DOT;
            }
            let at = keyed(&mut w, t + (gap - 1.0) * DOT, &["-.--"]);
            assert_eq!(cut(&mut w, "-.--", at[0]), is_cut, "{gap} dots");
        }
        // the classic decoder has no mask: its space ends the word, whatever the level showed at the beginning
        let mut w = FirstWord::after_hole(0.0);
        w.level(0.0, 0.15);
        assert!(w.letter(".", 0.1, 0.16, 0.06));
        w.space();
        assert!(!w.letter("-", 0.9, 1.1, 0.06) && w.is_over());
        // the level stays high for 3 s and a letter is not read: the silence of the first 0.8 s is none
        for (at_s, unread, is_cut) in [
            (0.6, true, true),
            (0.9, true, true),
            (1.1, true, false),
            (0.6, false, false),
        ] {
            let mut w = FirstWord::after_hole(0.0);
            w.level(0.0, 3.0);
            w.key(0.0, 0.2); // (the mask begins so too)
            let letters: &[&str] = if unread { &["...", "-.--"] } else { &["-.--"] };
            let at = keyed(&mut w, at_s, letters);
            let first = at[letters.len() - 1];
            assert_eq!(cut(&mut w, "-.--", first), is_cut, "{at_s} s, {unread}");
        }
    }

    #[test]
    fn the_first_element_of_the_next_letter_is_not_taken_for_one_of_this() {
        // F of 28 WPM after 7.9 dots; the letter is told when the next one has begun
        let mut w = FirstWord::new(0.0);
        for (from, to) in [
            (0.34, 0.39),
            (0.43, 0.47),
            (0.51, 0.65),
            (0.7, 0.74),
            (0.87, 0.91),
        ] {
            w.key(from, to);
        }
        assert!(!w.letter("..-.", 0.35, 0.89, 0.06));
    }

    #[test]
    fn the_clicks_of_a_long_noise_are_forgotten_and_the_word_after_it_is_whole() {
        let mut w = FirstWord::new(0.0);
        (0..500).for_each(|i| w.key(0.3 * f64::from(i) + 0.1, 0.3 * f64::from(i) + 0.12));
        assert!(w.runs.len() <= RUNS_KEPT);
        let at = keyed(&mut w, 150.0, &[".-"]);
        assert!(!cut(&mut w, ".-", at[0]));
    }

    #[test]
    fn the_level_of_the_sound_tells_of_a_letter_before_the_key_mask_does() {
        // OZ7ABC: the O ends after 0.19 s, the Z begins 3 dots later, 7.4 dots after the beginning of the sound
        for level in [false, true] {
            let mut w = FirstWord::new(0.0);
            if level {
                (0..15).for_each(|i| w.level(0.07, 0.05 + 0.01 * f64::from(i)));
                assert_eq!(w.runs.len(), 1);
            }
            for (from, to) in [
                (0.313, 0.441),
                (0.481, 0.609),
                (0.653, 0.693),
                (0.741, 0.777),
            ] {
                w.key(from, to);
            }
            assert_eq!(w.letter("--..", 0.26, 0.92, 0.06), level);
        }
        // where the mask tells of the key the level does not count: noise has it too
        let mut w = FirstWord::new(0.0);
        w.level(-0.01, 0.08); // (nor in the swing of the filter)
        w.level(0.25, 0.3);
        assert!(w.runs.is_empty() && w.loud.len() == 2);
        w.level(0.1, 0.12);
        let at = keyed(&mut w, 0.12 + 6.0 * DOT, &[".-"]);
        assert!(!cut(&mut w, ".-", at[0]), "a clear gap after a click");
    }

    #[test]
    fn a_loud_station_needs_only_a_silence_longer_than_the_space_between_letters() {
        for (loud, rest, is_cut) in [(true, 6.1, false), (true, 5.0, true), (false, 6.1, true)] {
            let mut w = FirstWord::new(0.0);
            let at = keyed(&mut w, rest * DOT, &[".-.."]);
            if loud {
                let runs = w.runs.clone();
                runs.iter().for_each(|r| w.level(r.0, r.1));
                assert_eq!(w.runs, runs);
            }
            assert_eq!(cut(&mut w, ".-..", at[0]), is_cut, "{loud} {rest}");
        }
    }

    #[test]
    fn a_letter_whose_key_was_not_seen_goes_by_its_time() {
        assert!(FirstWord::new(5.0).letter("-", 5.1, 5.3, DOT));
        assert!(!FirstWord::new(5.0).letter("-", 5.4, 5.6, DOT));
    }

    #[test]
    fn where_the_sound_before_was_heard_only_a_key_that_is_down_cuts() {
        for (rest, is_cut) in [(0.0, true), (2.0, false)] {
            let mut w = FirstWord::heard_before(1.0);
            let at = keyed(&mut w, 1.0 + rest * DOT, &["-.-"]);
            assert_eq!(cut(&mut w, "-.-", at[0]), is_cut);
        }
    }
}
