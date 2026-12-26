//! Where a transmission (an "over") and a paragraph of the text begin: the one place that owns the gap constants and the rule
//! that a pause or an RTTY line break starts a new one. The transcript of both editions, the alarms, the DX watch, the notes
//! and the exchange tracker all ask an [`OverTracker`]; none of them keeps a pause constant or a "last end" of its own.
//!
//! The tracker is fed the times of what arrives (a letter: `t_start == t_end`; a word: its first and last letter) and knows
//! nothing of channels: a user that wants one tracker per channel keeps a tracker per channel.

/// A pause longer than this (stream seconds) between two letters or words starts a new paragraph of the text, a new transmission
/// of the card and of the alarms, and the same pause ends a line of the TNC output (`cw_engine::text_sink::LINE_BREAK_PAUSE_S`
/// is this value).
pub const PARAGRAPH_GAP_S: f64 = 3.0;

/// A pause longer than this (stream seconds) between two words begins another transmission for the sender rule: the length of
/// the decoder's transmissions that the engine's zone check runs on (94 blank frames at 62.5 frames per second, `cw-decode`
/// `context.rs`; a test there keeps them equal), so the card and the zone check end an over at the same pause (L8-a7). The
/// paragraph of the text still divides at [`PARAGRAPH_GAP_S`].
pub const OVER_GAP_S: f64 = 1.5;

/// What [`OverTracker::advance`] found at one letter or word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Boundary {
    /// The first letter or word of the tracker, a pause over [`PARAGRAPH_GAP_S`] or an RTTY line break came before it: it begins a
    /// paragraph.
    pub new_paragraph: bool,
    /// A pause over [`OVER_GAP_S`] or an RTTY line break came before it (never the first): it begins another transmission.
    pub new_over: bool,
    /// The transmission begins at an RTTY line break (not by a pause): the line of the words before it ended there (T38.6b).
    pub by_line_break: bool,
    /// The paragraph begins by the pause (or because it is the first): the stricter reading some users need, since a line break
    /// does not forget the words before it.
    pub by_pause: bool,
    /// The start of the paragraph this letter or word belongs to (its own time when it begins one).
    pub paragraph_start: f64,
}

/// The over and paragraph state of one stream of letters or words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverTracker {
    /// Start of the current paragraph and the end of the last letter or word.
    span: Option<(f64, f64)>,
    /// The time of an RTTY line break (carriage return or line feed after a letter) that nothing has followed yet.
    break_at: Option<f64>,
}

impl OverTracker {
    /// An empty tracker: its first letter or word begins a paragraph.
    pub fn new() -> Self {
        Self::default()
    }

    /// An RTTY line break at stream time `t`: the next letter or word (one that starts at or after `t`) begins a paragraph and a
    /// transmission. A break before anything came is ignored (there is nothing to end).
    pub fn line_break(&mut self, t: f64) {
        if self.span.is_some() {
            self.break_at = Some(t);
        }
    }

    /// A letter or word from `t_start` to `t_end`: the boundary found before it. Times of one tracker do not go back; a word that
    /// starts before the last end is simply inside the paragraph.
    pub fn advance(&mut self, t_start: f64, t_end: f64) -> Boundary {
        let broken = self.break_at.is_some_and(|tb| t_start >= tb);
        if broken {
            self.break_at = None;
        }
        let (first, pause, over) = match self.span {
            None => (true, true, false),
            Some((_, end)) => {
                let gap = t_start - end;
                (false, gap > PARAGRAPH_GAP_S, gap > OVER_GAP_S)
            }
        };
        let new_paragraph = first || pause || broken;
        let start = match self.span {
            Some((start, _)) if !new_paragraph => start,
            _ => t_start,
        };
        self.span = Some((start, t_end));
        Boundary {
            new_paragraph,
            new_over: !first && (over || broken),
            by_line_break: broken,
            by_pause: pause,
            paragraph_start: start,
        }
    }

    /// Whether a letter or word that starts at `t_start` would begin another transmission ([`Boundary::new_over`]). The tracker does not take it.
    pub fn begins_over(&self, t_start: f64) -> bool {
        self.clone().advance(t_start, t_start).new_over
    }

    /// The start of the current paragraph, if anything came.
    pub fn paragraph_start(&self) -> Option<f64> {
        self.span.map(|(start, _)| start)
    }

    /// The end of the last letter or word, if anything came.
    pub fn last_end(&self) -> Option<f64> {
        self.span.map(|(_, end)| end)
    }

    /// Forgets everything: the next letter or word begins a paragraph (a channel closed, the text was cleared).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_item_begins_a_paragraph_but_not_another_over() {
        let mut t = OverTracker::new();
        assert_eq!(t.paragraph_start(), None);
        assert_eq!(t.last_end(), None);
        let b = t.advance(5.0, 5.4);
        assert!(b.new_paragraph && b.by_pause && !b.new_over);
        assert_eq!(b.paragraph_start, 5.0);
        assert_eq!(t.last_end(), Some(5.4));
    }

    #[test]
    fn the_over_gap_is_1_5_seconds_and_the_paragraph_gap_3_seconds_both_strict() {
        let mut t = OverTracker::new();
        t.advance(0.0, 1.0);
        let b = t.advance(2.5, 3.0);
        assert!(
            !b.new_over && !b.new_paragraph,
            "exactly 1.5 s is the same over"
        );
        let b = t.advance(4.6, 5.0);
        assert!(
            b.new_over && !b.new_paragraph,
            "1.6 s: another over, the same paragraph"
        );
        assert_eq!(b.paragraph_start, 0.0);
        let b = t.advance(8.0, 8.5);
        assert!(!b.new_paragraph, "exactly 3 s is the same paragraph");
        let b = t.advance(11.6, 12.0);
        assert!(b.new_paragraph && b.new_over && b.by_pause);
        assert_eq!(b.paragraph_start, 11.6);
        assert_eq!(t.paragraph_start(), Some(11.6));
    }

    #[test]
    fn a_line_break_begins_a_paragraph_and_an_over_at_the_next_item() {
        let mut t = OverTracker::new();
        t.line_break(1.0);
        assert!(
            !t.advance(2.0, 2.5).new_over,
            "a break before anything is ignored"
        );
        t.advance(3.0, 3.5);
        t.line_break(3.6);
        let b = t.advance(3.9, 4.2);
        assert!(b.new_paragraph && b.new_over && !b.by_pause, "{b:?}");
        assert!(b.by_line_break, "{b:?}");
        assert_eq!(b.paragraph_start, 3.9);
        let c = t.advance(4.5, 4.8);
        assert!(!c.new_paragraph && !c.by_line_break, "the break is used up");
        assert!(
            !t.advance(8.0, 8.3).by_line_break,
            "a pause is not a line break"
        );
    }

    #[test]
    fn an_item_that_started_before_the_break_does_not_use_it() {
        let mut t = OverTracker::new();
        t.advance(1.0, 1.4);
        t.line_break(2.0);
        assert!(!t.advance(1.8, 2.2).new_paragraph);
        assert!(t.advance(2.1, 2.5).new_paragraph);
    }

    #[test]
    fn a_look_at_the_next_item_says_whether_it_begins_an_over_and_changes_nothing() {
        let mut t = OverTracker::new();
        assert!(!t.begins_over(1.0), "the first item begins no other over");
        t.advance(1.0, 2.0);
        let before = t.clone();
        assert!(!t.begins_over(3.5), "exactly 1.5 s is the same over");
        assert!(t.begins_over(3.6));
        t.line_break(2.1);
        assert!(t.begins_over(2.2), "a line break");
        assert!(!t.begins_over(2.0), "an item from before the break");
        assert!(t.advance(2.2, 2.4).new_over, "the break was not used up");
        assert_ne!(t, before);
    }

    #[test]
    fn reset_forgets_the_paragraph() {
        let mut t = OverTracker::new();
        t.advance(1.0, 2.0);
        t.line_break(2.1);
        t.reset();
        assert_eq!(t, OverTracker::new());
        assert!(t.advance(2.5, 3.0).new_paragraph);
    }
}
