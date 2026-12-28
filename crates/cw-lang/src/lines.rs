//! Where the picture of a contest text begins a new line: at `CQ`, at `TU` and where another station begins to send. It is
//! about the picture alone: the paragraphs ([`crate::over::RowTracker`]), and with them the final text, the list, the cards and the spots, do not know of it.
//! The page has the same rule in `web/lines.js`; both follow the vectors `testdata/ui/line-vectors.json`.

use crate::rest::RestMeter;
use crate::wf_letters::Stamp;
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;

/// The stamps of the first letter of a word in the text and in the news of a turn may differ by so much, seconds.
const SAME_S: f64 = 1e-6;
/// A letter that a revision added at its beginning stands so little before the next one, seconds (`revised::ADDED_BEFORE_S`, with room).
const ADDED_S: f64 = 2e-5;

/// Where another station begins to send within the text of one channel: the key was at rest for clearly longer than between two words of one hand
/// (the rule of the cards, SPEC §18 "Znak przeczytany dwa razy").
#[derive(Clone, Debug)]
pub struct TurnTracker {
    rest: RestMeter,
    stamp: Stamp,
    /// The first letter of the word that is being read, while nothing was said of it.
    asked: Option<f64>,
}

impl TurnTracker {
    /// A tracker of one channel, whose decoder stamps its letters so.
    pub fn new(stamp: Stamp) -> Self {
        Self {
            rest: RestMeter::default(),
            stamp,
            asked: None,
        }
    }

    /// The next character of the channel. Returns the stamp of the first letter of a word that another station began: with that letter, or when the
    /// word is over, for then its letters say how long the first one was.
    pub fn on_char(&mut self, ch: &DecodedChar) -> Option<f64> {
        let ends = ch.token == SPACE;
        if !ends && !self.rest.is_open() {
            self.asked = Some(ch.time_s);
        }
        self.rest.push(ch.token, ch.time_s, self.stamp);
        let first = self.asked.filter(|&t| ends || t == ch.time_s)?;
        let turn = self.rest.turn_before(first, self.stamp);
        if turn || ends {
            self.asked = None;
        }
        turn.then_some(first)
    }
}

/// The characters of a paragraph as they are shown, each with its time, at which a new line begins; `turns` are the times of [`TurnTracker`] and `open`
/// says that the last word is still being sent. A line begins with a whole word, never with the first of the paragraph: with a finished `CQ` or `TU` that
/// does not follow another one, and with the first word at or after a turn. A turn inside a word (a revision has joined two) begins none. A sign that is no
/// character of the text has an empty text here. A letter that a revision added has no time of its own (that of the space before it, or a moment before
/// the next letter), so a turn belongs to the word when it comes no later than its first letter that was heard. The turns are in the order of time.
pub fn line_starts(chars: &[(f64, &str)], turns: &[f64], open: bool) -> Vec<usize> {
    let mut out = Vec::new();
    let mut before: Option<(String, f64)> = None;
    let mut space = f64::NEG_INFINITY;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1.trim().is_empty() {
            if !chars[i].1.is_empty() {
                space = chars[i].0;
            }
            i += 1;
            continue;
        }
        let mut word = String::new();
        let from = i;
        let mut end = i;
        let mut heard = None;
        while i < chars.len() && chars[i].1 != " " {
            if !chars[i].1.is_empty() {
                word.push_str(chars[i].1);
                heard = heard.or(Some(chars[i].0).filter(|&t| t > space + SAME_S));
                end = i;
            }
            i += 1;
        }
        let finished = i < chars.len() || !open;
        if let Some((prev, t)) = &before {
            let opens = |w: &str| finished && word == w && prev != w;
            let next = turns.get(turns.partition_point(|x| *x <= t + SAME_S));
            let last = heard.unwrap_or(chars[from].0) + ADDED_S;
            if opens("CQ") || opens("TU") || next.is_some_and(|x| *x <= last) {
                out.push(from);
            }
        }
        before = Some((word, chars[end].0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wf_letters::{length_dots, STAMP_LAG_DOTS};
    use cw_core::token::{encode, token_str};

    /// The texts of the transmissions as they are keyed, one after another with `rest_s` before each, and what the tracker says of them.
    fn sent(overs: &[(&str, f64, f64)], stamp: Stamp) -> (Vec<(f64, String)>, Vec<f64>) {
        let mut tracker = TurnTracker::new(stamp);
        let (mut chars, mut turns) = (Vec::new(), Vec::new());
        let mut t = 0.0;
        for &(text, dot_s, rest_s) in overs {
            t += rest_s;
            let mut end = t;
            for token in encode(text).unwrap() {
                let at = if token == SPACE {
                    t += 4.0 * dot_s;
                    end + 5.0 * dot_s
                } else {
                    let start = t;
                    end = t + length_dots(token) * dot_s;
                    t = end + 3.0 * dot_s;
                    match stamp {
                        Stamp::AfterEnd => end + STAMP_LAG_DOTS * dot_s,
                        Stamp::Start => start,
                    }
                };
                turns.extend(tracker.on_char(&DecodedChar::new(token, at, 1.0)));
                chars.push((at, token_str(token).unwrap().to_string()));
            }
            t = end;
            // the space after the transmission
            let at = end + 5.0 * dot_s;
            turns.extend(tracker.on_char(&DecodedChar::new(SPACE, at, 1.0)));
            chars.push((at, " ".into()));
        }
        (chars, turns)
    }

    fn lines(chars: &[(f64, String)], turns: &[f64], open: bool) -> Vec<String> {
        let chars: Vec<(f64, &str)> = chars.iter().map(|(t, s)| (*t, s.as_str())).collect();
        let mut cuts = vec![0];
        cuts.extend(line_starts(&chars, turns, open));
        cuts.push(chars.len());
        let text = |w: &[usize]| chars[w[0]..w[1]].iter().map(|c| c.1).collect::<String>();
        cuts.windows(2)
            .map(|w| text(w).trim().to_string())
            .collect()
    }

    #[test]
    fn a_line_of_a_contest_begins_with_a_cq_a_tu_and_another_station() {
        for stamp in [Stamp::AfterEnd, Stamp::Start] {
            for wpm in [18.0, 28.0, 40.0] {
                let dot = 1.2 / wpm;
                let overs = [
                    ("CQ DL1ABC TEST", dot, 0.0),
                    ("SP8ABC", 0.8 * dot, 1.2),
                    ("SP8ABC 5NN 14", dot, 1.0),
                    ("5NN 15", 0.8 * dot, 1.0),
                    ("TU CQ CQ DL1ABC", dot, 1.0),
                ];
                let (chars, turns) = sent(&overs, stamp);
                let want = [
                    "CQ DL1ABC TEST",
                    "SP8ABC",
                    "SP8ABC 5NN 14",
                    "5NN 15",
                    "TU",
                    "CQ CQ DL1ABC",
                ];
                assert_eq!(lines(&chars, &turns, false), want, "{wpm} {stamp:?}");
                assert_eq!(turns.len(), 4, "{wpm} {stamp:?}");
            }
        }
    }

    #[test]
    fn a_word_that_is_still_being_sent_is_no_cq_yet_and_a_joined_word_has_no_line() {
        let (mut chars, turns) = sent(&[("K1ABC CQ", 0.05, 0.0)], Stamp::AfterEnd);
        chars.pop();
        assert!(turns.is_empty());
        assert_eq!(lines(&chars, &turns, true), ["K1ABC CQ"]);
        assert_eq!(lines(&chars, &turns, false), ["K1ABC", "CQ"]);
        // a turn between two letters of one shown word
        let word = [(1.0, "D"), (1.2, "L"), (4.0, "1"), (4.2, " "), (4.4, "K")];
        assert!(line_starts(&word, &[4.0], false).is_empty());
        assert_eq!(line_starts(&word, &[4.4], false), [4]);
        assert!(line_starts(&word, &[1.0], false).is_empty());
    }

    /// The page has the same rule (`tools/web/test-lines.mjs`).
    #[test]
    fn the_lines_of_the_vectors() {
        let json = include_str!("../../../testdata/ui/line-vectors.json");
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        for case in v["cases"].as_array().unwrap() {
            let list = |k: &str| case[k].as_array().unwrap();
            let chars: Vec<(f64, &str)> = (list("chars").iter())
                .map(|c| (c[0].as_f64().unwrap(), c[1].as_str().unwrap()))
                .collect();
            let turns: Vec<f64> = list("turns").iter().map(|t| t.as_f64().unwrap()).collect();
            let starts = line_starts(&chars, &turns, case["open"].as_bool().unwrap());
            let want: Vec<usize> = (list("starts").iter())
                .map(|t| t.as_u64().unwrap() as usize)
                .collect();
            assert_eq!(starts, want, "{}", case["what"]);
        }
    }
}
