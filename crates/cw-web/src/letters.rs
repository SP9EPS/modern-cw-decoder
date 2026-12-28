//! The letters on the waterfall for the page (FUNC6.2), and the words of its vertical view (FUNC6.4). Which ones stand there and where is worked
//! out by `cw_lang::wf_letters`, the code of the program; the page only draws the list it is given.

use crate::error::WebError;
use cw_engine::waterfall::ROWS;
use cw_engine::{ChannelInfo, EngineEvent};
use cw_lang::alert::Highlight;
use cw_lang::wf_letters::{LetterLog, LetterView, LineView, Stamp};
use serde::Deserialize;

/// Columns past the left edge of the picture whose words are still in the list: the picture is a little behind the stream.
const EDGE_COLUMNS: usize = 4;
/// Stream seconds between two sessions on the clock of the picture (as `AppState::begin_session` of the program).
const SESSION_GAP_S: f64 = 1.0;

/// The list with no words.
const NOTHING: &str = "[]";

/// What the page tells: the speed of its picture, and the picture that the letters (`picture`) or the lines of words (`lines`, the vertical view)
/// stand on. Without either it shows none.
#[derive(Deserialize)]
struct Ask {
    columns_per_s: f64,
    picture: Option<LetterView>,
    #[serde(default)]
    lines: Option<LineView>,
}

/// What the page draws.
#[derive(Clone, Debug, PartialEq)]
enum View {
    Letters(LetterView),
    Lines(LineView),
}

/// The letters on the picture of the page. The picture stays on the screen when a session ends and goes on with the next one, so the
/// letters pass from session to session ([`Letters::next_session`]) and have a clock and channel numbers of their own that go on, as the
/// program's do; the times and the channels of a session start again from 0.
#[derive(Debug, Default)]
pub struct Letters {
    log: LetterLog,
    /// How the decoder of the session stamps its letters; `None`: RTTY, whose characters are not drawn on the picture.
    stamp: Option<Stamp>,
    /// `None`: the page wants no letters.
    view: Option<View>,
    /// The start of the session on the clock of the picture, seconds.
    base_s: f64,
    /// The number of the session's channel 0 in the log, and the first number that no channel has yet.
    base_channel: u32,
    next_channel: u32,
    /// The marks of the alarms in the earlier sessions, and in this one after them.
    marks: Vec<Highlight>,
    old_marks: usize,
    now_s: f64,
    /// The version of the log the list was made from; `None`: make it anew.
    made_of: Option<u64>,
    /// The last list the page got.
    json: String,
}

impl Letters {
    /// The letters of a session whose decoder stamps them so.
    pub fn new(stamp: Option<Stamp>) -> Self {
        Letters {
            stamp,
            ..Self::default()
        }
    }

    /// How the decoder of the session stamps its letters.
    pub fn stamp(&self) -> Option<Stamp> {
        self.stamp
    }

    /// The same letters for a session that begins now; its decoder stamps so.
    pub fn next_session(mut self, stamp: Option<Stamp>) -> Self {
        self.stamp = stamp;
        self.base_s = self.now_s + SESSION_GAP_S;
        self.now_s = self.base_s;
        self.base_channel = self.next_channel;
        self.old_marks = self.marks.len();
        self
    }

    /// The stream time `t_s` of the session on the clock of the picture, seconds.
    pub fn picture_s(&self, t_s: f64) -> f64 {
        self.base_s + t_s
    }

    /// An event of the engine; `freq_hz` is the tone of its channel, where it has one.
    pub fn event(&mut self, e: &EngineEvent, freq_hz: f64) {
        let id = |channel: u32| self.base_channel.saturating_add(channel);
        match e {
            EngineEvent::ChannelOpened { channel, .. } => {
                let id = id(*channel);
                self.next_channel = self.next_channel.max(id.saturating_add(1));
                if let Some(stamp) = self.stamp {
                    self.log.on_opened(id, stamp);
                }
            }
            EngineEvent::Char { channel, ch } => {
                let mut ch = ch.clone();
                ch.time_s = self.picture_s(ch.time_s);
                self.log.on_char(id(*channel), &ch, freq_hz);
            }
            EngineEvent::ChannelClosed { channel, .. } => self.log.on_closed(id(*channel)),
            EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                ctx_tokens,
                second,
                ..
            } => {
                let (from, to) = (self.picture_s(*t_start), self.picture_s(*t_end));
                self.log
                    .on_revision(id(*channel), from, to, ctx_tokens, *second);
            }
            _ => {}
        }
    }

    /// The open channels at the stream time `now_s`, every half a second as the statuses of the program.
    pub fn status(&mut self, now_s: f64, channels: &[ChannelInfo]) {
        let base = self.base_channel;
        self.log.on_status(
            self.picture_s(now_s),
            channels
                .iter()
                .map(|c| (base.saturating_add(c.channel), c.freq_hz, c.key_silence_s)),
        );
    }

    /// The stream is at `now_s`, and these are the tones of the signals heard on its picture, Hz. Call it before the events of that time.
    pub fn heard(&mut self, now_s: f64, tones_hz: &[f64]) {
        self.log.on_heard(self.picture_s(now_s), tones_hz);
    }

    /// The tones moved by `delta_hz` ([`LetterLog::shift_tones`]).
    pub fn shift_tones(&mut self, delta_hz: f64) {
        self.log.shift_tones(delta_hz);
    }

    /// The dial of the radio moved the tones, read at the stream time `at_s` of the session ([`LetterLog::note_turn`]).
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.log.note_turn(delta_hz, self.picture_s(at_s));
    }

    /// The stream is at `now_s`, and the alarms marked these stretches of the text of the session.
    pub fn observe(&mut self, now_s: f64, marks: &[Highlight]) {
        self.now_s = self.picture_s(now_s);
        let (base_s, base) = (self.base_s, self.base_channel);
        let marks = marks.iter().map(|h| Highlight {
            channel: base.saturating_add(h.channel),
            t_start: base_s + h.t_start,
            t_end: base_s + h.t_end,
            kind: h.kind,
        });
        if !marks
            .clone()
            .eq(self.marks[self.old_marks..].iter().copied())
        {
            self.marks.truncate(self.old_marks);
            self.marks.extend(marks);
            self.made_of = None;
        }
    }

    /// What the page draws the letters on, as JSON: `{"columns_per_s":8,"picture":{...}}` with the fields of [`LetterView`], or for the vertical view
    /// `{"columns_per_s":16,"picture":null,"lines":{...}}` with those of [`LineView`] (`front`: channels of the session). Without a picture there
    /// are no letters, but those read meanwhile get their places by the speed, once there is one: the columns of a picture keep the length they
    /// were made with. `null`: nothing is known of the picture.
    pub fn set(&mut self, json: &str) -> Result<(), WebError> {
        let ask: Option<Ask> =
            serde_json::from_str(json).map_err(|e| WebError::Config(format!("letters: {e}")))?;
        if let Some(a) = &ask {
            self.log.set_picture_speed(self.now_s, a.columns_per_s);
        }
        let base = self.base_channel;
        let mut view = ask.and_then(|a| {
            let letters = a.picture.map(View::Letters);
            letters.or(a.lines.map(View::Lines))
        });
        let front = match &mut view {
            Some(View::Letters(v)) => v.front.as_mut_slice(),
            Some(View::Lines(v)) => v.front.as_mut_slice(),
            None => &mut [],
        };
        for channel in front {
            *channel = base.saturating_add(*channel);
        }
        if view != self.view {
            self.view = view;
            self.made_of = None;
            if self.view.is_some() {
                self.json.clear(); // the page has dropped the words of the old picture: it gets them also when they are the same (T67.46b)
            }
        }
        Ok(())
    }

    /// The list of the words on the picture as JSON ([`cw_lang::wf_letters::PictureWord`], in the vertical view
    /// [`cw_lang::wf_letters::PictureLine`]) when it changed since the last call. A word that has left the picture may still be in it.
    pub fn take(&mut self) -> Option<String> {
        let version = match &self.view {
            Some(View::Lines(_)) => self.log.line_version(),
            _ => self.log.version(),
        };
        if self.made_of == Some(version) {
            return None;
        }
        self.made_of = Some(version);
        let from_s = self.log.left_edge_s(self.now_s, ROWS + EDGE_COLUMNS);
        let json = match &self.view {
            Some(View::Letters(v)) => {
                serde_json::to_string(&self.log.layout(v, &self.marks, from_s))
            }
            Some(View::Lines(v)) => serde_json::to_string(&self.log.lines(v, &self.marks, from_s)),
            None => Ok(NOTHING.to_string()),
        }
        .ok()?;
        if json == self.json || (json == NOTHING && self.json.is_empty()) {
            return None;
        }
        self.json.clone_from(&json);
        Some(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_lang::wf_letters::LetterKind;

    #[test]
    fn a_fast_turn_of_the_dial_is_on_the_clock_of_the_picture() {
        // two sessions with the same words at the same times; the dial turned in the second one only
        let mut l = Letters::new(Some(Stamp::AfterEnd));
        for session in 0..2 {
            l.event(
                &EngineEvent::ChannelOpened {
                    channel: 0,
                    freq_hz: 600.0,
                    time_s: 0.0,
                },
                600.0,
            );
            for (i, token) in cw_core::token::encode("SP9ABC K K K LZ3GT K")
                .unwrap()
                .into_iter()
                .enumerate()
            {
                let ch = cw_core::decoder::DecodedChar::new(token, 1.0 + i as f64, 0.9);
                l.event(&EngineEvent::Char { channel: 0, ch }, 600.0);
            }
            if session == 0 {
                l.observe(30.0, &[]);
                l = l.next_session(Some(Stamp::AfterEnd));
            }
        }
        l.note_turn(300.0, 17.0);
        let view = LetterView {
            letter_cols: 0.2,
            height: 300.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            letter_h: 14.0,
            row_h: 14.0,
            uncertain_below: 0.6,
            unreadable_below: None,
            revised: true,
            front: Vec::new(),
        };
        let words = l.log.layout(&view, &[], 0.0);
        let calls = words.iter().filter(|w| w.letters.len() > 1);
        let calls: Vec<LetterKind> = calls.map(|w| w.kind).collect();
        use LetterKind::{Call, Plain};
        assert_eq!(calls, [Call, Call, Call, Plain]);
    }
}
