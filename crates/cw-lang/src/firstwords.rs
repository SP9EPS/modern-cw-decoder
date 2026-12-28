//! What stood on a card in the place of a value that the second opinion put there (T67.16, SPEC §35 "Karty: oznaczenie"): the exchange card marks such a
//! callsign, report or field and shows the first reading beside it. The cards know what they showed ([`crate::qso::QsoBank::put_on`]); when that was nothing,
//! or a value from before, the words that the first reading had in that place stand for it. Both editions keep one [`FirstWords`] and give it what the cards
//! take: the raw characters and the final text of the channels that have a second opinion.

use crate::exchtracker::expand_cut_numbers;
use crate::qso::{Area, Areas};
use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, encode_lossy, SPACE};
use std::collections::{BTreeMap, VecDeque};

/// How long a text is remembered, seconds of stream time.
pub const KEEP_S: f64 = 600.0;

/// Most letters of a text that are kept (one channel, one reading).
const MAX_LETTERS: usize = 8192;

/// A pause after which a word can begin without a space, seconds: the raw text has none between two transmissions when the second one comes soon. A long
/// sign of a slow station takes as long, so the pause ends no word by itself.
const PAUSE_S: f64 = 1.4;

/// Slack of the times of the final text against those of the raw one, seconds.
const SLACK_S: f64 = 1e-4;

/// The words of an exchange stand in its time, give or take this much, seconds.
const AROUND_S: f64 = 0.5;

/// A value that the final text put on a card in the place of what the first reading had there.
#[derive(Clone, Debug, PartialEq)]
pub struct Put {
    /// The value, as the card has it.
    pub value: String,
    /// What the card showed in its place until then; `None`: nothing.
    pub shown: Option<String>,
    /// The final text was out up to this time then, seconds.
    pub upto_s: f64,
}

/// The values of an area of the card that the final text put there: the callsign, the report, the field and the second field.
pub type AreaPut = [Option<Put>; 4];

/// What the first reading had in the place of a value of the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct First {
    /// What the card showed, or the words of the first reading there; empty: it had nothing.
    pub text: String,
    /// The value is of the second decoder; else the context changed the first reading.
    pub second: bool,
}

/// The marks of one area of the exchange card: `None` for a value that the first reading gave too, or that is not there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaFirst {
    /// Of the callsign.
    pub call: Option<First>,
    /// Of the report.
    pub report: Option<First>,
    /// Of the field after it.
    pub field: Option<First>,
    /// Of the second field.
    pub field2: Option<First>,
}

/// What lies between a letter and the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Border {
    None,
    /// [`PAUSE_S`]: a word may begin here.
    Pause,
    /// A word begins here.
    Space,
}

#[derive(Clone, Copy, Debug)]
struct Letter {
    t: f64,
    token: u8,
    border: Border,
}

/// The letters of one text, the oldest first.
#[derive(Clone, Debug, Default)]
struct Text {
    letters: VecDeque<Letter>,
    /// A space came after the last letter.
    ended: bool,
}

impl Text {
    fn push(&mut self, ch: &DecodedChar) {
        if ch.token == SPACE {
            self.ended = true;
            return;
        }
        let border = match self.letters.back() {
            Some(_) if self.ended => Border::Space,
            Some(l) if ch.time_s - l.t > PAUSE_S => Border::Pause,
            Some(_) => Border::None,
            None => Border::Space,
        };
        self.ended = false;
        self.letters.push_back(Letter {
            t: ch.time_s,
            token: ch.token,
            border,
        });
    }

    fn forget_before(&mut self, t: f64) {
        while self
            .letters
            .front()
            .is_some_and(|l| l.t < t || self.letters.len() > MAX_LETTERS)
        {
            self.letters.pop_front();
        }
    }

    /// The places (the numbers of the first letter) where `word` stands between the times, the oldest first; with `whole` it is a word there.
    fn places<'a>(
        &'a self,
        word: &'a [u8],
        (from_s, to_s): (f64, f64),
        whole: bool,
    ) -> impl DoubleEndedIterator<Item = usize> + 'a {
        let l = &self.letters;
        let n = word.len();
        let from = l.partition_point(|x| x.t < from_s);
        let to = l.partition_point(|x| x.t <= to_s);
        let starts = if n == 0 {
            0..0
        } else {
            from..(to + 1).saturating_sub(n)
        };
        starts.filter(move |&i| {
            l[i].token == word[0]
                && (1..n).all(|k| l[i + k].token == word[k])
                && (!whole
                    || l[i].border != Border::None
                        && (1..n).all(|k| l[i + k].border != Border::Space)
                        && l.get(i + n).is_none_or(|x| x.border != Border::None))
        })
    }

    /// Whether `word` stands over one of the letters between these times, also together with the word before or after it.
    fn is_over(&self, word: &[u8], (a, b): (f64, f64)) -> bool {
        let l = &self.letters;
        let n = word.len();
        let from = l.partition_point(|x| x.t < a - SLACK_S);
        let to = l.partition_point(|x| x.t <= b + SLACK_S);
        let to = to.min((l.len() + 1).saturating_sub(n));
        let stands = |i: usize| (0..n).all(|k| l[i + k].token == word[k]);
        n > 0 && ((from + 1).saturating_sub(n)..to).any(stands)
    }

    /// The time of the last letter of `word` where it stands last until `to_s`, also within a word.
    fn last(&self, word: &[u8], to_s: f64) -> Option<f64> {
        let mut places = self.places(word, (f64::NEG_INFINITY, to_s), false);
        Some(self.letters[places.next_back()? + word.len() - 1].t)
    }

    /// The words between the times, those that have a letter from `a` to `b`. The times `after` and `before` are not in it any more. A pause between two of
    /// these letters is that of a long sign.
    fn words(&self, (after, before): (f64, f64), (a, b): (f64, f64)) -> Vec<Vec<u8>> {
        let first = self.letters.partition_point(|l| l.t <= after + SLACK_S);
        let mut words: Vec<(Vec<u8>, bool)> = Vec::new();
        let mut last = f64::NEG_INFINITY;
        for l in self.letters.range(first..) {
            if l.t >= before - SLACK_S {
                break;
            }
            let begins = match l.border {
                Border::None => false,
                Border::Pause => last < a - SLACK_S || l.t > b + SLACK_S,
                Border::Space => true,
            };
            last = l.t;
            if begins || words.is_empty() {
                words.push((Vec::new(), false));
            }
            if let Some((word, there)) = words.last_mut() {
                word.push(l.token);
                *there |= l.t >= a - SLACK_S && l.t <= b + SLACK_S;
            }
        }
        words.retain(|(_, there)| *there);
        words.into_iter().map(|(word, _)| word).collect()
    }
}

/// Both readings of a channel.
#[derive(Clone, Debug, Default)]
struct Chan {
    raw: Text,
    judged: Text,
    /// Up to when the text is judged.
    upto: f64,
    /// The stretches that the second decoder read.
    second: VecDeque<(f64, f64)>,
}

impl Chan {
    /// Where the final text had `word` last between the times (its first and its last letter), and what the first reading had there. One that is written
    /// together with other words counts when it stands nowhere by itself.
    fn first_of(&self, word: &[u8], span: (f64, f64)) -> Option<(f64, f64, First)> {
        let last = |whole| self.judged.places(word, span, whole).next_back();
        let i = last(true).or_else(|| last(false))?;
        Some(self.first_at(i, word.len()))
    }

    /// Each place where the final text has `word` between the times (its first and its last letter), and what the first reading had there, the newest first.
    fn all_of<'a>(
        &'a self,
        word: &'a [u8],
        span: (f64, f64),
    ) -> impl Iterator<Item = (f64, f64, First)> + 'a {
        let places = self.judged.places(word, span, false).rev();
        places.map(move |i| self.first_at(i, word.len()))
    }

    /// The times of the first and the last of the `n` letters of the final text from the one with the number `i` on, and what the first reading had there.
    fn first_at(&self, i: usize, n: usize) -> (f64, f64, First) {
        let l = &self.judged.letters;
        let end = i + n;
        let (a, b) = (l[i].t, l[end - 1].t);
        let after = i.checked_sub(1).map_or(f64::NEG_INFINITY, |k| l[k].t);
        let next = l.get(end).map_or(f64::INFINITY, |x| x.t);
        let there = (after, next.min(self.upto + 2.0 * SLACK_S));
        let words = self.raw.words(there, (a, b));
        let text: Vec<String> = words.iter().map(|w| decode(w)).collect();
        let read = |&(from, to): &(f64, f64)| a <= to + SLACK_S && b >= from - SLACK_S;
        let first = First {
            text: text.join(" "),
            second: self.second.iter().any(read),
        };
        (a, b, first)
    }
}

/// The marks of a card when they were last looked for.
#[derive(Clone, Debug)]
struct Looked {
    areas: Areas,
    put: [AreaPut; 2],
    marks: [AreaFirst; 2],
}

/// The two readings of the channels, for the marks of the card.
#[derive(Clone, Debug, Default)]
pub struct FirstWords {
    chans: BTreeMap<u32, Chan>,
    /// The time of the newest character of the first readings.
    now_s: f64,
    /// By the channel of the card. A card is drawn many times a second: the texts are looked through when it shows something else, or a final text came.
    looked: BTreeMap<Option<u32>, Looked>,
}

/// The digits that a field stands for, when it has cut numbers.
fn digits(s: &str) -> String {
    expand_cut_numbers(s).unwrap_or_else(|| s.to_string())
}

impl FirstWords {
    /// A character of the first reading, of a channel with a second opinion.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        if ch.is_word_cut() {
            return;
        }
        self.now_s = self.now_s.max(ch.time_s);
        let raw = &mut self.chans.entry(channel).or_default().raw;
        raw.push(ch);
        raw.forget_before(self.now_s - KEEP_S);
    }

    /// The second decoder read what `channel` sent between these times (a revision of the second opinion).
    pub fn second(&mut self, channel: u32, t_start: f64, t_end: f64) {
        self.looked.clear();
        let spans = &mut self.chans.entry(channel).or_default().second;
        spans.push_back((t_start, t_end));
    }

    /// The final text of `channel` since the last time; it is judged up to `t`.
    pub fn final_text(&mut self, channel: u32, t: f64, chars: &[DecodedChar]) {
        self.looked.clear();
        let c = self.chans.entry(channel).or_default();
        let letters = chars.iter().filter(|ch| !ch.is_word_cut());
        letters.for_each(|ch| c.judged.push(ch));
        c.upto = t;
        let old = self.now_s - KEEP_S;
        self.chans.retain(|_, c| {
            c.raw.forget_before(old);
            c.judged.forget_before(old);
            c.second.retain(|(_, end)| *end >= old);
            !(c.raw.letters.is_empty() && c.judged.letters.is_empty()) || c.upto >= old
        });
    }

    /// The marks of both areas (the run station, the caller) of the card of the channel `card` (`None`: the one card of all channels), which reads the channels
    /// `of` and shows `areas`. `put`: the values among these that the final text put there ([`crate::qso::QsoBank::put_on`]).
    pub fn of_card(
        &mut self,
        card: Option<u32>,
        areas: &Areas,
        put: [AreaPut; 2],
        of: impl Fn(u32) -> bool,
    ) -> [AreaFirst; 2] {
        // without a second opinion no final text ever makes the cards forgotten
        if self.chans.is_empty() {
            return Default::default();
        }
        let last = self.looked.get(&card);
        if let Some(l) = last.filter(|l| l.areas == *areas && l.put == put) {
            return l.marks.clone();
        }
        let marks = [
            self.of_area(&areas.run, &put[0], &of),
            self.of_area(&areas.caller, &put[1], &of),
        ];
        let looked = Looked {
            areas: areas.clone(),
            put,
            marks: marks.clone(),
        };
        self.looked.insert(card, looked);
        marks
    }

    /// The marks of an area of the card that reads the channels `of`.
    fn of_area(&self, area: &Area, put: &AreaPut, of: impl Fn(u32) -> bool) -> AreaFirst {
        let x = area.exchange.as_ref();
        let span = x.map_or((0.0, 0.0), |x| (x.t_first - AROUND_S, x.t_last + AROUND_S));
        let always = (f64::NEG_INFINITY, f64::INFINITY);
        let [call, report, field, field2] = put;
        let of_field = |put: &Option<Put>| self.mark(put.as_ref()?, span, &digits, &of);
        // everybody knows that it is 599
        let known = |put: &Put| digits(&put.value) == "599";
        AreaFirst {
            call: (call.as_ref()).and_then(|put| self.mark(put, always, &str::to_string, &of)),
            report: if report.as_ref().is_some_and(known) {
                None
            } else {
                of_field(report)
            },
            field: of_field(field),
            field2: of_field(field2),
        }
    }

    /// The mark of a value that was `put` on the card and stood in the final text between these times. `None` when the first reading said the same (`means`).
    fn mark(
        &self,
        put: &Put,
        (from_s, to_s): (f64, f64),
        means: &dyn Fn(&str) -> String,
        of: impl Fn(u32) -> bool,
    ) -> Option<First> {
        let upto = put.upto_s + SLACK_S;
        let chans: Vec<&Chan> = (self.chans.iter())
            .filter_map(|(id, c)| of(*id).then_some(c))
            .collect();
        let (word, span) = (encode_lossy(&put.value), (from_s, to_s.min(upto)));
        let found = chans.iter().filter_map(|c| c.first_of(&word, span));
        let (start, _, mut first) = found.max_by(|a, b| a.1.total_cmp(&b.1))?;
        if let Some(shown) = put.shown.as_deref() {
            // a callsign is sent more than once, and the card may have shown the first reading of any of them, also one written together with the word before
            let shown_word = encode_lossy(shown);
            let is_shown = |f: &First| means(&f.text.replace(' ', "")) == means(shown);
            let there = chans.iter().find_map(|c| {
                let had = |(a, b, f): &(f64, f64, First)| {
                    is_shown(f) || c.raw.is_over(&shown_word, (*a, *b))
                };
                c.all_of(&word, span).find(had).map(|(.., f)| f)
            });
            if let Some(there) = there {
                first = there;
                first.text = means(shown);
            }
            // read in this place or later, it is the first reading; one that ended before stood on the card from another time
            let last = |text: fn(&Chan) -> &Text| {
                let ends = chans.iter().filter_map(|c| text(c).last(&shown_word, upto));
                ends.reduce(f64::max)
            };
            let read = last(|c| &c.raw).or_else(|| last(|c| &c.judged));
            if read.is_none_or(|t| t >= start - SLACK_S) {
                first.text = means(shown);
            }
        }
        // where only the spaces differ, the first reading had these letters
        (means(&first.text.replace(' ', "")) != means(&put.value)).then_some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchtracker::ExchangeView;
    use crate::revised::place;
    use cw_core::token::encode;

    /// The characters of `text` from `t0` on, 0.2 s apart.
    fn raw(text: &str, t0: f64) -> Vec<DecodedChar> {
        let of = |(i, token)| DecodedChar::new(token, t0 + 0.2 * i as f64, 0.9);
        encode(text)
            .unwrap()
            .into_iter()
            .enumerate()
            .map(of)
            .collect()
    }

    /// What the engine makes of it when its text is judged to be `text`.
    fn judged(raw: &[DecodedChar], text: &str) -> Vec<DecodedChar> {
        let tokens: Vec<u8> = raw.iter().map(|c| c.token).collect();
        let new = encode(text).unwrap();
        let (a, b) = (raw[0].time_s, raw[raw.len() - 1].time_s);
        let at = place(raw, a, b, &tokens, &new).unwrap();
        let of = |(token, p): (u8, crate::revised::Placed)| DecodedChar::new(token, p.time_s, 1.0);
        let mut out: Vec<DecodedChar> = new.into_iter().zip(at).map(of).collect();
        // the engine ends a transmission with a space
        out.push(DecodedChar::new(SPACE, b, 1.0));
        out
    }

    fn put(value: &str, shown: Option<&str>, upto_s: f64) -> Put {
        Put {
            value: value.into(),
            shown: shown.map(str::to_string),
            upto_s,
        }
    }

    const ALWAYS: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);

    impl FirstWords {
        /// A transmission of channel 0: the first reading at `t0`, then its final text.
        fn over(&mut self, first: &str, last: &str, t0: f64) {
            let raw = raw(first, t0);
            raw.iter().for_each(|c| self.push(0, c));
            let end = raw[raw.len() - 1].time_s;
            if first != last {
                self.second(0, t0, end);
            }
            self.final_text(0, end + 1.5, &judged(&raw, last));
        }

        /// The mark of a callsign that came on a card with all that is judged so far, where `shown` was.
        fn call(&self, call: &str, shown: Option<&str>) -> Option<String> {
            let upto = self.chans.values().map(|c| c.upto).fold(0.0, f64::max);
            let put = put(call, shown, upto);
            self.mark(&put, ALWAYS, &str::to_string, |_| true)
                .map(|f| f.text)
        }
    }

    fn one(first: &str, last: &str) -> FirstWords {
        let mut w = FirstWords::default();
        w.over(first, last, 1.0);
        w
    }

    #[test]
    fn a_callsign_that_came_where_the_card_had_none_has_the_first_reading_beside_it() {
        let had = |first: &str, last: &str| one(first, last).call("DL1XYZ", None);
        assert_eq!(had("TEST DL1XYO", "TEST DL1XYZ").as_deref(), Some("DL1XYO"));
        assert_eq!(
            had("CQ L1XYZ TEST", "CQ DL1XYZ TEST").as_deref(),
            Some("L1XYZ")
        );
        // a letter too much, no letter the same, more words than one, nothing at all
        assert_eq!(had("EDL1XYZ K", "DL1XYZ K").as_deref(), Some("EDL1XYZ"));
        assert_eq!(had("CQ EEE K", "CQ DL1XYZ K").as_deref(), Some("EEE"));
        assert_eq!(
            had("CQ E L1 XYZ K", "CQ DL1XYZ K").as_deref(),
            Some("E L1 XYZ")
        );
        assert_eq!(had("CQ TEST", "CQ TEST DL1XYZ").as_deref(), Some(""));
        // the neighbours that were read right are not part of it
        assert_eq!(had("CQDL1XYOK", "CQ DL1XYZ K").as_deref(), Some("DL1XYO"));
        // only the spaces differ, or nothing does: the first reading had it
        assert_eq!(had("TESTDL1XYZ", "TEST DL1XYZ"), None);
        assert_eq!(had("DL1 XYZ TEST", "DL1XYZ TEST"), None);
        assert_eq!(had("DL1XYZ TEST", "DL1XYZ TEST"), None);
        // no text has these
        let w = one("TEST DL1XYO", "TEST DL1XYZ");
        assert_eq!(
            (w.call("DL1XYO", None), w.call("DL1?YZ", Some("DL1XYO"))),
            (None, None)
        );
        assert_eq!(w.call("", None), None);
        let first = |w: &FirstWords| w.mark(&put("DL1XYZ", None, 9.0), ALWAYS, &digits, |_| true);
        assert!(first(&w).is_some_and(|f| f.second));
        // the context is no second decoder
        let text = raw("CQ DL1XYO", 1.0);
        let mut w = FirstWords::default();
        text.iter().for_each(|c| w.push(0, c));
        assert!(first(&w).is_none(), "not judged yet");
        w.final_text(0, 4.5, &judged(&text, "CQ DL1XYZ"));
        assert!(first(&w).is_some_and(|f| f.text == "DL1XYO" && !f.second));
    }

    #[test]
    fn what_the_card_showed_stands_beside_the_callsign_that_took_its_place() {
        // the card had the last callsign that was read, another word of the same transmission or of a later one
        let w = one("P4XYM TU EK1T", "G4XYZ TU TEST");
        assert_eq!(w.call("G4XYZ", Some("EK1T")).as_deref(), Some("EK1T"));
        assert_eq!(w.call("G4XYZ", Some("P4XYM")).as_deref(), Some("P4XYM"));
        // composed of more than one reading: no text has it
        assert_eq!(w.call("G4XYZ", Some("P4XYZ")).as_deref(), Some("P4XYZ"));
        // the station before was no reading of this one, whether the first reading had it or not
        let mut w = one("OK1XYZ 5NN", "OK1XYZ 5NN");
        w.over("OK2QTE 5NN", "OK2QTH 5NN", 10.0);
        w.over("P4XYM 5NN", "G4XYZ 5NN", 20.0);
        assert_eq!(w.call("G4XYZ", Some("OK1XYZ")).as_deref(), Some("P4XYM"));
        assert_eq!(w.call("G4XYZ", Some("OK2QTH")).as_deref(), Some("P4XYM"));
        // a callsign is sent twice: the card showed the first reading of the first one, and that of the second one is right, or wrong in another way
        for (first, shown) in [
            ("DL1ABK DL1ABC", "DL1ABK"),
            ("DL1AB6 SL1NBC", "DL1AB6"),
            ("DL1AB6 SL1NBC", "SL1NBC"),
            ("DL1 ABK DL1ABC", "DL1ABK"),
        ] {
            let w = one(&format!("TEST {first} TEST"), "TEST DL1ABC DL1ABC TEST");
            assert_eq!(w.call("DL1ABC", Some(shown)).as_deref(), Some(shown));
        }
        // the card had it together with the word before, or with a letter of that; the next time it was read right
        for (first, shown) in [("CQ TEURLL1ABK", "TEURLL1ABK"), ("CQ TES00ABC", "ES00ABC")] {
            let mut w = one(first, "CQ TEST DL1ABC");
            w.over("TEST DL1ABC", "TEST DL1ABC", 10.0);
            assert_eq!(w.call("DL1ABC", Some(shown)).as_deref(), Some(shown));
            assert_eq!(w.call("DL1ABC", Some("OK1XYZ")).as_deref(), Some("OK1XYZ"));
        }
        let w = one("DL1ABK DL1ABC", "DL1ABC DL1ABC");
        assert_eq!(w.call("DL1ABC", Some("OK1XYZ")).as_deref(), Some("OK1XYZ"));
        assert_eq!(w.call("DL1ABC", None), None, "the card had none");
        // the first reading had the callsign too, but the card showed another one: the operator may have typed that
        let w = one("G4XYZ TU EK1T", "G4XYZ TU TEST");
        assert_eq!(w.call("G4XYZ", Some("EK1T")).as_deref(), Some("EK1T"));
        assert_eq!(w.call("G4XYZ", None), None);
    }

    #[test]
    fn a_mark_is_of_the_text_that_was_judged_when_the_value_came() {
        let mut w = one("CQ DL1XYO", "CQ DL1XYZ");
        let first = put("DL1XYZ", Some("DL1XYO"), 4.5);
        let mark = |w: &FirstWords, put: &Put| {
            let mark = w.mark(put, ALWAYS, &str::to_string, |_| true);
            mark.map(|f| f.text)
        };
        assert_eq!(mark(&w, &first).as_deref(), Some("DL1XYO"));
        // the next one is read right, and the one after that wrong again
        w.over("CQ DL1XYZ", "CQ DL1XYZ", 20.0);
        assert_eq!(mark(&w, &first).as_deref(), Some("DL1XYO"));
        w.over("CQ DL1XY6", "CQ DL1XYZ", 30.0);
        assert_eq!(mark(&w, &first).as_deref(), Some("DL1XYO"));
        let last = put("DL1XYZ", Some("DL1XY6"), 40.0);
        assert_eq!(mark(&w, &last).as_deref(), Some("DL1XY6"));
        // after ten minutes the text is forgotten
        w.over("CQ", "CQ", 50.0 + KEEP_S);
        assert_eq!(mark(&w, &first), None);
    }

    /// The letters of a text as a station with this speed sends them, each at its end, as the network writes them.
    fn sent(text: &str, wpm: f64, t0: f64) -> Vec<DecodedChar> {
        let mut t = t0;
        let mut out = Vec::new();
        for token in encode(text).unwrap() {
            // a letter with the pause of 3 dots before it; a word has 4 more
            let dots = |x| if x == '-' { 4 } else { 2 };
            let code = cw_core::morse::pattern(token).map(|c| c.chars().map(dots).sum());
            t += code.map_or(4, |n: u32| n + 2) as f64 * 1.2 / wpm;
            out.push(DecodedChar::new(token, t, 0.9));
        }
        out
    }

    #[test]
    fn a_long_sign_of_a_slow_station_ends_no_word_of_the_first_reading() {
        for wpm in [25.0, 17.0, 14.0, 10.0, 6.0] {
            let mut w = FirstWords::default();
            let first = sent("CQ TEST DL0ABE", wpm, 1.0);
            first.iter().for_each(|c| w.push(0, c));
            let (a, b) = (first[0].time_s, first[first.len() - 1].time_s);
            w.second(0, a, b);
            w.final_text(0, b + 1.5, &judged(&first, "CQ TEST DL0ABC"));
            let mark = w.call("DL0ABC", None);
            assert_eq!(mark.as_deref(), Some("DL0ABE"), "{wpm} WPM");
        }
        // what stands before and after the pauses is not of the callsign
        let mut w = FirstWords::default();
        let first = [raw("TEST", 1.0), raw("DL1XYO", 5.0), raw("5NN", 9.0)].concat();
        first.iter().for_each(|c| w.push(0, c));
        w.final_text(0, 12.5, &judged(&first, "TEST DL1XYZ 5NN"));
        assert_eq!(w.call("DL1XYZ", None).as_deref(), Some("DL1XYO"));
    }

    fn exchange(call: &str, report: &str, field: &str, (t_first, t_last): (f64, f64)) -> Area {
        Area {
            call: Some(call.into()),
            to: None,
            exchange: Some(ExchangeView {
                report: Some(report.into()),
                field: Some(field.into()),
                t_first,
                t_last,
                ..ExchangeView::default()
            }),
        }
    }

    #[test]
    fn a_report_and_a_field_are_looked_for_in_the_time_of_their_exchange() {
        let mark = |w: &FirstWords, area: &Area, shown: Option<&str>| {
            let field = area.exchange.as_ref().and_then(|x| x.field.as_deref());
            let marks = [None, None, Some(put(field.unwrap(), shown, 99.0)), None];
            w.of_area(area, &marks, |_| true).field.map(|f| f.text)
        };
        let area = exchange("DL1XYZ", "5NN", "14", (1.0, 3.6));
        let w = one("DL1XYZ 5NN 1E", "DL1XYZ 5NN 14");
        // the card shows cut numbers as digits
        assert_eq!(mark(&w, &area, None).as_deref(), Some("1E"));
        assert_eq!(mark(&w, &area, Some("1E")).as_deref(), Some("15"));
        // they say the same
        let w = one("DL1XYZ 5NN A4", "DL1XYZ 5NN 14");
        assert_eq!(mark(&w, &area, None), None);
        assert_eq!(mark(&w, &area, Some("A4")), None);
        // written together, in both readings
        let w = one("DL1XYZ 5NN1E", "DL1XYZ 5NN14");
        assert_eq!(mark(&w, &area, None).as_deref(), Some("1E"));
        // the same field in the exchange before says nothing of this one, and its field is no reading of this one
        let mut w = one("5NN 14", "5NN 14");
        w.over("5NN U", "5NN 14", 20.0);
        let area = exchange("OK1XYZ", "5NN", "14", (20.0, 21.2));
        assert_eq!(mark(&w, &area, None).as_deref(), Some("U"));
        w.over("5NN U", "5NN 16", 30.0);
        let area = exchange("OK1XYZ", "5NN", "16", (30.0, 31.2));
        assert_eq!(mark(&w, &area, Some("14")).as_deref(), Some("U"));
    }

    #[test]
    fn the_marks_of_an_area_are_those_of_its_channels_and_everybody_knows_the_report() {
        let w = one("DL1XYO 5NE 1U", "DL1XYZ 5NN 14");
        let area = exchange("DL1XYZ", "5NN", "14", (1.0, 3.6));
        let first = |text: &str| {
            Some(First {
                text: text.into(),
                second: true,
            })
        };
        let puts = [
            Some(put("DL1XYZ", Some("DL1XYO"), 5.1)),
            Some(put("5NN", Some("5NE"), 5.1)),
            Some(put("14", None, 5.1)),
            None,
        ];
        let marks = w.of_area(&area, &puts, |id| id == 0);
        assert_eq!((marks.call, marks.report), (first("DL1XYO"), None));
        assert_eq!((marks.field, marks.field2), (first("1U"), None));
        assert_eq!(w.of_area(&area, &puts, |id| id == 1), AreaFirst::default());
        // another report
        let w = one("DL1XYZ 55E", "DL1XYZ 559");
        let area = exchange("DL1XYZ", "559", "", (1.0, 3.0));
        let puts = [None, Some(put("559", None, 5.1)), None, None];
        let marks = w.of_area(&area, &puts, |_| true);
        assert_eq!(marks.report, first("55E"));
    }

    #[test]
    fn the_marks_of_a_card_are_looked_for_when_it_shows_something_else_or_a_final_text_came() {
        let mut w = one("CQ DL1XYO", "CQ DL1XYZ");
        let card = |call: &str| Areas {
            run: Area {
                call: Some(call.into()),
                ..Area::default()
            },
            ..Areas::default()
        };
        let mark = |w: &mut FirstWords, card: Option<u32>, areas: &Areas, put: Option<Put>| {
            let puts = [[put, None, None, None], AreaPut::default()];
            let of = |id| card.is_none_or(|c| c == id);
            let [run, caller] = w.of_card(card, areas, puts, of);
            assert_eq!(caller, AreaFirst::default());
            run.call.map(|f| f.text)
        };
        let a = card("DL1XYZ");
        let p = || Some(put("DL1XYZ", None, 9.0));
        assert_eq!(mark(&mut w, None, &a, p()).as_deref(), Some("DL1XYO"));
        assert_eq!(mark(&mut w, Some(1), &a, p()), None, "another channel");
        assert_eq!(mark(&mut w, None, &a, None), None, "the next contact");
        assert_eq!(mark(&mut w, None, &a, p()).as_deref(), Some("DL1XYO"));
        assert_eq!(w.looked.len(), 2);
        // a final text at once
        w.over("CQ DL1XY6", "CQ DL1XYZ", 6.0);
        assert_eq!(mark(&mut w, None, &a, p()).as_deref(), Some("DL1XY6"));
        // without a second opinion there is no text to look through, and nothing is kept
        let mut none = FirstWords::default();
        assert_eq!(mark(&mut none, Some(1), &a, p()), None);
        assert!(none.looked.is_empty());
    }

    #[test]
    fn what_is_kept_has_limits() {
        let mut w = FirstWords::default();
        for i in 0..20_000 {
            w.push(0, &DecodedChar::new(4, 0.02 * f64::from(i), 0.9));
        }
        assert!(w.chans[&0].raw.letters.len() <= MAX_LETTERS);
        w.over("TEST", "TEST", 5000.0);
        w.final_text(1, 5001.0, &[]);
        w.over("TEST", "TEST", 9000.0);
        assert_eq!(w.chans[&0].raw.letters.len(), 4);
        assert_eq!(w.chans[&0].judged.letters.len(), 4);
        assert!(
            !w.chans.contains_key(&1),
            "a channel that was gone long ago"
        );
    }
}
