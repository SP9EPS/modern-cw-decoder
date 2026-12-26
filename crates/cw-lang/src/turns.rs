//! The times in which the dial of the radio was turned fast (T39.36): what was read then is of no known station, for the band went by under the
//! channels. The text keeps it; the callsigns, the exchange cards and the rows of the Radar do not read it.

use std::collections::VecDeque;

/// The tones that moved further than this between two readings of the dial moved fast, Hz: a track does not follow its signal further by itself
/// (`match_hz` of the detector). Readings come each 250 ms, so this is 80 Hz a second.
pub const FAST_TURN_HZ: f64 = 20.0;
/// How long before a reading of the dial the sound of that turn may have begun, s: the reading can be half a second late, and the way it tells of can
/// be that of two readings.
pub const FAST_BEFORE_S: f64 = 1.0;
/// How long after a reading of the dial the sound of that turn may go on, s: the sound card and the filters of an SDR can delay it so.
pub const FAST_AFTER_S: f64 = 1.2;
/// How long after that a word may still have lost its first letters, s: a channel takes the length of a letter to follow its signal again.
const CUT_AFTER_S: f64 = 0.8;
/// A slow reading so soon after a fast one is the end of the same turn, s.
const TAIL_S: f64 = 0.5;
/// A callsign read not longer than this before a fast turn may have been one that was called: the report that would show it was not heard, s.
const CALLED_BEFORE_S: f64 = 3.0;
/// The spans kept: the letters come a few seconds after their sound.
const SPANS_KEPT: usize = 8;
/// The same for a text, which is drawn again for as long as it is on the screen.
const TEXT_SPANS_KEPT: usize = 256;

/// The spans of stream time in which the dial was turned fast.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FastTurns {
    spans: VecDeque<(f64, f64)>,
    /// The newest reading of a fast turn, s.
    fast_s: Option<f64>,
    /// The spans of a long text ([`TextTurns`]).
    of_text: bool,
}

impl FastTurns {
    /// No turn is known.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Whether tones that moved by `delta_hz` at once moved fast.
    pub fn is_fast(delta_hz: f64) -> bool {
        delta_hz.abs() > FAST_TURN_HZ
    }

    /// The dial moved the tones by `delta_hz`, read at the stream time `at_s`. `true`: that is a fast turn, or the slow end of one; a slow turn
    /// changes nothing.
    pub fn note(&mut self, delta_hz: f64, at_s: f64) -> bool {
        if !at_s.is_finite() {
            return false;
        }
        if Self::is_fast(delta_hz) {
            self.fast_s = Some(at_s);
        } else if self.fast_s.is_none_or(|t| at_s - t > TAIL_S) {
            return false;
        }
        let (from, to) = (at_s - FAST_BEFORE_S, at_s + FAST_AFTER_S + CUT_AFTER_S);
        match self.spans.back_mut() {
            Some(last) if (last.0..=last.1).contains(&from) => last.1 = last.1.max(to),
            _ => {
                let kept = if self.of_text {
                    TEXT_SPANS_KEPT
                } else {
                    SPANS_KEPT
                };
                if self.spans.len() == kept {
                    self.spans.pop_front();
                }
                self.spans.push_back((from, to));
            }
        }
        true
    }

    /// Whether a fast turn began so soon after `at_s` that what was sent next is not known.
    pub fn cuts(&self, at_s: f64) -> bool {
        let mut from = self.spans.iter().map(|s| s.0);
        from.any(|t| (0.0..=CALLED_BEFORE_S).contains(&(t - at_s)))
    }

    /// Whether a word whose letters were heard from `from_s` to `to_s` was read, at least in part, while the dial was turned fast.
    pub fn hides(&self, from_s: f64, to_s: f64) -> bool {
        self.spans.iter().any(|s| from_s <= s.1 && to_s >= s.0)
    }
}

/// The turns for the look of a text that stays on the screen: many more spans are kept.
#[derive(Clone, Debug, PartialEq)]
pub struct TextTurns(FastTurns);

impl Default for TextTurns {
    fn default() -> Self {
        TextTurns(FastTurns {
            of_text: true,
            ..FastTurns::default()
        })
    }
}

impl std::ops::Deref for TextTurns {
    type Target = FastTurns;
    fn deref(&self) -> &FastTurns {
        &self.0
    }
}

impl std::ops::DerefMut for TextTurns {
    fn deref_mut(&mut self) -> &mut FastTurns {
        &mut self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fast_turn_hides_the_words_around_it() {
        let mut t = FastTurns::default();
        t.note(20.0, 10.0);
        t.note(f64::NAN, 10.0);
        assert!(!t.hides(0.0, 100.0));
        // three readings of one turn are one span, and its slow end belongs to it
        for (hz, at) in [(-50.0, 10.0), (-50.0, 10.25), (-9.0, 10.5)] {
            assert!(t.note(hz, at));
        }
        assert!(!t.note(-9.0, 10.8));
        assert_eq!(t.spans.len(), 1);
        for (at, cut) in [(5.9, false), (6.1, true), (9.0, true), (9.1, false)] {
            assert_eq!(t.cuts(at), cut, "{at}");
        }
        for (from, to, hidden) in [
            (8.0, 8.9, false),
            (8.5, 9.1, true),
            (10.0, 10.2, true),
            (12.4, 13.5, true),
            (12.6, 13.5, false),
        ] {
            assert_eq!(t.hides(from, to), hidden, "{from} {to}");
        }
        // the number of spans is bounded, the newest stay
        (2..30).for_each(|k| assert!(t.note(99.0, 10.0 * f64::from(k))));
        let mut text = TextTurns::default();
        assert!(text.is_empty());
        (2..30).for_each(|k| assert!(text.note(99.0, 10.0 * f64::from(k))));
        assert!(text.hides(20.0, 20.1) && text.hides(290.0, 290.1));
        assert!(t.spans.len() == SPANS_KEPT && t.hides(290.0, 290.1) && !t.hides(20.0, 20.1));
    }
}
