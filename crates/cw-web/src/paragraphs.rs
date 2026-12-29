//! Paragraphs of the transcript for the page (T18.2): where a transmission starts and what its
//! time stamp says. The rule and the clock texts are those of the desktop window
//! (`cw_engine::paragraph`); the UTC of stream time 0 is given by the page at the start of the
//! session (this crate never reads a clock).

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_engine::paragraph::clock_for;
use cw_engine::utc::StreamClock;
use cw_lang::lines::TurnTracker;
use cw_lang::over::RowTracker;
use cw_lang::wf_letters::Stamp;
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
    clock: Option<StreamClock>,
    /// The last letter of each channel, stream seconds.
    last: BTreeMap<u32, f64>,
    /// How the decoder of the session stamps its letters; `None`: RTTY.
    stamp: Option<Stamp>,
    /// Per channel: where its paragraph begins (letters only; pauses and RTTY line breaks).
    channels: BTreeMap<u32, RowTracker>,
    /// Per channel: where another station begins to send (T67.45, CW only).
    turns: BTreeMap<u32, TurnTracker>,
}

impl ParagraphTracker {
    /// A tracker; `clock` is the clock of the stream, if known, `stamp` how the decoder stamps its letters
    /// (`None`: RTTY).
    pub fn new(clock: Option<StreamClock>, stamp: Option<Stamp>) -> Self {
        ParagraphTracker {
            clock,
            last: BTreeMap::new(),
            stamp,
            channels: BTreeMap::new(),
            turns: BTreeMap::new(),
        }
    }

    /// The clock of the stream knows more now: the receiver came back after an outage. The text of before does not go on after it (T44.41).
    pub fn set_clock(&mut self, clock: Option<StreamClock>) {
        self.clock = clock;
    }

    /// A decoded character of `channel`. Returns the start of a paragraph when
    /// this letter begins one: the first letter of the channel, one after a pause longer than the
    /// gap (longer at slow keying, `cw_lang::over::RowTracker`), or the first after an RTTY carriage return or line feed (`line_break`, SPEC §17.4).
    /// Spaces never start a paragraph (they stay with the earlier one).
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) -> Option<ParagraphStart> {
        let stamp = self.stamp;
        let rows = (self.channels.entry(channel)).or_insert_with(|| RowTracker::new(stamp));
        let t = ch.time_s;
        let begins = rows.on_char(ch);
        if ch.token == SPACE {
            return None;
        }
        let clock = self.clock.as_ref();
        let broke = (self.last.insert(channel, t))
            .is_some_and(|last| clock.is_some_and(|c| c.breaks(last, t)));
        (begins || broke).then(|| ParagraphStart {
            channel,
            t_start: t,
            clock: clock_for(clock, t),
        })
    }

    /// The same character for the picture of a contest text (T67.45): the time of the first letter of a word that another station began. It moves no
    /// paragraph.
    pub fn turn(&mut self, channel: u32, ch: &DecodedChar) -> Option<f64> {
        let stamp = self.stamp?;
        let turns = (self.turns.entry(channel)).or_insert_with(|| TurnTracker::new(stamp));
        turns.on_char(ch)
    }

    /// A channel was closed: its next letter starts a paragraph.
    pub fn on_closed(&mut self, channel: u32) {
        self.turns.remove(&channel);
        self.channels.remove(&channel);
        self.last.remove(&channel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn letter(t: f64) -> DecodedChar {
        DecodedChar::new(encode("E").unwrap()[0], t, 1.0)
    }
    fn space(t: f64) -> DecodedChar {
        DecodedChar::new(SPACE, t, 1.0)
    }
    /// The starts of the paragraphs of `text` typed as a station keys it with dots of `dot_s`: a letter comes three dots after its end, a word
    /// gap is `gap` dots.
    fn typed(
        p: &mut ParagraphTracker,
        t0: f64,
        text: &str,
        dot_s: f64,
        gap: f64,
    ) -> Vec<(f64, String)> {
        let mut t = t0;
        let mut out: Vec<(f64, String)> = Vec::new();
        for token in encode(text).unwrap() {
            if token == SPACE {
                p.on_char(0, &space(t + 5.0 * dot_s));
                t += (gap - 3.0) * dot_s;
                continue;
            }
            t += (cw_lang::wf_letters::length_dots(token) + 3.0) * dot_s;
            if p.on_char(0, &DecodedChar::new(token, t, 1.0)).is_some() || out.is_empty() {
                out.push((t, String::new()));
            }
            out.last_mut()
                .unwrap()
                .1
                .push_str(cw_core::token::token_str(token).unwrap());
        }
        out
    }

    #[test]
    fn a_callsign_at_8_wpm_stands_in_one_row() {
        // UX review of v0.0.5, finding 3: `... DE SP9ABC SP` and `9ABC K`
        for (wpm, gap) in [(8.0, 6.5), (8.0, 9.5), (6.0, 7.0), (12.0, 9.5)] {
            let mut p = ParagraphTracker::new(None, Some(Stamp::AfterEnd));
            let rows = typed(&mut p, 1.0, "CQ CQ DE SP9ABC SP9ABC K", 1.2 / wpm, gap);
            // a row may begin between two words of a wide hand, as before, but none begins inside a word
            let whole = |r: &str| ["CQ", "DE", "SP9ABC", "K"].iter().any(|w| r.starts_with(w));
            assert!(rows.iter().all(|r| whole(&r.1)), "{wpm} WPM: {rows:?}");
            if wpm > 6.0 && gap < 7.0 {
                assert_eq!(rows.len(), 1, "{wpm} WPM: {rows:?}");
            }
        }
    }

    #[test]
    fn t6745_another_station_is_told_and_begins_no_paragraph() {
        let mut p = ParagraphTracker::new(None, Some(Stamp::AfterEnd));
        let mut rtty = ParagraphTracker::new(None, None);
        let letter = |t| DecodedChar::new(encode("K").unwrap()[0], t, 1.0);
        let mut got = Vec::new();
        // 24 WPM: a letter every 0.6 s, a space, and the next station 1.2 s after the end of the first one
        for ch in [
            letter(1.0),
            letter(1.6),
            space(1.7),
            letter(3.3),
            letter(3.9),
        ] {
            let begins = p.on_char(0, &ch).is_some();
            got.push((begins, p.turn(0, &ch)));
            assert_eq!(rtty.turn(0, &ch), None);
        }
        let turns: Vec<f64> = got.iter().filter_map(|g| g.1).collect();
        assert_eq!(turns, [3.3]);
        assert!(got[0].0 && got[1..].iter().all(|g| !g.0));
        p.on_closed(0);
        assert_eq!(p.turn(0, &letter(9.0)), None);
    }

    #[test]
    fn a_pause_over_the_gap_or_a_new_channel_starts_a_paragraph() {
        let mut p = ParagraphTracker::new(Some(1_700_000_000.0.into()), None);
        let s = p.on_char(0, &letter(5.0)).unwrap();
        assert_eq!(s.clock, "22:13:25");
        assert_eq!(p.on_char(0, &letter(7.9)), None);
        assert_eq!(p.on_char(0, &letter(10.8)), None, "2.9 s do not divide");
        assert!(p.on_char(0, &letter(13.9)).is_some(), "3.1 s divide");
        assert!(p.on_char(1, &letter(14.0)).is_some(), "another channel");
        assert_eq!(p.on_char(1, &letter(14.5)), None);
    }

    /// T44.41: the text after an outage of the receiver is a paragraph of its own with the hour of the receiver.
    #[test]
    fn an_outage_starts_a_paragraph_with_the_new_hour() {
        let mut clock = StreamClock::from(1_700_000_000.0);
        let mut p = ParagraphTracker::new(Some(clock.clone()), None);
        assert!(p.on_char(0, &letter(5.0)).is_some());
        clock.set(6.0, 1_700_000_046.0);
        p.set_clock(Some(clock));
        assert_eq!(p.on_char(0, &letter(5.8)), None);
        let s = p.on_char(0, &letter(7.0)).unwrap();
        assert_eq!(s.clock, "22:14:07");
        assert_eq!(p.on_char(0, &letter(7.4)), None);
    }

    #[test]
    fn an_rtty_line_break_starts_a_paragraph_at_the_next_letter() {
        let mut p = ParagraphTracker::new(None, None);
        assert!(p.on_char(0, &letter(1.0)).is_some());
        assert_eq!(p.on_char(0, &letter(1.2)), None);
        // CR LF: spaces that break the line start nothing themselves
        assert_eq!(p.on_char(0, &DecodedChar::line_break(1.4, 1.0)), None);
        assert_eq!(p.on_char(0, &DecodedChar::line_break(1.6, 1.0)), None);
        assert!(
            p.on_char(0, &letter(1.8)).is_some(),
            "the next letter starts a line"
        );
        assert_eq!(p.on_char(0, &letter(2.0)), None);
        // a break before any letter, and a break that closing forgot, divide nothing
        assert_eq!(p.on_char(1, &DecodedChar::line_break(1.0, 1.0)), None);
        assert!(p.on_char(1, &letter(1.2)).is_some());
        assert_eq!(p.on_char(1, &letter(1.4)), None);
        p.on_char(0, &DecodedChar::line_break(2.2, 1.0));
        p.on_closed(0);
        assert!(p.on_char(0, &letter(2.4)).is_some());
        assert_eq!(p.on_char(0, &letter(2.6)), None);
    }

    #[test]
    fn spaces_stay_with_the_earlier_paragraph_and_closing_starts_afresh() {
        let mut p = ParagraphTracker::new(None, None);
        assert!(p.on_char(0, &letter(1.0)).is_some());
        // a space inside a long break does not count as a letter
        assert_eq!(p.on_char(0, &space(3.0)), None);
        assert_eq!(p.on_char(0, &space(6.0)), None);
        let s = p.on_char(0, &letter(8.0)).unwrap();
        assert_eq!(s.clock, "00:08", "no anchor: stream time as mm:ss");
        p.on_closed(0);
        assert!(p.on_char(0, &letter(8.5)).is_some());
    }
}
