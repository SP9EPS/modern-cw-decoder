//! Paragraphs of the transcript for the page (T18.2): where a transmission starts and what its
//! time stamp says. The rule and the clock texts are those of the desktop window
//! (`cw_engine::paragraph`); the UTC of stream time 0 is given by the page at the start of the
//! session (this crate never reads a clock).

use cw_engine::paragraph::clock_for;
use cw_lang::over::OverTracker;
use std::collections::BTreeMap;

/// The start of a paragraph, to be sent before its first letter.
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphStart {
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first letter.
    pub t_start: f64,
    /// `HH:MM:SS` UTC of the first letter, or `MM:SS` of the stream time without an anchor.
    pub clock: String,
}

/// Tells for every character whether a new paragraph starts there.
#[derive(Clone, Debug, Default)]
pub struct ParagraphTracker {
    anchor_unix_s: Option<f64>,
    /// Per channel: where its paragraph begins (letters only; pauses and RTTY line breaks).
    channels: BTreeMap<u32, OverTracker>,
}

impl ParagraphTracker {
    /// A tracker; `anchor_unix_s` is the UTC (Unix seconds) of stream time 0, if known.
    pub fn new(anchor_unix_s: Option<f64>) -> Self {
        ParagraphTracker {
            anchor_unix_s,
            channels: BTreeMap::new(),
        }
    }

    /// A decoded character of `channel` at stream time `t`. Returns the start of a paragraph when
    /// this letter begins one: the first letter of the channel, one after a pause longer than the
    /// gap, or the first after an RTTY carriage return or line feed (`line_break`, SPEC §17.4).
    /// Spaces never start a paragraph (they stay with the earlier one).
    pub fn on_char(
        &mut self,
        channel: u32,
        t: f64,
        is_space: bool,
        line_break: bool,
    ) -> Option<ParagraphStart> {
        let tracker = self.channels.entry(channel).or_default();
        if is_space {
            if line_break {
                tracker.line_break(t);
            }
            return None;
        }
        let new = tracker.advance(t, t).new_paragraph;
        new.then(|| ParagraphStart {
            channel,
            t_start: t,
            clock: clock_for(self.anchor_unix_s, t),
        })
    }

    /// A channel was closed: its next letter starts a paragraph.
    pub fn on_closed(&mut self, channel: u32) {
        self.channels.remove(&channel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_over_the_gap_or_a_new_channel_starts_a_paragraph() {
        let mut p = ParagraphTracker::new(Some(1_700_000_000.0));
        let s = p.on_char(0, 5.0, false, false).unwrap();
        assert_eq!(s.clock, "22:13:25");
        assert_eq!(p.on_char(0, 7.9, false, false), None);
        assert_eq!(
            p.on_char(0, 10.8, false, false),
            None,
            "2.9 s do not divide"
        );
        assert!(p.on_char(0, 13.9, false, false).is_some(), "3.1 s divide");
        assert!(
            p.on_char(1, 14.0, false, false).is_some(),
            "another channel"
        );
        assert_eq!(p.on_char(1, 14.5, false, false), None);
    }

    #[test]
    fn an_rtty_line_break_starts_a_paragraph_at_the_next_letter() {
        let mut p = ParagraphTracker::new(None);
        assert!(p.on_char(0, 1.0, false, false).is_some());
        assert_eq!(p.on_char(0, 1.2, false, false), None);
        // CR LF: spaces that break the line start nothing themselves
        assert_eq!(p.on_char(0, 1.4, true, true), None);
        assert_eq!(p.on_char(0, 1.6, true, true), None);
        assert!(
            p.on_char(0, 1.8, false, false).is_some(),
            "the next letter starts a line"
        );
        assert_eq!(p.on_char(0, 2.0, false, false), None);
        // a break before any letter, and a break that closing forgot, divide nothing
        assert_eq!(p.on_char(1, 1.0, true, true), None);
        assert!(p.on_char(1, 1.2, false, false).is_some());
        assert_eq!(p.on_char(1, 1.4, false, false), None);
        p.on_char(0, 2.2, true, true);
        p.on_closed(0);
        assert!(p.on_char(0, 2.4, false, false).is_some());
        assert_eq!(p.on_char(0, 2.6, false, false), None);
    }

    #[test]
    fn spaces_stay_with_the_earlier_paragraph_and_closing_starts_afresh() {
        let mut p = ParagraphTracker::new(None);
        assert!(p.on_char(0, 1.0, false, false).is_some());
        // a space inside a long break does not count as a letter
        assert_eq!(p.on_char(0, 3.0, true, false), None);
        assert_eq!(p.on_char(0, 6.0, true, false), None);
        let s = p.on_char(0, 8.0, false, false).unwrap();
        assert_eq!(s.clock, "00:08", "no anchor: stream time as mm:ss");
        p.on_closed(0);
        assert!(p.on_char(0, 8.5, false, false).is_some());
    }
}
