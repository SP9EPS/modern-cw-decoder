//! Is it the station the radio was sent to (FUNC2.8)? A few seconds after a tuning the text of the frequency says so, or says that another
//! station is there, or that nobody is. A pure function of the characters read after the tuning; it moves nothing by itself.
//!
//! The callsign the Radar holds for a channel is no evidence: the row moves with its track when the radio is tuned.

use crate::exchange::is_report;
use crate::over::PARAGRAPH_GAP_S;
use crate::words::{classify, WordKind, CALL_MIN_CONF};
use cw_core::decoder::DecodedChar;
use cw_core::token::{token_str, SPACE};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A channel this close to the listening tone is the one the radio was sent to, Hz.
pub const NEAR_TONE_HZ: f64 = 100.0;
/// What is read this soon after the radio confirmed the tuning does not count: the tracks still move, seconds.
pub const SETTLE_S: f64 = 1.0;
/// So many seconds of listening without a character are silence, and with text but no evidence "not known".
pub const SILENCE_S: f64 = 10.0;
/// The result can still get better until this long after the tuning, seconds.
pub const WATCH_S: f64 = 60.0;
/// A step of the clock longer than this is not listening (the program stood still), seconds.
const MAX_STEP_S: f64 = 2.0;
/// So many other stations answered by the target in front of the operator make it besieged.
pub const BESIEGED_AFTER: usize = 2;
/// The words of a channel that are kept.
const MAX_WORDS: usize = 16;

/// What is known of the station on the frequency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Too early to say.
    Checking,
    /// The callsign of the target was read.
    Target,
    /// Another station names itself there.
    Other(String),
    /// Nobody was read.
    Silence,
    /// There is text, but it does not say who sends it.
    Unknown,
}

impl Verdict {
    /// The word of the session log.
    pub fn as_str(&self) -> &'static str {
        match self {
            Verdict::Checking => "checking",
            Verdict::Target => "target",
            Verdict::Other(_) => "other",
            Verdict::Silence => "silence",
            Verdict::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug)]
struct Word {
    text: String,
    sure: bool,
    t_start: f64,
    t_end: f64,
    /// The first word after the tuning: what stood before it was not read.
    cut: bool,
    judged: bool,
}

#[derive(Clone, Debug, Default)]
struct Line {
    words: VecDeque<Word>,
    open: Option<Word>,
}

/// The check of one tuning.
#[derive(Clone, Debug)]
pub struct TuneCheck {
    call: String,
    since_s: f64,
    now_s: f64,
    listened_s: f64,
    any_text: bool,
    lines: BTreeMap<u32, Line>,
    target: bool,
    other: Option<String>,
    /// How often each callsign was read (not as the one that is answered).
    read: BTreeMap<String, u32>,
    /// The operator has transmitted since the tuning.
    sent: bool,
    /// The stations the frequency answered since the tuning.
    answered: BTreeSet<String>,
}

/// A callsign without the parts beside it (`DL1ABC` of `DL1ABC/P`): the longest part.
pub(crate) fn base(call: &str) -> &str {
    call.split('/')
        .rev()
        .max_by_key(|p| p.len())
        .unwrap_or(call)
}

/// A torn reading: a part of `whole`, or a word that no callsign looks like (its only digit stands first).
fn is_piece(text: &str, whole: &str) -> bool {
    whole.contains(text) || !text.chars().skip(1).any(|c| c.is_ascii_digit())
}

/// A report with any figures (`559`, `5NN`), also run together with the number after it (`5NN15`).
fn is_any_report(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() >= 3
        && b.iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'N' | b'T' | b'A' | b'E'))
        && (matches!(b[0], b'1'..=b'5') || is_report(&w[..3]))
        && b[1..3].iter().all(|c| matches!(c, b'1'..=b'9' | b'N'))
}

/// What a callsign does in its transmission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// The station that sends says it is itself: beside `CQ` or `TEST`, or after `DE`.
    Sender,
    /// The one that is called or answered: before a report or before `DE`.
    Addressed,
    /// Alone.
    Alone,
}

/// The role of the word `i` of a line, or `None` while what follows it can still change it.
fn role_of(line: &Line, i: usize, now_s: f64) -> Option<Role> {
    let words = &line.words;
    let near = |a: &Word, b: &Word| b.t_start - a.t_end <= PARAGRAPH_GAP_S;
    let text = words[i].text.as_str();
    // back over what a station says before its callsign: `CQ TEST DE X X`; a word before `TEST` may be whose the `TEST` is
    let mut named = false;
    let mut test = false;
    let mut k = i;
    while k > 0 && near(&words[k - 1], &words[k]) {
        k -= 1;
        match words[k].text.as_str() {
            "CQ" | "DE" => {
                named = true;
                break;
            }
            // the start of the line can be missing, with the callsign before the `TEST`
            "TEST" => test = !words[k].cut,
            t if t == text => {}
            // what is left of a `CQ` that had begun before the tuning
            "Q" | "NQ" | "EQ" if k <= 1 => {
                named = true;
                break;
            }
            t => {
                if classify(t) != WordKind::Proc {
                    test = false;
                }
                break;
            }
        }
    }
    if named {
        // `CQ` and `DE` say it whatever follows
        return Some(Role::Sender);
    }
    // forward over repeats and the small words, to the word that decides
    let mut marker = false;
    let mut j = i;
    let addressed = loop {
        let Some(n) = words.get(j + 1) else {
            // it is still being sent, or may still come
            if line.open.is_some() || now_s.max(words[j].t_end) - words[j].t_end <= PARAGRAPH_GAP_S
            {
                return None;
            }
            break false;
        };
        if !near(&words[j], n) {
            break false;
        }
        j += 1;
        match n.text.as_str() {
            t if t == text => {}
            t if is_marker(t) => marker = true,
            "DE" if marker => {}
            "DE" => break true,
            "UR" | "RST" | "R" => {}
            t if is_any_report(t) => break !marker,
            t => {
                // `S52X TEST DL1ABC`: the `TEST` is of the one after it, also when that one is torn
                if classify(t) != WordKind::Proc {
                    marker = false;
                }
                break false;
            }
        }
    };
    if addressed {
        return Some(Role::Addressed);
    }
    Some(if marker || test {
        Role::Sender
    } else {
        Role::Alone
    })
}

fn is_marker(w: &str) -> bool {
    matches!(w, "CQ" | "TEST")
}

impl TuneCheck {
    /// The radio is on the station `call` since stream time `now_s`.
    pub fn new(call: &str, now_s: f64) -> Self {
        TuneCheck {
            call: call.trim().to_uppercase(),
            since_s: now_s,
            now_s,
            listened_s: 0.0,
            any_text: false,
            lines: BTreeMap::new(),
            target: false,
            other: None,
            read: BTreeMap::new(),
            sent: false,
            answered: BTreeSet::new(),
        }
    }

    /// The callsign looked for.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// Seconds since the tuning.
    pub fn age_s(&self) -> f64 {
        self.now_s - self.since_s
    }

    /// One character of `channel`, which is `off_hz` from the listening tone (not one the operator transmitted himself).
    pub fn on_char(&mut self, channel: u32, off_hz: f64, ch: &DecodedChar) {
        if ch.time_s < self.since_s + SETTLE_S || off_hz.is_nan() || off_hz.abs() > NEAR_TONE_HZ {
            return;
        }
        let line = self.lines.entry(channel).or_default();
        let gap = line
            .open
            .as_ref()
            .is_some_and(|w| ch.time_s - w.t_end > PARAGRAPH_GAP_S);
        if ch.token == SPACE || ch.line_break || gap {
            Self::close(line, &self.call);
        }
        let text = match token_str(ch.token) {
            Some(t) if ch.token != SPACE && !ch.line_break => t,
            _ => {
                self.judge(channel);
                return;
            }
        };
        self.any_text = true;
        let sure = ch.confidence >= CALL_MIN_CONF && text != "?";
        match &mut line.open {
            Some(w) => {
                w.text.push_str(text);
                w.sure &= sure;
                w.t_end = ch.time_s;
            }
            None => {
                line.open = Some(Word {
                    text: text.to_string(),
                    sure,
                    t_start: ch.time_s,
                    t_end: ch.time_s,
                    cut: line.words.is_empty()
                        && ch.time_s < self.since_s + SETTLE_S + PARAGRAPH_GAP_S,
                    judged: false,
                });
            }
        }
        self.judge(channel);
    }

    /// Stream time advanced to `now_s`; `sending` says that the operator transmits (it is no listening then).
    pub fn tick(&mut self, now_s: f64, sending: bool) {
        let step = now_s - self.now_s;
        if step <= 0.0 {
            return;
        }
        self.now_s = now_s;
        self.sent |= sending;
        if !sending && step <= MAX_STEP_S {
            self.listened_s += step;
        }
        let channels: Vec<u32> = self.lines.keys().copied().collect();
        for c in channels {
            if let Some(l) = self.lines.get_mut(&c) {
                if l.open
                    .as_ref()
                    .is_some_and(|w| now_s - w.t_end > PARAGRAPH_GAP_S)
                {
                    Self::close(l, &self.call);
                }
            }
            self.judge(c);
        }
    }

    /// Ends the open word. A slow hand or the decoder can put a space into a callsign: two pieces that make exactly the callsign looked
    /// for are one word.
    fn close(line: &mut Line, call: &str) {
        let Some(mut w) = line.open.take() else {
            return;
        };
        if let Some(p) = line.words.back().filter(|p| {
            w.t_start - p.t_end <= PARAGRAPH_GAP_S
                && call.strip_prefix(p.text.as_str()) == Some(w.text.as_str())
        }) {
            w = Word {
                text: call.to_string(),
                sure: p.sure && w.sure,
                t_start: p.t_start,
                cut: p.cut,
                ..w
            };
            line.words.pop_back();
        }
        if line.words.len() == MAX_WORDS {
            line.words.pop_front();
        }
        line.words.push_back(w);
    }

    /// Reads the words that ended, each when what follows it is known: the next word that says something, or a pause.
    fn judge(&mut self, channel: u32) {
        let Some(line) = self.lines.get_mut(&channel) else {
            return;
        };
        for i in 0..line.words.len() {
            if line.words[i].judged {
                continue;
            }
            // it may be the first piece of the callsign
            let last = &line.words[i];
            if i + 1 == line.words.len()
                && self.call.starts_with(&last.text)
                && self.call != last.text
                && self.now_s.max(last.t_end) - last.t_end <= PARAGRAPH_GAP_S
            {
                break;
            }
            let Some(role) = role_of(line, i, self.now_s) else {
                break;
            };
            let w = &mut line.words[i];
            w.judged = true;
            let (text, sure) = (w.text.clone(), w.sure);
            if !sure || classify(&text) != WordKind::Call {
                continue;
            }
            let ours = base(&text) == base(&self.call);
            if role == Role::Addressed {
                if !ours && self.target {
                    self.answered.insert(text);
                }
                continue;
            }
            let read = self.read.entry(text.clone()).or_insert(0);
            *read += 1;
            let read = *read;
            if ours {
                // a callsign alone can be the one that is answered: it takes two
                self.target |= role == Role::Sender || read >= 2;
            } else if role == Role::Sender && !is_piece(&text, &self.call) {
                let close =
                    cw_core::score::edit_distance(text.as_bytes(), self.call.as_bytes()) <= 1;
                // a piece of the callsign read before says nothing new
                let torn = self.other.as_ref().is_some_and(|o| is_piece(&text, o));
                if !torn && (!close || read >= 2) {
                    self.other = Some(text);
                }
            }
        }
    }

    /// What is known now.
    pub fn verdict(&self) -> Verdict {
        if self.target {
            Verdict::Target
        } else if let Some(o) = &self.other {
            Verdict::Other(o.clone())
        } else if self.listened_s < SILENCE_S || self.sent {
            // an operator who calls hears the station: what the decoder misses is no news
            Verdict::Checking
        } else if self.any_text {
            Verdict::Unknown
        } else {
            Verdict::Silence
        }
    }

    /// The target was read and has answered [`BESIEGED_AFTER`] other stations since: a multiplier is better left for a while
    /// (the operator goes on and `cw_lang::sap::NextQueue::leave_here` brings it back).
    pub fn besieged(&self) -> bool {
        self.target && self.answered.len() >= BESIEGED_AFTER
    }

    /// How many other stations the frequency answered since the tuning.
    pub fn others(&self) -> usize {
        self.answered.len()
    }

    /// Nothing more is waited for: [`WATCH_S`] have passed.
    pub fn over(&self) -> bool {
        self.age_s() >= WATCH_S
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    /// Sends `text` on `channel` from `t`, a character every 0.1 s; the time after it.
    fn say(c: &mut TuneCheck, channel: u32, off: f64, text: &str, mut t: f64, conf: f32) -> f64 {
        for x in text.chars() {
            let tok = if x == ' ' {
                SPACE
            } else {
                encode(&x.to_string()).unwrap()[0]
            };
            c.tick(t, false);
            c.on_char(channel, off, &DecodedChar::new(tok, t, conf));
            t += 0.1;
        }
        t
    }

    fn wait(c: &mut TuneCheck, from: f64, to: f64) {
        let mut t = from;
        while t < to {
            t += 0.5;
            c.tick(t, false);
        }
    }

    fn after(text: &str) -> Verdict {
        let mut c = TuneCheck::new("DL1ABC", 100.0);
        let t = say(&mut c, 1, 5.0, text, 102.0, 0.9);
        wait(&mut c, t, t + 4.0);
        c.verdict()
    }

    #[test]
    fn the_target_is_known_by_its_callsign() {
        for t in [
            "CQ TEST DL1ABC DL1ABC TEST ",
            "TU DL1ABC DL1ABC ",
            "CQ DE DL1ABC",
            "DL1ABC/P TEST ",
            "S52X DE DL1ABC K ",
            "CQ DE DL 1ABC K ",
            "CQ DL1 ABC TEST ",
        ] {
            assert_eq!(after(t), Verdict::Target, "{t}");
        }
        // a station that answers the one we look for is not it; a part of the callsign is nothing
        for t in [
            "DL1ABC 5NN 15 ",
            "DL1ABC DE S52X K ",
            "DL1ABC DL1ABC 5NN 15 ",
            "DL1ABC DL1ABC DE S52X S52X ",
            "DL1ABC UR 599 ",
            "DL1ABC UR RST 559 ",
            "DL1ABC 5NN15 ",
            "DL1ABC ",
            "TU DL1ABC TEST S52X ",
            "L1ABC TEST ",
            "TU 5NN ",
        ] {
            assert_ne!(after(t), Verdict::Target, "{t}");
        }
    }

    #[test]
    fn another_station_is_one_that_names_itself() {
        let other = |s: &str| Verdict::Other(s.into());
        assert_eq!(after("CQ CQ DE S52X S52X K "), other("S52X"));
        // a `TEST` right after the tuning may have had a callsign before it
        assert_eq!(after("TEST S52X "), Verdict::Checking);
        assert_eq!(after("TU TEST S52X "), other("S52X"));
        assert_eq!(after("TU S52X TEST "), other("S52X"));
        // callers, also right after the CQ of a station not read, and the one it answers
        for t in [
            "S52X ",
            "S52X S52X ",
            "SP9XYZ TEST S52X 5NN 15 ",
            "DL9ZZ? TEST S52X ",
            "TU S52X TEST DL1ABC ",
            "73 S52X CQ DE DL1ABC ",
        ] {
            assert_ne!(after(t), other("S52X"), "{t}");
        }
        // one letter away from the target: once is a doubt, twice is another station
        assert_eq!(after("CQ DL1ABD K "), Verdict::Checking);
        assert_eq!(after("CQ DL1ABD DL1ABD K "), other("DL1ABD"));
        // a torn callsign is neither another station nor better than the whole one
        assert_eq!(after("CQ 1ABC TEST "), Verdict::Checking);
        assert_eq!(after("CQ L1ABC TEST "), Verdict::Checking);
        assert_eq!(after("CQ S52XY TEST CQ 52XY TEST "), other("S52XY"));
        // the target read later wins
        let mut c = TuneCheck::new("DL1ABC", 0.0);
        let t = say(&mut c, 1, 0.0, "CQ S52X TEST ", 2.0, 0.9);
        assert_eq!(c.verdict(), other("S52X"));
        let t = say(&mut c, 1, 0.0, "TU DL1ABC TEST ", t + 5.0, 0.9);
        wait(&mut c, t, t + 4.0);
        assert_eq!(c.verdict(), Verdict::Target);
    }

    #[test]
    fn unsure_far_and_early_text_is_no_evidence() {
        let mut c = TuneCheck::new("DL1ABC", 100.0);
        let t = say(&mut c, 1, 0.0, "DL1ABC ", 100.0, 0.9); // the tail of the time before the tuning
        let t = say(&mut c, 2, 150.0, "DL1ABC TEST ", t + 1.0, 0.9);
        let t = say(&mut c, 3, f64::NAN, "DL1ABC TEST ", t, 0.9);
        let t = say(&mut c, 1, 0.0, "DL1ABC TEST ", t, 0.1);
        wait(&mut c, t, 111.0);
        assert_eq!(c.verdict(), Verdict::Unknown);
    }

    #[test]
    fn silence_is_ten_seconds_of_listening_and_a_late_station_still_counts() {
        let mut c = TuneCheck::new("DL1ABC", 0.0);
        // the operator transmits, and what is not read after that is no news; then the program stands still: no listening
        for i in 1..=20 {
            c.tick(f64::from(i), true);
        }
        c.tick(50.0, false);
        wait(&mut c, 50.0, 62.0);
        assert_eq!(c.verdict(), Verdict::Checking);
        say(&mut c, 1, 0.0, "CQ S52X TEST ", 62.0, 0.9);
        c.tick(67.0, false);
        assert_eq!(c.verdict(), Verdict::Other("S52X".into()));
        let mut c = TuneCheck::new("DL1ABC", 0.0);
        c.tick(50.0, false);
        assert_eq!(c.verdict(), Verdict::Checking, "the program stood still");
        let mut c = TuneCheck::new("DL1ABC", 0.0);
        wait(&mut c, 0.0, 9.5);
        assert_eq!(c.verdict(), Verdict::Checking);
        wait(&mut c, 9.5, 10.0);
        assert_eq!(c.verdict(), Verdict::Silence);
        let t = say(&mut c, 1, 0.0, "TEST DL1ABC ", 14.0, 0.9);
        wait(&mut c, t, t + 4.0);
        assert_eq!(c.verdict(), Verdict::Target);
        assert!(!c.over() && c.age_s() > 14.0 && c.call() == "DL1ABC");
        wait(&mut c, t + 4.0, 60.0);
        assert!(c.over());
    }

    #[test]
    fn a_target_that_works_two_others_is_besieged() {
        let mut c = TuneCheck::new("DL1ABC", 0.0);
        let t = say(&mut c, 1, 0.0, "SP9A 5NN 14 ", 2.0, 0.9);
        let t = say(&mut c, 1, 0.0, "TU DL1ABC TEST ", t, 0.9);
        let t = say(&mut c, 1, 0.0, "OK1XX 5NN 14 ", t + 3.0, 0.9);
        let t = say(&mut c, 1, 0.0, "OK1XX 5NN 14 ", t + 3.0, 0.9);
        assert!(
            !c.besieged(),
            "one station, asked twice; the first was before the target was known"
        );
        say(&mut c, 1, 0.0, "HA8XX 5NN 14 ", t + 3.0, 0.9);
        assert!(c.besieged());
        assert_eq!(c.verdict().as_str(), "target");
    }
}
