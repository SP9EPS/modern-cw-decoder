//! What the decoder knows about texts: the character models, the list of callsigns, the last callsign, the list of ordinary words.

use super::batch::log_add;
use super::calls::{CallTree, Chances, OUT};
use super::config::SecondConfig;
use super::words::WordTree;
use cw_core::token::SPACE;
use cw_lang::{CharTable, History};
use std::sync::Arc;

/// What a reader knows about conversations: their character model, and the ordinary words, none or a list.
pub(super) struct Talk {
    pub table: Arc<CharTable>,
    pub words: Arc<WordTree>,
    /// Only in a reader for foreign conversations: the character model of the English ones.
    pub english: Option<Arc<CharTable>>,
}

/// The end of a text as the character models look at it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Past {
    own: History,
    said: History,
    english: History,
}

impl Past {
    /// The newest token.
    #[inline]
    pub fn last(self) -> u8 {
        self.own.last()
    }
}

/// The state of a word: its places in the lists, and the chances that it is a callsign of the list, the last one again, an ordinary
/// word of a conversation, or a word of one of the character models. Each has its own number: after a callsign was sent twice the last one
/// is so small that nothing would be left of it as the rest of 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Word {
    /// Node of the list of callsigns (0 = the word begins, `OUT` = not in the list).
    at: u32,
    listed: f32,
    /// Node of the last callsign on the path (0 = none).
    last: u32,
    again: f32,
    /// Node of the list of words, as `at`.
    usual_at: u32,
    usual: f32,
    /// By the model of all traffic, and by that of the conversations.
    own: f32,
    said: f32,
    /// By that of the English conversations in a foreign one.
    english: f32,
    /// What may be the word before once more.
    twice: Twice,
    /// The chance that the text is a conversation, as the words before this one tell it.
    talk: f32,
    /// How much of a report it is so far; always `Report::No` without [`SecondConfig::number_after_report`].
    report: Report,
}

/// How many letters a word has that may be sent twice; six bits a letter fill a number of 64.
const SHORTEST: usize = 3;
const LONGEST: usize = 10;

/// Whether a word is the one before it once more. All 0 without [`SecondConfig::p_twice`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Twice {
    /// The letters of the word before that are still to come, the next one lowest, and those of this word so far, the first one lowest.
    left: u64,
    now: u64,
    /// How many letters this word has so far, at most one more than [`LONGEST`].
    len: u8,
    /// The chance that it is the same word.
    p: f32,
}

impl Twice {
    /// The part of the chance when `token` comes, and the state after it inside the word.
    #[inline]
    fn next(self, token: u8, is_on: bool) -> (f32, Twice) {
        if !is_on {
            return (0.0, self);
        }
        let next = (self.left & 63) as u8;
        // the word before is over: a space has to come
        let is_next = self.p > 0.0 && (next == token || next == 0 && token == SPACE);
        let p = if is_next { self.p } else { 0.0 };
        let is_short = usize::from(self.len) < LONGEST;
        let after = Twice {
            left: if is_next { self.left >> 6 } else { 0 },
            now: match is_short {
                true => self.now | u64::from(token) << (6 * self.len),
                false => 0,
            },
            len: self.len + u8::from(usize::from(self.len) <= LONGEST),
            p,
        };
        (p, after)
    }

    /// The word that may come once more after this one, 0 = none: it is not too short or too long, and has not come twice.
    #[inline]
    fn word(self, was_twice: bool) -> u64 {
        match (SHORTEST..=LONGEST).contains(&usize::from(self.len)) && !was_twice {
            true => self.now,
            false => 0,
        }
    }
}

/// How much of a report (`5NN`, `599`, `ENN`) a word is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Report {
    #[default]
    No,
    /// The word begins,
    Begins,
    /// has the `5`,
    Five,
    /// or the `E` in place of it,
    Cut,
    /// lacks an `N`,
    LacksN,
    /// or a `9`,
    LacksNine,
    /// or is a report.
    Whole,
    /// The word begins right after a report.
    After,
}

impl Word {
    /// Whether two states have the same places in the lists after the same callsign.
    #[inline]
    pub fn same(&self, x: &Word) -> bool {
        (self.at, self.last, self.usual_at, self.report) == (x.at, x.last, x.usual_at, x.report)
            && (self.twice.left, self.twice.now) == (x.twice.left, x.twice.now)
            && (self.twice.p > 0.0) == (x.twice.p > 0.0)
    }
}

/// The knowledge about texts for one clip. A text is a conversation or other traffic, and its words tell which: each has its own
/// chances of a callsign and its own character model.
pub(super) struct Language<'a> {
    table: &'a CharTable,
    calls: &'a CallTree,
    chances: &'a Chances,
    talk: Option<&'a Talk>,
    /// The chances of a callsign of the list and of the last one again in other traffic, and in a conversation.
    p_list: [f32; 2],
    p_rep: [f32; 2],
    /// Those of an ordinary word in a conversation, of a conversation, and of a new start with it at a word.
    p_word: f32,
    /// In a foreign conversation: the share of the English model, and the chance of the word before once more.
    p_english: f32,
    p_twice: f32,
    p_talk: f32,
    p_turn: f32,
    /// The tokens `5`, `E`, `N`, `9` when the word after a report is a number.
    report: Option<[u8; 4]>,
}

/// The chance of something when a text is a conversation with the chance `talk`: `p` = that in other traffic, and in a conversation.
#[inline]
fn both(talk: f32, p: [f32; 2]) -> f32 {
    (1.0 - talk) * p[0] + talk * p[1]
}

impl<'a> Language<'a> {
    /// `chances` = those of the callsigns of the list; without them every one is equally likely. `talk` = what is known about conversations;
    /// without it there are none.
    pub fn new(
        table: &'a CharTable,
        calls: &'a CallTree,
        chances: Option<&'a Chances>,
        talk: Option<&'a Talk>,
        cfg: &SecondConfig,
    ) -> Language<'a> {
        let listed = [cfg.p_list, cfg.talk_list].map(|p| p as f32);
        let foreign = |p: f64| match talk {
            Some(t) if t.english.is_some() => p as f32,
            _ => 0.0,
        };
        Language {
            table,
            calls,
            chances: chances.unwrap_or(calls.equal()),
            talk,
            p_list: if calls.is_empty() { [0.0; 2] } else { listed },
            p_rep: [cfg.p_rep, cfg.talk_rep].map(|p| p as f32),
            p_word: match talk {
                Some(t) if !t.words.is_empty() => cfg.p_word as f32,
                _ => 0.0,
            },
            p_english: foreign(cfg.p_english),
            p_twice: foreign(cfg.p_twice),
            p_talk: talk.map_or(0.0, |_| cfg.p_talk as f32),
            p_turn: cfg.p_turn as f32,
            report: (cfg.number_after_report)
                .then(|| cw_core::token::encode_lossy("5EN9").try_into().ok())
                .flatten(),
        }
    }

    /// How much of a report a word is that was `x` and goes on with `token`; the next word after a space.
    #[inline]
    fn report_after(&self, x: Report, token: u8) -> Report {
        let Some([five, e, n, nine]) = self.report else {
            return Report::No;
        };
        match x {
            Report::Whole if token == SPACE => Report::After,
            _ if token == SPACE => Report::Begins,
            Report::Begins | Report::After if token == five => Report::Five,
            Report::Begins | Report::After if token == e => Report::Cut,
            Report::Five if token == nine => Report::LacksNine,
            Report::Five | Report::Cut if token == n => Report::LacksN,
            Report::LacksN if token == n => Report::Whole,
            Report::LacksNine if token == nine => Report::Whole,
            _ => Report::No,
        }
    }

    /// The history at the start of a transmission.
    #[inline]
    pub fn begin(&self) -> Past {
        Past {
            own: self.table.start(),
            said: self.talk.map_or(History::default(), |t| t.table.start()),
            english: (self.english()).map_or(History::default(), CharTable::start),
        }
    }

    /// The model of English conversations, where a word may come from it.
    #[inline]
    fn english(&self) -> Option<&'a CharTable> {
        let table = self.talk?.english.as_deref();
        table.filter(|_| self.p_english > 0.0)
    }

    /// `ln P(token | history)` of the character models alone, each with its share in the word `x`.
    #[inline]
    pub fn letters(&self, history: Past, x: &Word, token: u8) -> f32 {
        let own = self.table.ln_p(history.own, token);
        match self.talk {
            Some(t) if x.own + x.said > 0.0 => {
                let said = t.table.ln_p(history.said, token);
                let sum = x.own * own.exp() + x.said * said.exp();
                match self.english() {
                    Some(english) => {
                        let english = x.english * english.ln_p(history.english, token).exp();
                        ((sum + english) / (x.own + x.said + x.english)).ln()
                    }
                    None => (sum / (x.own + x.said)).ln(),
                }
            }
            _ => own,
        }
    }

    /// `ln P` of a whole word, with the space after it, that is no callsign of the list: by the character models and the ordinary words.
    /// `x` = the state at its start.
    pub fn own(&self, history: Past, x: &Word, word: &[u8]) -> f32 {
        // from its share on, so that the sum is the same with and without the conversations
        let by = |rest: f32, table: &CharTable, start: History| {
            let (mut sum, mut h) = (rest.ln(), start);
            for &t in word.iter().chain(&[SPACE]) {
                sum += table.ln_p(h, t);
                h = table.then(h, t);
            }
            sum
        };
        let rest = (1.0 - x.talk) * (1.0 - self.p_list[0]);
        let own = by(rest, self.table, history.own);
        let Some(talk) = self.talk else {
            return own;
        };
        let rest = x.talk * (1.0 - self.p_list[1] - self.p_word);
        let said = by(rest * (1.0 - self.p_english), &talk.table, history.said);
        let english = self.english().map_or(f32::NEG_INFINITY, |t| {
            by(rest * self.p_english, t, history.english)
        });
        let usual = (x.talk * self.p_word).ln() + talk.words.ln_p(word);
        [said, english, usual]
            .into_iter()
            .filter(|s| *s > f32::NEG_INFINITY)
            .fold(own, log_add)
    }

    /// `ln P` of a callsign of the list, with the end of the word after it; none without it in the list. `x` = the state at its start.
    pub fn listed(&self, x: &Word, call: &[u8]) -> f32 {
        let (mut sum, mut k) = (x.listed.ln(), 0);
        for &t in call {
            k = self.calls.step(k, t);
            if k == OUT {
                return f32::NEG_INFINITY;
            }
            sum += self.chances.step(k).ln();
        }
        sum + self.chances.ends(k).ln()
    }

    /// `ln P` of a text (tokens) with the space after its last word, wherever it is from.
    pub fn text(&self, text: &[u8]) -> f32 {
        let start = text.iter().take_while(|t| **t == SPACE).count();
        let end = text.iter().rposition(|t| *t != SPACE).map_or(0, |i| i + 1);
        let words = text.get(start..end).unwrap_or_default();
        let (mut sum, mut x, mut h) = (0.0, self.start(), self.begin());
        for &t in words.iter().chain(&[SPACE]) {
            let (p, word, history) = self.next(h, x, t);
            (sum, x, h) = (sum + p, word, history);
        }
        sum
    }

    /// The chance that a word repeats a certain callsign that was sent before it. `x` = the state at its start.
    pub fn again(&self, x: &Word) -> f32 {
        if x.report == Report::After {
            return 0.0;
        }
        both(x.talk, self.p_rep)
    }

    /// The start of a word at the start of a transmission.
    #[inline]
    pub fn start(&self) -> Word {
        let begins = self.report_after(Report::No, SPACE);
        self.word_after(0, self.p_talk, begins, 0)
    }

    /// The start of a word after the callsign `last` (0 = none) in a text that is a conversation with the chance `talk`.
    /// A number after a `report` is neither that callsign nor one of the list. `before` = the word before when it may come once more ([`Twice::word`]).
    #[inline]
    fn word_after(&self, last: u32, talk: f32, report: Report, before: u64) -> Word {
        let is_number = report == Report::After;
        let p_list = if is_number { [0.0; 2] } else { self.p_list };
        let p_rep = match last {
            0 => [0.0; 2],
            _ if is_number => [0.0; 2],
            _ => self.p_rep,
        };
        let p_twice = if before > 0 { self.p_twice } else { 0.0 };
        let rest = [
            1.0 - p_list[0] - p_rep[0],
            1.0 - p_list[1] - p_rep[1] - self.p_word - p_twice,
        ];
        Word {
            at: 0,
            listed: both(talk, p_list),
            last,
            again: both(talk, p_rep),
            usual_at: if self.p_word > 0.0 { 0 } else { OUT },
            usual: talk * self.p_word,
            own: (1.0 - talk) * rest[0],
            said: talk * rest[1] * (1.0 - self.p_english),
            english: talk * rest[1] * self.p_english,
            twice: Twice {
                left: before,
                p: talk * p_twice,
                ..Twice::default()
            },
            talk,
            report,
        }
    }

    /// `ln P` of the next token when the word is from one of the lists, repeats the last callsign or comes from a character model, the
    /// state of the word after it (of the next word after a space), and the history after it.
    #[inline]
    pub fn next(&self, history: Past, x: Word, token: u8) -> (f32, Word, Past) {
        let end = token == SPACE;
        let (to, chance) = if x.at == OUT || self.calls.is_empty() {
            (OUT, 0.0)
        } else if end {
            (0, self.chances.ends(x.at))
        } else {
            match self.calls.step(x.at, token) {
                OUT => (OUT, 0.0),
                to => (to, self.chances.step(to)),
            }
        };
        let same = x.again > 0.0
            && if end {
                x.at == x.last
            } else {
                to != OUT && self.calls.leads(to, x.last)
            };
        let (listed, again) = (x.listed * chance, if same { x.again } else { 0.0 });
        let (letter, own_history) = self.table.step(history.own, token);
        let own = x.own * letter;
        let mut p = listed + again + own;
        let (mut usual_at, mut usual, mut said) = (OUT, 0.0, 0.0);
        let (mut said_history, mut english_history) = (history.said, history.english);
        let mut english = 0.0;
        if let Some(talk) = self.talk {
            if x.usual_at != OUT {
                let (to, chance) = talk.words.next(x.usual_at, token);
                (usual_at, usual) = (to, x.usual * chance);
            }
            let (letter, h) = talk.table.step(history.said, token);
            (said, said_history) = (x.said * letter, h);
            p += usual + said;
            if let Some(table) = self.english() {
                let (letter, h) = table.step(history.english, token);
                (english, english_history) = (x.english * letter, h);
                p += english;
            }
        }
        let (again_word, twice) = x.twice.next(token, self.p_twice > 0.0);
        p += again_word;
        let p = p.max(f32::MIN_POSITIVE);
        let report = self.report_after(x.report, token);
        let after = if end {
            let last = if chance > 0.0 { x.at } else { x.last };
            let talk = match self.talk {
                Some(_) => {
                    self.is_talk(&x, [listed, again, usual + said + english + again_word], p)
                }
                None => 0.0,
            };
            self.word_after(last, talk, report, x.twice.word(again_word > 0.0))
        } else {
            Word {
                at: to,
                listed: listed / p,
                last: x.last,
                again: again / p,
                usual_at,
                usual: usual / p,
                own: own / p,
                said: said / p,
                english: english / p,
                twice: Twice {
                    p: twice.p / p,
                    ..twice
                },
                talk: x.talk,
                report,
            }
        };
        let history = Past {
            own: own_history,
            said: said_history,
            english: english_history,
        };
        (p.ln(), after, history)
    }

    /// The chance that a text is a conversation after the word `x`, which was a callsign of the list, the last one again, or a word that only
    /// a conversation has with the chances `parts` of all, `p`.
    #[inline]
    fn is_talk(&self, x: &Word, parts: [f32; 3], p: f32) -> f32 {
        // how much of a callsign belongs to a conversation does not change inside the word
        let share = |p: [f32; 2]| x.talk * p[1] / both(x.talk, p).max(f32::MIN_POSITIVE);
        let [listed, again, talk] = parts;
        let sum = listed * share(self.p_list) + again * share(self.p_rep) + talk;
        both(self.p_turn, [(sum / p).min(1.0), self.p_talk])
    }
}

#[cfg(test)]
mod tests {
    use super::super::code::tokens;
    use super::*;

    fn read(l: &Language, text: &str) -> (f32, Word) {
        let (mut sum, mut w, mut h) = (0.0, l.start(), l.begin());
        let mut row = cw_core::token::encode(text).unwrap();
        if text.ends_with(' ') {
            row.push(SPACE);
        }
        for t in row {
            let (p, next, after) = l.next(h, w, t);
            (sum, w, h) = (sum + p, next, after);
        }
        (sum, w)
    }

    #[test]
    fn a_callsign_of_the_list_is_more_likely_than_another_one() {
        let (table, calls) = (
            CharTable::every_letter(),
            CallTree::new(["K1ABC", "DL2XYZ"]),
        );
        let (with, none) = (SecondConfig::default(), CallTree::default());
        let l = Language::new(&table, &calls, None, None, &with);
        let without = Language::new(&table, &none, None, None, &with);
        let gain = |s: &str| read(&l, s).0 - read(&without, s).0;
        assert!(gain("K1ABC ") > 5.0, "{}", gain("K1ABC "));
        // a word that is not in the list costs what the chance of the list takes away
        assert!((gain("N9QQQ ") - 0.7f32.ln()).abs() < 1e-4);
        // without the list the letters are those of the character model
        let (p, _, _) = without.next(without.begin(), without.start(), 7);
        assert!((p - table.ln_p(table.start(), 7)).abs() < 1e-6);
    }

    /// T67.46a: `9TT` right after the report stays a number, also with a callsign in the list that is one letter more (`E9TT`, invented).
    #[test]
    fn the_word_after_a_report_is_a_number_and_no_callsign_of_the_list() {
        let table = CharTable::every_letter();
        let calls = CallTree::new(["K1ABC", "E9TT"]);
        let off = SecondConfig::default();
        let on = SecondConfig {
            number_after_report: true,
            ..off.clone()
        };
        let [off, on] = [&off, &on].map(|c| Language::new(&table, &calls, None, None, c));
        // how much more likely the callsign is than its letters alone
        let none = CallTree::default();
        let letters = read(
            &Language::new(&table, &none, None, None, &SecondConfig::default()),
            "E9TT ",
        )
        .0;
        let gain = |l: &Language, before: &str| {
            read(l, &format!("{before}E9TT ")).0 - read(l, before).0 - letters
        };
        for report in ["5NN ", "K1ABC 599 ", "5NN 9 ENN ", "E9TT 5NN "] {
            assert!(gain(&off, report) > 5.0, "{report}");
            assert!(gain(&on, report).abs() < 1e-3, "{report}");
            // the sum over all tokens stays 1
            let (_, x) = read(&on, report);
            let h = on.begin();
            let sum: f32 = (0..cw_core::consts::VOCAB as u8)
                .map(|t| on.next(h, x, t).0.exp())
                .sum();
            assert!((sum - 1.0).abs() < 1e-3, "{report} {sum}");
            // a sign that lost its start is not looked for either
            let word = cw_core::token::encode("E9TT").unwrap();
            assert_eq!(on.listed(&x, &word), f32::NEG_INFINITY);
            let y = read(&off, report).1;
            assert!(on.again(&x) == 0.0 && off.again(&y) > 0.0);
        }
        // everywhere else the callsign is as likely as before: only the word right after a whole report is a number
        for before in ["", "DE ", "5NN 9 ", "5N ", "59 ", "5NNN ", "N5NN ", "5NN5 "] {
            assert!(
                (gain(&on, before) - gain(&off, before)).abs() < 1e-3,
                "{before}"
            );
        }
        // two texts with another past of a report have another future
        let [a, b] = ["5NN ", "9NN "].map(|t| read(&on, t).1);
        assert!(!a.same(&b));
    }

    #[test]
    fn the_last_callsign_is_likely_to_come_again() {
        let (table, calls) = (
            CharTable::every_letter(),
            CallTree::new(["K1ABC", "K1ABD", "DL2XYZ"]),
        );
        let l = Language::new(&table, &calls, None, None, &SecondConfig::default());
        let after = read(&l, "DL2XYZ ").1;
        assert!(after.last > 0 && (after.again - 0.1).abs() < 1e-6);
        let d = tokens("D").unwrap()[0];
        let h = l.begin();
        assert!(l.next(h, after, d).0 > l.next(h, l.start(), d).0);
        // the same callsign with something behind it: neither in the list nor the last one, the character model alone
        let bare = CallTree::default();
        let without = Language::new(&table, &bare, None, None, &SecondConfig::default());
        let more = |l: &Language| read(l, "DL2XYZ DL2XYZ/P ").0 - read(l, "DL2XYZ ").0;
        let (with, alone) = (more(&l), more(&without));
        assert!((with - alone - 0.6f32.ln()).abs() < 1e-3, "{with} {alone}");
        // words that are no callsigns do not change it
        let later = read(&l, "DL2XYZ TU ").1;
        assert!(later.same(&after) && !later.same(&l.start()));
    }

    /// The character model of a few texts, with the share 0.05 of every letter.
    fn model(texts: &[&str]) -> CharTable {
        let mut model = cw_lang::NgramModel::new();
        for text in texts {
            model.train(&cw_core::token::encode(text).unwrap());
        }
        CharTable::witten_bell(&model, 0.05).unwrap()
    }

    /// What is known about conversations when they are made of these texts and words.
    fn talk(texts: &[&str], words: &[&str]) -> Talk {
        let table = model(texts);
        let words = WordTree::new(words.iter().copied(), &table, 0.5);
        Talk {
            table: Arc::new(table),
            words: Arc::new(words),
            english: None,
        }
    }

    #[test]
    fn an_ordinary_word_of_the_list_is_more_likely_than_another_one() {
        let (table, calls) = (CharTable::every_letter(), CallTree::new(["K1ABC"]));
        let cfg = SecondConfig {
            p_talk: 1.0,
            ..SecondConfig::default()
        };
        let every = |words: &[&str]| Talk {
            table: Arc::new(CharTable::every_letter()),
            words: Arc::new(WordTree::new(words.iter().copied(), &table, 0.5)),
            english: None,
        };
        let (some, none) = (every(&["ANTENNA", "RIG", "K1ABC"]), every(&[]));
        let l = Language::new(&table, &calls, None, Some(&some), &cfg);
        let without = Language::new(&table, &calls, None, Some(&none), &cfg);
        let gain = |s: &str| read(&l, s).0 - read(&without, s).0;
        assert!(gain("ANTENNA ") > 8.0, "{}", gain("ANTENNA "));
        // a word that is not in the list costs what the chance of the list takes away
        let cost = (0.68f32 / 0.88).ln();
        assert!((gain("ANTENNAS ") - cost).abs() < 1e-3);
        // a callsign that is in both lists is one: it may come again
        let after = read(&l, "K1ABC ").1;
        assert!(after.last > 0 && after.again > 0.0);
    }

    #[test]
    fn the_words_tell_whether_a_text_is_a_conversation() {
        let calls = CallTree::new(["K1ABC"]);
        let table = model(&["CQ TEST", "5NN 14", "TU QRZ"]);
        let talk = talk(&["MY RIG IS HOMEMADE", "THE WX IS FINE"], &["RIG", "WX"]);
        let cfg = SecondConfig::default();
        let l = Language::new(&table, &calls, None, Some(&talk), &cfg);
        let chance = |s: &str| read(&l, s).1.talk;
        assert!((chance("") - 0.7).abs() < 1e-6);
        for (text, is) in [("THE WX ", true), ("5NN 14 ", false), ("RIG ", true)] {
            let c = chance(text);
            assert!(if is { c > 0.9 } else { c < 0.3 }, "{text}: {c}");
        }
        // a callsign is a little more likely in other traffic, and the text may change
        assert!(chance("K1ABC ") < 0.7 && chance("K1ABC K1ABC ") < chance("K1ABC "));
        assert!(chance("5NN 14 THE WX IS FINE ") > 0.9);
        // inside a word nothing changes
        assert!((chance("THE WX I") - chance("THE WX ")).abs() < 1e-6);
        // a text is about as likely as in the reader that knows its kind alone
        let sure = |p_talk: f64| SecondConfig {
            p_talk,
            p_turn: 0.0,
            ..SecondConfig::default()
        };
        for (text, is) in [("MY RIG IS HOMEMADE ", 1.0), ("CQ TEST K1ABC ", 0.0)] {
            let cfg = sure(is);
            let best = Language::new(&table, &calls, None, Some(&talk), &cfg);
            let cost = read(&best, text).0 - read(&l, text).0;
            assert!((-0.1..1.6).contains(&cost), "{text}: {cost}");
        }
        // words that stand apart are more likely than the same letters in one word
        let text = |s: &str| l.text(&cw_core::token::encode(s).unwrap());
        assert!(text("MY RIG IS HOMEMADE") > text("MYRIG ISHOMEMADE") + 5.0);
        // other traffic alone: as without conversations
        let (cfg, bare) = (sure(0.0), SecondConfig::default());
        let other = Language::new(&table, &calls, None, Some(&talk), &cfg);
        let bare = Language::new(&table, &calls, None, None, &bare);
        let text = "CQ K1ABC K1ABC THE RIG ";
        assert!((read(&other, text).0 - read(&bare, text).0).abs() < 1e-5);
    }

    #[test]
    fn a_whole_word_has_the_chance_of_its_letters() {
        let calls = CallTree::new(["K1ABC", "DL2XYZ"]);
        let table = model(&["CQ TEST", "5NN 14", "TU QRZ"]);
        let texts = ["MY RIG IS HOMEMADE", "THE WX IS FINE"];
        let [some, none] = [&["RIG", "WX"][..], &[]].map(|words| talk(&texts, words));
        let cfg = SecondConfig::default();
        for talk in [None, Some(&some), Some(&none)] {
            let l = Language::new(&table, &calls, None, talk, &cfg);
            for before in ["", "THE WX ", "5NN "] {
                let (mut x, mut h) = (l.start(), l.begin());
                for t in cw_core::token::encode(before).unwrap() {
                    (_, x, h) = l.next(h, x, t);
                }
                if before.ends_with(' ') {
                    (_, x, h) = l.next(h, x, SPACE);
                }
                let whole = |word: &str| {
                    let row = tokens(word).unwrap();
                    let own = l.own(h, &x, &row);
                    let (mut sum, mut w, mut past) = (0.0, x, h);
                    for t in row.into_iter().chain([SPACE]) {
                        let (p, next, after) = l.next(past, w, t);
                        (sum, w, past) = (sum + p, next, after);
                    }
                    (own, sum)
                };
                for word in ["RIG", "RIGS", "14", "QRZ"] {
                    let (own, sum) = whole(word);
                    assert!((own - sum).abs() < 1e-3, "{before}{word}: {own} {sum}");
                    if before.is_empty() {
                        let row = tokens(word).unwrap();
                        let spaced = [&[SPACE][..], &row, &[SPACE; 2]].concat();
                        assert_eq!((l.text(&row), l.text(&spaced)), (sum, sum));
                    }
                }
                // of a callsign of the list there is more than the letters
                let (own, sum) = whole("K1ABC");
                let listed = l.listed(&x, &tokens("K1ABC").unwrap());
                assert!((log_add(own, listed) - sum).abs() < 1e-3);
                assert_eq!(l.listed(&x, &tokens("K1AB").unwrap()), f32::NEG_INFINITY);
                // the end of a text costs nothing after letters that are in no list
                let (_, w, past) = l.next(h, x, tokens("Z").unwrap()[0]);
                let end = l.next(past, w, SPACE).0 - l.letters(past, &w, SPACE);
                assert!(end.abs() < 1e-3, "{end}");
            }
        }
    }

    #[test]
    fn the_chances_of_all_tokens_sum_to_one() {
        let calls = CallTree::new(["K1ABC", "K1AB", "DL2XYZ"]);
        let table = model(&["CQ TEST K1ABC", "5NN 14", "TU QRZ"]);
        let texts = ["MY KEY IS NEW", "DX KEYER"];
        let [some, none] = [&["KEY", "KEYER", "DX"][..], &[]].map(|words| talk(&texts, words));
        let cfg = SecondConfig::default();
        for talk in [None, Some(&some), Some(&none)] {
            let l = Language::new(&table, &calls, None, talk, &cfg);
            for text in [
                "",
                "K",
                "KEY",
                "K1AB",
                "DX ",
                "K1ABC K1",
                "DL2XYZ KEYER DL2",
            ] {
                let (_, w) = read(&l, text);
                let mut h = l.begin();
                let mut x = l.start();
                for t in cw_core::token::encode(text).unwrap() {
                    (_, x, h) = l.next(h, x, t);
                }
                if text.ends_with(' ') {
                    (_, x, h) = l.next(h, x, SPACE);
                }
                assert_eq!(x, w);
                let sum: f32 = (1..=47).map(|t| l.next(h, x, t).0.exp()).sum();
                assert!((sum - 1.0).abs() < 1e-4, "{text}: {sum}");
            }
        }
    }

    /// A reader of a foreign conversation (Polish, a little of it) with these settings.
    fn abroad(cfg: SecondConfig) -> impl Fn(&str) -> (f32, Word, Past) {
        let calls = CallTree::new(["K1ABC", "DL2XYZ"]);
        let table = model(&["CQ TEST K1ABC", "5NN 14", "TU QRZ"]);
        let mut talk = talk(&["IMIE MOJE JEST", "POGODA DZISIAJ"], &["RIG", "WX"]);
        talk.english = Some(Arc::new(model(&["NAME IS JOHN", "QTH LONDON"])));
        move |text| {
            let l = Language::new(&table, &calls, None, Some(&talk), &cfg);
            let (sum, x) = read(&l, text);
            let mut h = l.begin();
            let mut w = l.start();
            for t in row_of(text) {
                (_, w, h) = l.next(h, w, t);
            }
            assert_eq!(w, x);
            let all: f32 = (1..=47).map(|t| l.next(h, x, t).0.exp()).sum();
            assert!((all - 1.0).abs() < 1e-4, "{text}: {all}");
            // a whole word has the chance of its letters; what is left for the word before once more is not looked at there
            if x.at == 0 && x.usual_at == 0 {
                let word = tokens("JOHNS").unwrap();
                let own = l.own(h, &x, &word);
                let whole = read(&l, &format!("{text}JOHNS ")).0 - sum;
                assert!(
                    (-0.001..0.08).contains(&(own - whole)),
                    "{text}: {own} {whole}"
                );
            }
            (sum, x, h)
        }
    }

    /// The tokens of a text with the space at its end.
    fn row_of(text: &str) -> Vec<u8> {
        let mut row = cw_core::token::encode(text).unwrap();
        row.extend(text.ends_with(' ').then_some(SPACE));
        row
    }

    #[test]
    fn a_word_of_a_foreign_conversation_may_be_an_english_one() {
        let of = |p_english: f64| {
            abroad(SecondConfig {
                p_english,
                ..SecondConfig::default()
            })
        };
        let (off, on) = (of(0.0), of(0.2));
        let gain = |s: &str| on(s).0 - off(s).0;
        assert!(gain("JOHN ") > 2.0, "{}", gain("JOHN "));
        assert!(gain("IMIE JOHN LONDON ") > 4.0);
        // a word of the language itself costs the share of the English model, no more
        let cost = gain("POGODA ");
        assert!((0.79f32.ln()..=0.0).contains(&cost), "{cost}");
        for text in [
            "",
            "J",
            "JOH",
            "IMIE ",
            "K1AB",
            "K1ABC ",
            "NAME IS JOHN LON",
        ] {
            on(text);
        }
    }

    #[test]
    fn a_word_of_a_foreign_conversation_may_come_twice_and_no_more() {
        let of = |p_twice: f64| {
            abroad(SecondConfig {
                p_twice,
                ..SecondConfig::default()
            })
        };
        let (off, on) = (of(0.0), of(0.03));
        let more = |before: &str, word: &str| {
            let of = |read: &dyn Fn(&str) -> (f32, Word, Past)| {
                read(&format!("{before}{word}")).0 - read(before).0
            };
            of(&on) - of(&off)
        };
        assert!(more("ZENEK ", "ZENEK ") > 5.0);
        assert!(more("IMIE ZENEK ", "ZENEK ") > 5.0);
        // (what comes twice is of a conversation: its model counts more from there on)
        assert!(
            (-1.0..0.0).contains(&more("ZENEK ZENEK ", "ZENEK ")),
            "not a third time"
        );
        // not at first, not a longer or another one, and not a short or a very long one
        for (before, word) in [
            ("", "ZENEK "),
            ("ZENEK ", "ZENEKA "),
            ("ZENEK ", "ZEN "),
            ("ZENEK JEST ", "ZENEK "),
            ("UL ", "UL "),
            ("KRZYZANOWICE ", "KRZYZANOWICE "),
        ] {
            let more = more(before, word);
            assert!((-0.1..=0.01).contains(&more), "{before}{word}: {more}");
        }
        assert!(more("ABCDEFGHIJ ", "ABCDEFGHIJ ") > 5.0);
        for text in [
            "ZENEK ZEN",
            "ZENEK ZENEK",
            "ZENEK X",
            "ABCDEFGHIJ ABCDEFGHIJ",
        ] {
            on(text);
        }
    }

    /// In a conversation in English nothing changes to the last bit, whatever the settings are, and in a foreign one nothing while they are 0.
    #[test]
    fn an_english_conversation_does_not_know_the_rules_of_the_foreign_ones() {
        let calls = CallTree::new(["K1ABC", "DL2XYZ"]);
        let table = model(&["CQ TEST K1ABC", "5NN 14"]);
        let english = talk(&["NAME IS JOHN", "QTH LONDON"], &["RIG", "WX"]);
        let mut foreign = talk(&["NAME IS JOHN", "QTH LONDON"], &["RIG", "WX"]);
        foreign.english = Some(Arc::new(model(&["TNX FER CALL"])));
        let off = SecondConfig::default();
        let on = SecondConfig {
            p_english: 0.2,
            p_twice: 0.03,
            ..off.clone()
        };
        let text = "NAME JOHN JOHN DE K1ABC K1ABC WX LONDON ";
        let bits = |cfg, talk| {
            let l = Language::new(&table, &calls, None, Some(talk), cfg);
            read(&l, text).0.to_bits()
        };
        let today = bits(&off, &english);
        assert_eq!(bits(&on, &english), today);
        assert_eq!(bits(&off, &foreign), today);
        assert_ne!(bits(&on, &foreign), today);
    }
}
