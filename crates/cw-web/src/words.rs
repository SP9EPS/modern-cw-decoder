//! Finished words of the transcript for the page (T18.3): the kind of each word comes from
//! `cw_lang::words::classify`, the code the desktop window colours with. A word is finished by the
//! space after it, the end of its paragraph or channel, or the end of the stream; a word still
//! being sent has no kind (the page keeps the plain look, so colours do not jump).

use cw_lang::words::{classify_masked, mask_low_confidence, CALL_MIN_CONF};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// Characters of each channel kept for the words of revisions.
const HISTORY: usize = 4000;
/// The time of a revised character is matched to the raw character with this slack.
const EPS: f64 = 1e-6;

/// A finished word.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Word {
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first character.
    pub t_start: f64,
    /// Stream time of the last character.
    pub t_end: f64,
    /// The word as decoded (prosigns as `<AR>`).
    pub text: String,
    /// `call`, `proc`, `report`, `number` or `plain`.
    pub kind: &'static str,
}

/// `masked` is `text` with the characters below [`CALL_MIN_CONF`] as `?`: a word that is not a
/// callsign any more in that form (`TU5` read as `TU?`) is not coloured as one, which agrees with
/// the callsign chips.
fn word(channel: u32, t_start: f64, t_end: f64, text: String, masked: &str) -> Word {
    let kind = classify_masked(&text, masked).as_str();
    Word {
        channel,
        t_start,
        t_end,
        text,
        kind,
    }
}

#[derive(Clone, Debug)]
struct Pending {
    text: String,
    masked: String,
    t_start: f64,
    t_end: f64,
}

/// Collects the characters of each channel into words.
#[derive(Clone, Debug, Default)]
pub struct WordTracker {
    pending: BTreeMap<u32, Pending>,
    history: BTreeMap<u32, VecDeque<(f64, String)>>,
}

impl WordTracker {
    /// A decoded character of `channel` (`text` is its text, `" "` for a space, `conf` its
    /// confidence). Returns the word this character finished (a space finishes the word before it).
    pub fn on_char(&mut self, channel: u32, time_s: f64, text: &str, conf: f32) -> Option<Word> {
        let h = self.history.entry(channel).or_default();
        h.push_back((time_s, text.to_string()));
        if h.len() > HISTORY {
            h.pop_front();
        }
        if text == " " {
            return self.finish_channel(channel);
        }
        let p = self.pending.entry(channel).or_insert_with(|| Pending {
            text: String::new(),
            masked: String::new(),
            t_start: time_s,
            t_end: time_s,
        });
        p.text.push_str(text);
        p.masked
            .push_str(&mask_low_confidence([(text, conf)], CALL_MIN_CONF));
        p.t_end = time_s;
        None
    }

    /// Drops everything kept for `channel` (it is closed and no event can name it again).
    pub fn forget(&mut self, channel: u32) {
        self.history.remove(&channel);
        self.pending.remove(&channel);
    }

    /// The number of channels and of characters kept for revisions (for tests).
    pub fn retained(&self) -> (usize, usize) {
        (
            self.history.len(),
            self.history.values().map(VecDeque::len).sum(),
        )
    }

    /// Finishes the word of `channel` being sent, if any (a new paragraph, a closed channel).
    pub fn finish_channel(&mut self, channel: u32) -> Option<Word> {
        let p = self.pending.remove(&channel)?;
        Some(word(channel, p.t_start, p.t_end, p.text, &p.masked))
    }

    /// Finishes the words of all channels (the end of the stream or a change of mode).
    pub fn finish_all(&mut self) -> Vec<Word> {
        let ids: Vec<u32> = self.pending.keys().copied().collect();
        ids.into_iter()
            .filter_map(|c| self.finish_channel(c))
            .collect()
    }

    /// The words of a revision's text `ctx`. The times of the revised characters are those the
    /// page gives them: the character at index `i` of the revised text has the time of raw
    /// character `i` of the revised stretch (the last one when the text got longer).
    pub fn on_revision(&self, channel: u32, t_start: f64, t_end: f64, ctx: &str) -> Vec<Word> {
        let times: Vec<f64> = self
            .history
            .get(&channel)
            .map(|h| {
                h.iter()
                    .filter(|(t, _)| *t >= t_start - EPS && *t <= t_end + EPS)
                    .map(|(t, _)| *t)
                    .collect()
            })
            .unwrap_or_default();
        let Some(&last) = times.last() else {
            return Vec::new();
        };
        let at = |i: usize| times.get(i).copied().unwrap_or(last);
        let mut out = Vec::new();
        let mut i = 0usize;
        for w in ctx.split(' ') {
            let n = w.chars().count();
            if n > 0 {
                // a revision is a corrected reading: its words are judged as they are
                out.push(word(channel, at(i), at(i + n - 1), w.to_string(), w));
            }
            i += n + 1;
        }
        out
    }
}

/// The JSON event of finished words, `None` when there are none:
/// `{"type":"words","words":[{"channel":0,"t_start":1.0,"t_end":2.0,"text":"SP9ABC","kind":"call"}]}`.
pub fn words_json(words: &[Word]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    #[derive(Serialize)]
    struct E<'a> {
        r#type: &'static str,
        words: &'a [Word],
    }
    serde_json::to_string(&E {
        r#type: "words",
        words,
    })
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(t: &mut WordTracker, ch: u32, start: f64, text: &str) -> Vec<Word> {
        let mut out = Vec::new();
        for (i, c) in text.chars().enumerate() {
            out.extend(t.on_char(ch, start + 0.1 * i as f64, &c.to_string(), 0.9));
        }
        out
    }

    #[test]
    fn a_space_finishes_a_word_with_its_kind_and_times() {
        let mut t = WordTracker::default();
        let w = feed(&mut t, 0, 1.0, "CQ SP9ABC 5NN K ");
        let got: Vec<(&str, &str)> = w.iter().map(|w| (w.text.as_str(), w.kind)).collect();
        assert_eq!(
            got,
            [
                ("CQ", "proc"),
                ("SP9ABC", "call"),
                ("5NN", "report"),
                ("K", "proc")
            ]
        );
        assert!((w[1].t_start - 1.3).abs() < 1e-9 && (w[1].t_end - 1.8).abs() < 1e-9);
    }

    #[test]
    fn a_word_with_an_unsure_digit_is_not_a_callsign_any_more() {
        // `TU5` with an unsure `5` reads `TU?` (as the chips do): plain; `SP9XY5` keeps its digit
        let mut t = WordTracker::default();
        let mut got = Vec::new();
        for (i, (c, conf)) in [("T", 0.9), ("U", 0.9), ("5", 0.3), (" ", 1.0)]
            .into_iter()
            .enumerate()
        {
            got.extend(t.on_char(0, 1.0 + 0.1 * i as f64, c, conf));
        }
        for (i, (c, conf)) in [
            ("S", 0.9),
            ("P", 0.9),
            ("9", 0.9),
            ("X", 0.9),
            ("Y", 0.9),
            ("5", 0.3),
            (" ", 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            got.extend(t.on_char(0, 3.0 + 0.1 * i as f64, c, conf));
        }
        let k: Vec<(&str, &str)> = got.iter().map(|w| (w.text.as_str(), w.kind)).collect();
        assert_eq!(k, [("TU5", "plain"), ("SP9XY5", "call")]);
    }

    #[test]
    fn a_word_still_being_sent_has_no_event_until_it_is_finished() {
        let mut t = WordTracker::default();
        assert!(feed(&mut t, 0, 1.0, "SP9AB").is_empty());
        let w = t.finish_channel(0).unwrap();
        assert_eq!((w.text.as_str(), w.kind), ("SP9AB", "call"));
        assert!(t.finish_channel(0).is_none());
        // words of different channels do not mix
        feed(&mut t, 0, 5.0, "DE");
        feed(&mut t, 1, 5.0, "TEST");
        let all = t.finish_all();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].text.as_str(), all[1].text.as_str()), ("DE", "TEST"));
    }

    #[test]
    fn a_revision_gives_the_words_of_the_context_text_with_the_times_of_the_raw_characters() {
        let mut t = WordTracker::default();
        feed(&mut t, 0, 10.0, "CQ SP9A8C ");
        let w = t.on_revision(0, 10.0, 10.9, "CQ SP9ABC");
        assert_eq!(w.len(), 2);
        assert_eq!((w[1].text.as_str(), w[1].kind), ("SP9ABC", "call"));
        assert!((w[1].t_start - 10.3).abs() < 1e-9 && (w[1].t_end - 10.8).abs() < 1e-9);
        // a longer revised text takes the time of the last raw character
        let w = t.on_revision(0, 10.0, 10.9, "CQ SP9ABC/P K");
        assert!((w[2].t_end - 10.9).abs() < 1e-9);
        assert!(t.on_revision(0, 99.0, 100.0, "X").is_empty());
    }

    #[test]
    fn the_json_form_is_fixed() {
        assert!(words_json(&[]).is_none());
        let mut t = WordTracker::default();
        let w = feed(&mut t, 2, 1.0, "SP9ABC ");
        assert_eq!(
            words_json(&w).unwrap(),
            r#"{"type":"words","words":[{"channel":2,"t_start":1.0,"t_end":1.5,"text":"SP9ABC","kind":"call"}]}"#
        );
    }

    #[test]
    fn every_kind_has_a_name() {
        let mut t = WordTracker::default();
        let w = feed(&mut t, 0, 0.0, "DE 1TT SP9XYZ/P HELLO <AR> ");
        let kinds: Vec<&str> = w.iter().map(|w| w.kind).collect();
        assert_eq!(kinds, ["proc", "number", "call", "plain", "proc"]);
    }
}
