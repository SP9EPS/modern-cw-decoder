//! A model that reads its text again when the second opinion has judged it (T67.16, SPEC §35 "Karty: czytanie od nowa"): a card shows the first reading at
//! once, and in the end what it would show had it read the final text from the beginning. What the operator did in the meantime (a swap of the roles, a turn
//! of the dial) keeps its place in time. Without a second opinion nothing waits, and the model takes every step as it comes.

use crate::calltracker::CallCandidate;
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// What is older than this counts as judged, seconds of stream time: a channel that was silenced gets no final text any more. The longest transmission has
/// 68 s.
pub const KEEP_S: f64 = 90.0;

/// A log of up to so many steps is read again whenever a part of it was judged. One channel has some ten steps a second.
const LONG_LOG: usize = 500;

/// A longer one is read again after so many seconds for each of its steps: a card of a whole band has all its channels in one log.
const WAIT_PER_STEP_S: f64 = 1e-3;

/// Slack of the times of the final text against those of the raw one, seconds: a character that was added before the first one stands a little before it.
const SLACK_S: f64 = 1e-4;

/// Slack of the time up to which a text is judged, seconds: that time and those of the characters went through the same sums. A character right after it is
/// not judged yet, so it is far smaller than [`SLACK_S`].
const EDGE_S: f64 = 1e-6;

/// What is known of the text of a channel with a second opinion.
#[derive(Clone, Debug)]
struct Text {
    /// The final text is out up to this time.
    upto_s: f64,
    /// When the raw characters since then were sent that were read, the oldest first.
    heard_s: VecDeque<f64>,
    /// When the callsigns of the first reading since then ended.
    calls_s: Vec<f64>,
    /// The last word so far, which may go on or whose callsign comes with the space after it: the times of its letters up to the first one that is missing,
    /// and whether none is.
    word: (Vec<f64>, bool),
    /// What was left of the final text ends with a space, or nothing was left of it yet.
    spaced: bool,
    /// The channel closed at this time: no more comes.
    closed_s: Option<f64>,
}

/// The channels whose text gets a second opinion, how far it has come, and what of the raw text was read. Both editions keep one: it says what of the first
/// reading waits, and leaves out of the final text what was left out of the raw one (the operator was transmitting, or had tuned away).
#[derive(Clone, Debug, Default)]
pub struct Judged(BTreeMap<u32, Text>);

impl Judged {
    /// The channel opened: nothing is known of its text yet.
    pub fn open(&mut self, channel: u32) {
        self.0.remove(&channel);
    }

    /// The channel closed at `t`. All of its text is judged: a callsign of the first reading that comes now (the closing ended the word) is late.
    pub fn close(&mut self, channel: u32, t: f64) {
        self.0
            .retain(|_, c| c.closed_s.is_none_or(|closed| t - closed < KEEP_S));
        if let Some(c) = self.0.get_mut(&channel) {
            c.closed_s = Some(t);
            c.heard_s.clear();
            c.calls_s.clear();
        }
    }

    /// Whether the text of `channel` gets a second opinion. Who waits for it does not read the raw text of the channel.
    pub fn awaits(&self, channel: u32) -> bool {
        self.0.contains_key(&channel)
    }

    /// The open channels with a second opinion.
    pub fn channels(&self) -> impl Iterator<Item = u32> + '_ {
        let open = self.0.iter().filter(|(_, c)| c.closed_s.is_none());
        open.map(|(channel, _)| *channel)
    }

    /// Whether the final text of what `channel` sent at `t` is out: what the first reading says of it later does not count.
    pub fn covers(&self, channel: u32, t: f64) -> bool {
        self.0
            .get(&channel)
            .is_some_and(|c| c.closed_s.is_some() || t <= c.upto_s + EDGE_S)
    }

    /// The raw character of `channel` that was sent at `t` is read by the cards. Returns [`Judged::awaits`].
    pub fn hear(&mut self, channel: u32, t: f64) -> bool {
        let Some(c) = self.0.get_mut(&channel) else {
            return false;
        };
        // a channel that was silenced gets no final text any more
        while c.heard_s.pop_front_if(|s| *s < t - KEEP_S).is_some() {}
        c.heard_s.push_back(t);
        true
    }

    /// The first reading has a callsign that `channel` sent until `t`. The list of the callsigns waits for the final text of it.
    pub fn hear_call(&mut self, channel: u32, t: f64) {
        if let Some(c) = self.0.get_mut(&channel) {
            c.calls_s.retain(|s| *s >= t - KEEP_S);
            c.calls_s.push(t);
        }
    }

    /// Whether the first reading has a callsign that is not judged yet at the stream time `now_s`, not counting what was sent before the operator cleared the
    /// list (`cleared`): the list of the callsigns may be about to get one. One of a channel that was silenced is not judged any more ([`KEEP_S`]).
    pub fn calls_wait(&self, cleared: &Cleared, now_s: f64) -> bool {
        let waits = |channel: u32, t: f64| t >= now_s - KEEP_S && !cleared.holds(channel, t);
        let mut texts = self.0.iter();
        texts.any(|(channel, c)| c.calls_s.iter().any(|t| waits(*channel, *t)))
    }

    /// The final text of `channel` is out up to `t`; the first one is empty and says that there will be one. Every character of it has the time of a raw one
    /// ([`crate::revised::place`]): only what stands in the place of a character that was read ([`Judged::hear`]) stays in `chars`, and in `calls` a
    /// callsign whose last reading stays whole. A word that lost its end is over all the same: the space after it stays.
    pub fn final_text(
        &mut self,
        channel: u32,
        t: f64,
        chars: &mut Vec<DecodedChar>,
        calls: &mut Vec<CallCandidate>,
    ) {
        let c = self.0.entry(channel).or_insert_with(|| Text {
            upto_s: t,
            heard_s: VecDeque::new(),
            calls_s: Vec::new(),
            word: (Vec::new(), true),
            spaced: true,
            closed_s: None,
        });
        let read = |t: f64| {
            let i = c.heard_s.partition_point(|s| *s < t - SLACK_S);
            c.heard_s.get(i).is_some_and(|s| *s <= t + SLACK_S)
        };
        // the letters before which nothing is missing in their word; the last text may have ended in the middle of the first one
        let (mut letters, mut whole) = std::mem::take(&mut c.word);
        let mut last_word = 0;
        for ch in chars.iter().filter(|ch| !ch.is_word_cut()) {
            if ch.token == SPACE {
                (last_word, whole) = (letters.len(), true);
                continue;
            }
            whole = whole && read(ch.time_s);
            if whole {
                letters.push(ch.time_s);
            }
        }
        calls.retain(|x| letters.iter().any(|t| (t - x.t_last).abs() < SLACK_S));
        let mut spaced = c.spaced;
        chars.retain(|ch| {
            if ch.is_word_cut() {
                return true;
            }
            let space = ch.token == SPACE;
            let stays = if space { !spaced } else { read(ch.time_s) };
            spaced = if stays { space } else { spaced };
            stays
        });
        c.spaced = spaced;
        c.word = (letters.split_off(last_word), whole);
        while c.heard_s.pop_front_if(|s| *s <= t + EDGE_S).is_some() {}
        c.calls_s.retain(|s| *s > t + EDGE_S);
        c.upto_s = c.upto_s.max(t);
    }
}

/// A final text as it came ([`crate::reread::Judged::final_text`]).
#[derive(Clone, Debug)]
pub struct FinalText {
    /// The channel.
    pub channel: u32,
    /// All that was sent until then is judged.
    pub t: f64,
    /// The text.
    pub chars: Vec<DecodedChar>,
    /// The callsigns read from it.
    pub calls: Vec<CallCandidate>,
}

/// The final text of what was sent before the operator cleared the cards, the list of the callsigns and the notes: it is not for the new ones, and the undo
/// gives it back to the old ones. The new cards know by themselves from when on they read ([`Reread::judged`]).
#[derive(Clone, Debug, Default)]
pub struct Cleared {
    /// The time of the last character that was heard before.
    until_s: f64,
    /// The channels whose text from before is not judged yet.
    waiting: BTreeSet<u32>,
    texts: Vec<FinalText>,
}

impl Cleared {
    /// All is cleared; the last character so far was sent at `heard_s`, and `judged` knows the channels.
    pub fn clear(&mut self, heard_s: Option<f64>, judged: &Judged) {
        *self = Cleared::default();
        if let Some(t) = heard_s {
            self.until_s = t;
            self.waiting = judged.channels().collect();
        }
    }

    /// Whether what `channel` sent at `t`, which is not judged yet, is from before.
    fn holds(&self, channel: u32, t: f64) -> bool {
        self.waiting.contains(&channel) && t <= self.until_s + SLACK_S
    }

    /// Takes what is from before out of the final text of `channel`, which is judged up to `t`, and of the callsigns read from it. A callsign belongs to the
    /// time of its end.
    pub fn take_out(
        &mut self,
        channel: u32,
        t: f64,
        chars: &mut Vec<DecodedChar>,
        calls: &mut Vec<CallCandidate>,
    ) {
        if !self.waiting.contains(&channel) {
            return;
        }
        let until = self.until_s + SLACK_S;
        self.texts.push(FinalText {
            channel,
            t: t.min(self.until_s),
            chars: chars.extract_if(.., |c| c.time_s <= until).collect(),
            calls: calls.extract_if(.., |c| c.t_last <= until).collect(),
        });
        if t >= self.until_s {
            self.waiting.remove(&channel);
        }
    }

    /// The undo: the final texts of what was sent before, that came since then, in their order.
    pub fn undo(&mut self) -> Vec<FinalText> {
        std::mem::take(self).texts
    }
}

/// One thing that a model takes; they come in the order of time.
#[derive(Clone, Debug)]
pub enum Step<T> {
    /// A character of a channel.
    Char(u32, DecodedChar),
    /// A callsign that the callsign tracker found.
    Call(Box<CallCandidate>),
    /// The stream time.
    Time(f64),
    /// What the model is told besides the text: the silence of the key, the tones, what the operator did.
    Told(T),
}

impl<T> Step<T> {
    /// The channel and the time of a character or of the end of a callsign.
    fn of_text(&self) -> Option<(u32, f64)> {
        match self {
            Step::Char(channel, ch) => Some((*channel, ch.time_s)),
            Step::Call(c) => Some((c.channel, c.t_last)),
            Step::Time(_) | Step::Told(_) => None,
        }
    }
}

/// A model of the text: a card, the rhythm of a DX station, a row of the Radar.
pub trait Reader: Clone {
    /// See [`Step::Told`].
    type Told: Clone;
    /// The next step.
    fn take(&mut self, step: &Step<Self::Told>);
    /// All that the model took until the stream time `t` is judged. It comes once for each [`Step::Time`], of a model that reads a second opinion.
    fn settle(&mut self, _t: f64) {}
    /// The model has read a final text that is out up to `upto_s`: `before` is what it was by the first reading of that.
    fn corrected(&mut self, _before: &Self, _upto_s: f64) {}
}

/// A final text that is not in the log yet ([`Reread::judged`]).
#[derive(Clone, Debug)]
struct Due<T> {
    channel: u32,
    /// It says all that was sent until then.
    t: f64,
    /// Its steps with their times.
    own: VecDeque<(f64, Step<T>)>,
    /// How many steps were in the log when it came.
    at: usize,
}

/// A model with the steps that are not judged yet. It reads like the model itself.
#[derive(Clone, Debug)]
pub struct Reread<M: Reader> {
    now: M,
    /// The model before the first step of `log`; `None` while nothing waits.
    base: Option<Box<M>>,
    /// That model with the final texts in the log, those of channels that are judged further than another one; `None`: there are none.
    ahead: Option<Box<M>>,
    /// The steps since then, each with whether it waits for the second opinion. The first one does.
    log: Vec<(Step<M::Told>, bool)>,
    /// The final texts that are not in the log yet.
    due: Vec<Due<M::Told>>,
    /// `now` has not read a final text that came.
    stale: bool,
    /// The final texts that came say what was sent until then.
    judged_s: f64,
    /// From when on the final text of a channel counts: from the first character of it that the model took.
    from: BTreeMap<u32, f64>,
    /// The stream time of the last [`Step::Time`], and that of the last reading of the log.
    now_s: f64,
    read_s: f64,
}

impl<M: Reader + Default> Default for Reread<M> {
    fn default() -> Self {
        Self::new(M::default())
    }
}

impl<M: Reader> std::ops::Deref for Reread<M> {
    type Target = M;
    fn deref(&self) -> &M {
        &self.now
    }
}

impl<M: Reader> Reread<M> {
    /// `model`, from now on.
    pub fn new(model: M) -> Self {
        Reread {
            now: model,
            base: None,
            ahead: None,
            log: Vec::new(),
            due: Vec::new(),
            stale: false,
            judged_s: f64::NEG_INFINITY,
            from: BTreeMap::new(),
            now_s: 0.0,
            read_s: f64::NEG_INFINITY,
        }
    }

    /// The next step. One that `waits` is of a first reading: [`Reread::judged`] puts the final text in its place. With a [`Step::Time`] the model reads
    /// again what was judged since the last one ([`LONG_LOG`]).
    pub fn take(&mut self, step: Step<M::Told>, waits: bool) {
        if waits {
            if let Step::Char(channel, ch) = &step {
                self.from.entry(*channel).or_insert(ch.time_s - SLACK_S);
            }
            self.base.get_or_insert_with(|| Box::new(self.now.clone()));
        }
        self.now.take(&step);
        let time = match &step {
            Step::Time(t) => Some(*t),
            _ => None,
        };
        if self.base.is_some() {
            self.log.push((step, waits));
        } else if let Some(t) = time.filter(|_| !self.from.is_empty()) {
            self.now.settle(t);
        }
        if let Some(now_s) = time {
            self.now_s = now_s;
            let old = |_: u32, t: f64| t < now_s - KEEP_S;
            let first = self.log.first().and_then(|(step, _)| step.of_text());
            if first.is_some_and(|(c, t)| old(c, t)) {
                self.give_up(old);
            }
            self.read_again();
        }
    }

    /// What is of `old` (a channel and a time) waits no longer: the raw text stays, and a final text that comes later does not count.
    fn give_up(&mut self, old: impl Fn(u32, f64) -> bool) {
        self.put_in();
        for (step, waits) in self.log.iter_mut().filter(|(_, waits)| *waits) {
            let Some((channel, t)) = step.of_text().filter(|(c, t)| old(*c, *t)) else {
                continue;
            };
            *waits = false;
            let from = self.from.entry(channel).or_insert(t);
            *from = from.max(t + SLACK_S);
        }
    }

    /// The text of `channel` is judged up to `t`. `chars`, its final text since the last time, and `calls`, the callsigns read from that, take the places of
    /// its raw characters and callsigns until then: each character that of the first raw one that is not earlier. What was sent before the model took its
    /// first character of the channel stays out, as the raw text of it did.
    pub fn judged(&mut self, channel: u32, t: f64, chars: &[DecodedChar], calls: &[CallCandidate]) {
        // of a channel without a character the model may have a callsign that ended before it began (the cards were cleared): that goes, and nothing comes
        let waits = |(step, waits): &(Step<M::Told>, bool)| {
            *waits && step.of_text().is_some_and(|(c, _)| c == channel)
        };
        let from = match self.from.get(&channel) {
            Some(from) => *from,
            None if self.log.iter().any(waits) => f64::INFINITY,
            None => return,
        };
        // a callsign comes right after the space that ends its word
        let mut own = VecDeque::with_capacity(chars.len() + calls.len());
        let mut calls = calls.iter().filter(|c| c.t_last >= from).peekable();
        let mut last = from;
        for ch in chars.iter().filter(|c| c.time_s >= from) {
            last = ch.time_s;
            own.push_back((last, Step::Char(channel, ch.clone())));
            let ended = |c: &&CallCandidate| ch.token == SPACE && c.t_last <= last + SLACK_S;
            while let Some(call) = calls.next_if(ended) {
                own.push_back((last, Step::Call(Box::new(call.clone()))));
            }
        }
        own.extend(calls.map(|c| (last.max(c.t_last), Step::Call(Box::new(c.clone())))));
        self.judged_s = self.judged_s.max(t);
        if self.base.is_none() {
            if !own.is_empty() {
                let before = self.now.clone();
                own.iter().for_each(|(_, step)| self.now.take(step));
                self.now.corrected(&before, self.judged_s);
            }
            return;
        }
        self.due.push(Due {
            channel,
            t,
            own,
            at: self.log.len(),
        });
        self.stale = true;
    }

    /// Puts the final texts that have come into the log: the steps of each in the places of the raw ones, what is left of it where it came.
    fn put_in(&mut self) {
        if self.due.is_empty() {
            return;
        }
        let mut due = std::mem::take(&mut self.due);
        let log = std::mem::take(&mut self.log);
        let len = log.len();
        // those whose place is reached, in their order
        let mut done = 0;
        let mut out = Vec::with_capacity(len);
        for (i, (step, waits)) in log.into_iter().enumerate() {
            while let Some(d) = due.get_mut(done).filter(|d| d.at <= i) {
                out.extend(d.own.drain(..).map(|(_, x)| (x, false)));
                done += 1;
            }
            let Some((channel, at)) = step.of_text().filter(|_| waits) else {
                out.push((step, waits));
                continue;
            };
            let char = matches!(step, Step::Char(..));
            let mut judged = false;
            for d in due[done..].iter_mut().filter(|d| d.channel == channel) {
                while let Some((_, x)) = d.own.pop_front_if(|(s, _)| char && *s <= at + SLACK_S) {
                    out.push((x, false));
                }
                judged |= at <= d.t + EDGE_S;
                if judged {
                    break;
                }
            }
            if !judged {
                out.push((step, true));
            }
        }
        let rest = due[done..].iter_mut().flat_map(|d| d.own.drain(..));
        out.extend(rest.map(|(_, x)| (x, false)));
        self.log = out;
    }

    /// The channel closes: no final text comes any more, and what still waits is judged. The model has read all of it then, unless its log is long
    /// ([`LONG_LOG`]) and has other channels that wait.
    pub fn close(&mut self, channel: u32) {
        self.give_up(|c, _| c == channel);
        self.from.remove(&channel);
        self.read_again();
    }

    /// Whether the text of `channel` that this model reads gets a second opinion.
    pub fn awaits(&self, channel: u32) -> bool {
        self.from.contains_key(&channel)
    }

    /// The model by the final text alone, up to the first step that waits.
    pub fn settled(&self) -> &M {
        self.base.as_deref().unwrap_or(&self.now)
    }

    /// The model by the final text alone, as far as it has come on each channel.
    pub fn judged_only(&self) -> &M {
        self.ahead.as_deref().unwrap_or(self.settled())
    }

    /// The time up to which [`Reread::settled`] has read; `None`: all that came.
    pub fn settled_s(&self) -> Option<f64> {
        self.log.iter().find_map(|(step, _)| match step {
            Step::Time(t) => Some(*t),
            _ => step.of_text().map(|(_, t)| t),
        })
    }

    /// The model of now, for the tests that give it words instead of characters.
    #[cfg(test)]
    pub(crate) fn model(&mut self) -> &mut M {
        &mut self.now
    }

    /// Whether the model has a text to read again: it was judged since the last [`Step::Time`].
    #[cfg(test)]
    fn is_stale(&self) -> bool {
        self.stale
    }

    /// Reads again what was judged, and forgets the steps that no longer wait for anything; a long log not so soon after the last time. A model with one
    /// channel need not wait for the next [`Step::Time`].
    pub(crate) fn read_again(&mut self) {
        let steps = self.log.len();
        let soon = self.now_s - self.read_s < WAIT_PER_STEP_S * steps as f64;
        // (when nothing waits any more, as at the end of a stream after which no time comes, the log is read a last time)
        let waits = |x: &(Step<M::Told>, bool)| x.1;
        if self.stale && steps > LONG_LOG && soon && self.log.iter().any(waits) {
            return;
        }
        self.put_in();
        let stale = std::mem::take(&mut self.stale);
        if stale {
            self.read_s = self.now_s;
        }
        let Some(mut base) = self.base.take() else {
            return;
        };
        let waiting = self.log.iter().position(waits);
        for (step, _) in self.log.drain(..waiting.unwrap_or(self.log.len())) {
            base.take(&step);
            if let Step::Time(t) = step {
                base.settle(t);
            }
        }
        if waiting.is_none() {
            self.ahead = None;
            let before = std::mem::replace(&mut self.now, *base);
            self.now.corrected(&before, self.judged_s);
            return;
        }
        if stale {
            let before = std::mem::replace(&mut self.now, M::clone(&base));
            self.log.iter().for_each(|(step, _)| self.now.take(step));
            self.now.corrected(&before, self.judged_s);
        }
        if stale || waiting > Some(0) {
            let judged = self.log.iter().filter(|x| !waits(x));
            let is_text = |(step, _): &(Step<M::Told>, bool)| step.of_text().is_some();
            self.ahead = judged.clone().any(is_text).then(|| {
                let mut ahead = base.clone();
                judged.for_each(|(step, _)| ahead.take(step));
                ahead
            });
        }
        self.base = Some(base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{decode, encode};

    /// Writes down what it takes, the times that are settled, and what it was before it read a final text.
    #[derive(Clone, Debug, Default)]
    struct Pad(String, Vec<f64>, Vec<(String, f64)>);

    impl Reader for Pad {
        type Told = &'static str;
        fn take(&mut self, step: &Step<&'static str>) {
            let s = match step {
                Step::Char(_, ch) => decode(&[ch.token]),
                Step::Call(c) => format!("[{}]", c.text),
                Step::Time(_) => "|".into(),
                Step::Told(x) => format!("<{x}>"),
            };
            self.0.push_str(&s);
        }
        fn settle(&mut self, t: f64) {
            self.1.push(t);
        }
        fn corrected(&mut self, before: &Self, upto_s: f64) {
            self.2.clone_from(&before.2);
            self.2.push((before.0.clone(), upto_s));
        }
    }

    /// The characters of `text` from `t0` on, 0.1 s apart; a `_` is a space.
    fn chars(text: &str, t0: f64) -> Vec<DecodedChar> {
        let token = |c: char| match c {
            '_' => SPACE,
            c => encode(&c.to_string()).unwrap()[0],
        };
        let of = |(i, c)| DecodedChar::new(token(c), t0 + 0.1 * i as f64, 0.9);
        text.chars().enumerate().map(of).collect()
    }

    fn call(channel: u32, text: &str, t_last: f64) -> CallCandidate {
        CallCandidate {
            t_first: t_last,
            t_last,
            ..CallCandidate::named(text, channel)
        }
    }

    fn feed(r: &mut Reread<Pad>, channel: u32, text: &str, t0: f64) {
        for ch in chars(text, t0) {
            r.take(Step::Char(channel, ch), true);
        }
    }

    #[test]
    fn without_a_second_opinion_a_model_takes_every_step_and_nothing_is_kept() {
        let mut r = Reread::new(Pad::default());
        for ch in chars("AB_", 1.0) {
            r.take(Step::Char(0, ch), false);
        }
        r.take(Step::Call(Box::new(call(0, "AB", 1.1))), false);
        r.take(Step::Time(2.0), false);
        r.take(Step::Told("x"), false);
        assert_eq!(r.0, "AB [AB]|<x>");
        assert!(r.base.is_none() && r.log.is_empty() && r.from.is_empty());
        assert!(r.1.is_empty());
        // no text of it ever waited: a final one does not count
        r.judged(0, 3.0, &chars("CD", 1.0), &[]);
        r.take(Step::Time(3.0), false);
        assert_eq!(r.0, "AB [AB]|<x>|");
    }

    #[test]
    fn the_final_text_stands_in_the_place_of_the_first_reading() {
        let mut r = Reread::new(Pad::default());
        r.take(Step::Time(0.5), false);
        feed(&mut r, 0, "K1A", 1.0);
        r.take(Step::Time(1.25), false);
        feed(&mut r, 0, "B_", 1.3);
        r.take(Step::Call(Box::new(call(0, "K1AB", 1.3))), true);
        r.take(Step::Told("swap"), false);
        feed(&mut r, 0, "TU", 5.0);
        // the letter E was added before the first one, the last one is another one now, and the call is that of the final text
        let mut own = chars("K1AC_", 1.0);
        own.insert(
            0,
            DecodedChar::new(encode("E").unwrap()[0], 1.0 - 1e-5, 1.0),
        );
        r.judged(0, 1.5, &own, &[call(0, "EK1AC", 1.3)]);
        assert!(r.is_stale());
        assert_eq!(r.0, "|K1A|B [K1AB]<swap>TU", "until the next status");
        r.take(Step::Time(5.5), false);
        assert_eq!(r.0, "|EK1A|C [EK1AC]<swap>TU|");
        // what is judged is forgotten, the rest waits
        assert_eq!((r.log.len(), r.is_stale()), (3, false));
        assert_eq!(r.settled().1, [1.25]);
        assert_eq!(r.2, [("|K1A|B [K1AB]<swap>TU|".to_string(), 1.5)]);
        // the same text again changes nothing
        r.judged(0, 6.6, &chars("TU", 5.0), &[]);
        r.take(Step::Time(7.0), false);
        assert_eq!(r.0, "|EK1A|C [EK1AC]<swap>TU||");
        assert!(r.base.is_none() && r.log.is_empty());
        assert_eq!(r.1, [1.25, 5.5, 7.0], "each time once");
        // the end of a word that came later than its letters, with a callsign
        r.judged(0, 8.0, &chars("_", 5.1), &[call(0, "TU", 5.1)]);
        assert_eq!(r.0, "|EK1A|C [EK1AC]<swap>TU|| [TU]");
        assert_eq!(r.2.len(), 3);
        assert_eq!(r.2[2], ("|EK1A|C [EK1AC]<swap>TU||".to_string(), 8.0));
        r.judged(0, 9.0, &[], &[]);
        assert_eq!(r.2.len(), 3, "nothing new");
    }

    #[test]
    fn a_text_that_nobody_sent_is_gone_and_other_channels_wait_on() {
        let mut r = Reread::new(Pad::default());
        feed(&mut r, 1, "E", 1.0);
        feed(&mut r, 2, "XY", 1.1);
        feed(&mut r, 1, "T", 1.3);
        assert_eq!((r.settled().0.as_str(), r.0.as_str()), ("", "EXYT"));
        r.judged(1, 1.4, &[], &[]);
        r.take(Step::Time(1.5), false);
        assert_eq!(r.0, "XY|");
        // a part of the text of a channel is judged, the rest waits
        r.judged(2, 1.15, &chars("Z", 1.1), &[]);
        r.take(Step::Time(2.0), false);
        assert_eq!(r.0, "ZY||");
        assert_eq!(r.log.iter().filter(|x| x.1).count(), 1);
        // the model by the final text alone: up to the first step that waits, and the model itself when nothing does
        assert_eq!(r.settled().0, "Z");
        r.close(2);
        assert_eq!((r.settled().0.as_str(), r.0.as_str()), ("ZY||", "ZY||"));
    }

    #[test]
    fn a_channel_may_be_judged_further_than_another() {
        let mut r = Reread::new(Pad::default());
        feed(&mut r, 1, "E", 1.0);
        feed(&mut r, 2, "XY", 1.1);
        r.take(Step::Time(1.5), false);
        assert_eq!(
            (r.settled().0.as_str(), r.judged_only().0.as_str()),
            ("", "")
        );
        r.judged(2, 1.3, &chars("ZY", 1.1), &[]);
        r.take(Step::Time(2.0), false);
        assert_eq!(r.0, "EZY||");
        assert_eq!(
            (r.settled().0.as_str(), r.judged_only().0.as_str()),
            ("", "ZY||")
        );
        // it goes on, and nothing new of it is judged
        feed(&mut r, 2, "K", 2.1);
        r.take(Step::Time(2.5), false);
        assert_eq!(
            (r.0.as_str(), r.judged_only().0.as_str()),
            ("EZY||K|", "ZY||")
        );
        // the first one, too: the other one waits since its last letter
        r.judged(1, 2.2, &chars("T", 1.0), &[]);
        r.take(Step::Time(3.0), false);
        assert_eq!(r.0, "TZY||K||");
        assert_eq!(
            (r.settled().0.as_str(), r.judged_only().0.as_str()),
            ("TZY||", "TZY||")
        );
        assert!(r.ahead.is_none());
        r.judged(2, 3.1, &chars("K", 2.1), &[]);
        r.take(Step::Time(3.5), false);
        assert_eq!(r.judged_only().0, "TZY||K|||");
        assert!(r.base.is_none() && r.ahead.is_none());
    }

    #[test]
    fn what_was_sent_before_the_model_began_stays_out() {
        let mut r = Reread::new(Pad::default());
        // it was cleared after the first two letters
        feed(&mut r, 0, "9ABC", 1.2);
        r.judged(0, 1.6, &chars("SP9ABD_", 1.0), &[call(0, "SP9ABD", 1.5)]);
        r.take(Step::Time(2.0), false);
        assert_eq!(r.0, "9ABD [SP9ABD]|");
        // nothing of the channel was heard since: not even the callsign
        let mut r = Reread::new(Pad::default());
        r.judged(0, 1.6, &chars("SP9ABD_", 1.0), &[call(0, "SP9ABD", 1.5)]);
        assert_eq!(r.0, "");
        // the first reading knew the end of the word, and so the callsign, only after that: it goes with the final text of its channel
        r.take(Step::Call(Box::new(call(0, "SP9ABE", 1.5))), true);
        r.take(Step::Time(2.0), false);
        r.judged(1, 2.5, &chars("DE_", 2.0), &[]);
        r.take(Step::Time(2.5), false);
        assert_eq!(r.0, "[SP9ABE]||");
        r.judged(0, 1.6, &chars("SP9ABD_", 1.0), &[call(0, "SP9ABD", 1.5)]);
        r.take(Step::Time(3.0), false);
        assert_eq!(r.0, "|||");
        // what is sent from then on is for the model
        feed(&mut r, 0, "TE", 4.0);
        r.judged(0, 5.0, &chars("TU", 4.0), &[]);
        r.take(Step::Time(5.0), false);
        assert_eq!(r.0, "|||TU|");
    }

    #[test]
    fn a_channel_that_closes_or_was_silenced_waits_no_longer() {
        let mut r = Reread::new(Pad::default());
        feed(&mut r, 0, "AB", 1.0);
        feed(&mut r, 1, "CD", 1.0);
        // the last text and the end of its word come right before the closing: the model has read them then
        r.judged(0, 1.1, &chars("AK", 1.0), &[call(0, "AK", 1.1)]);
        r.close(0);
        assert_eq!(r.0, "AK[AK]CD");
        assert!(!r.from.contains_key(&0) && r.log.iter().any(|x| x.1));
        // nobody judged the other one: its raw text stays, also when a final text comes in the end
        r.take(Step::Time(91.0), false);
        r.take(Step::Time(91.2), false);
        assert!(r.base.is_none() && r.log.is_empty());
        r.judged(1, 95.0, &chars("XX", 1.0), &[]);
        assert_eq!(r.0, "AK[AK]CD||");
        feed(&mut r, 1, "E", 100.0);
        r.close(1);
        assert_eq!(r.0, "AK[AK]CD||E");
        assert!(r.base.is_none() && r.from.is_empty());
    }

    /// The final text of channel 0 up to `t`, all of it heard, and what [`Cleared`] leaves of it: how many characters and callsigns.
    fn left(c: &mut Cleared, text: &str, t: f64) -> (usize, usize) {
        let mut chars = chars(text, 1.0);
        let mut calls = vec![call(0, "AB", 1.1), call(0, "CD", 1.4)];
        c.take_out(0, t, &mut chars, &mut calls);
        (chars.len(), calls.len())
    }

    #[test]
    fn what_was_sent_before_a_clear_is_kept_for_the_undo() {
        let mut judged = Judged::default();
        judged.final_text(0, 0.5, &mut vec![], &mut vec![]);
        let mut c = Cleared::default();
        assert_eq!(left(&mut c, "AB_CD_", 2.0), (6, 2), "nothing was cleared");
        c.clear(Some(1.2), &judged);
        assert_eq!(left(&mut c, "AB_CD_", 1.1), (3, 1), "judged up to 1.1 s");
        assert_eq!(left(&mut c, "AB_CD_", 2.0), (3, 1), "the rest");
        assert_eq!(
            left(&mut c, "AB_CD_", 3.0),
            (6, 2),
            "what comes later is new"
        );
        let old = c.undo();
        let of = |x: &FinalText| {
            let tokens: Vec<u8> = x.chars.iter().map(|c| c.token).collect();
            (decode(&tokens), x.calls[0].text.clone(), x.t)
        };
        let first = (String::from("AB "), String::from("AB"));
        let want = [1.1, 1.2].map(|t| (first.0.clone(), first.1.clone(), t));
        assert_eq!(old.iter().map(of).collect::<Vec<_>>(), want);
        assert_eq!(left(&mut c, "AB_CD_", 4.0), (6, 2), "after the undo");
        // before the first character, and a channel that opened later
        c.clear(None, &judged);
        assert_eq!(left(&mut c, "AB_CD_", 2.0), (6, 2));
        c.clear(Some(1.2), &Judged::default());
        assert_eq!(left(&mut c, "AB_CD_", 2.0), (6, 2));
        assert!(c.undo().is_empty());
    }

    #[test]
    fn a_callsign_from_before_a_clear_does_not_make_the_list_wait() {
        let judge = |j: &mut Judged, channel: u32, t: f64| {
            j.final_text(channel, t, &mut vec![], &mut vec![]);
        };
        let (mut j, mut c) = (Judged::default(), Cleared::default());
        judge(&mut j, 0, 0.5);
        j.hear_call(0, 1.2);
        assert!(j.calls_wait(&c, 5.0));
        c.clear(Some(1.2), &j);
        assert!(!j.calls_wait(&c, 5.0));
        // what comes since then does
        j.hear_call(0, 2.0);
        assert!(j.calls_wait(&c, 5.0));
        judge(&mut j, 0, 2.0);
        judge(&mut j, 1, 2.0);
        j.hear_call(1, 2.5);
        assert!(j.calls_wait(&c, 5.0), "a channel that opened later");
        judge(&mut j, 1, 3.0);
        assert!(!j.calls_wait(&c, 5.0));
        // the undo gives it back
        j.hear_call(0, 4.0);
        c.clear(Some(4.0), &j);
        assert!(!j.calls_wait(&c, 5.0));
        c.undo();
        assert!(j.calls_wait(&c, 5.0));
    }

    #[test]
    fn the_final_text_leaves_out_what_was_left_out_of_the_raw_one() {
        let mut j = Judged::default();
        assert!(!j.hear(0, 1.0) && !j.awaits(0) && !j.covers(0, 0.0));
        let give = |j: &mut Judged, t: f64, text: &str, own: &[CallCandidate]| {
            let (mut chars, mut calls) = (chars(text, 1.0), own.to_vec());
            j.final_text(0, t, &mut chars, &mut calls);
            let tokens: Vec<u8> = chars.iter().map(|c| c.token).collect();
            let calls: Vec<String> = calls.into_iter().map(|c| c.text).collect();
            (decode(&tokens), calls.join(" "))
        };
        j.hear_call(0, 0.2);
        assert!(!j.calls_wait(&Cleared::default(), 9.0), "no second opinion");
        give(&mut j, 0.5, "", &[]);
        assert!(j.awaits(0) && j.covers(0, 0.5) && !j.covers(0, 1.0));
        assert!(!j.calls_wait(&Cleared::default(), 9.0));
        [1.2, 2.6].iter().for_each(|t| j.hear_call(0, *t));
        // the operator transmits from the middle of the second callsign to the middle of the third; the first one was heard before, long ago
        for i in [0, 1, 2, 3, 4, 5, 11, 12] {
            assert!(j.hear(0, 1.0 + 0.1 * f64::from(i)));
        }
        let calls = [("K1A", 1.2), ("W2BC", 1.7), ("N3DE", 2.2)];
        let calls = calls.map(|(text, t_last)| CallCandidate {
            t_first: -500.0,
            ..call(0, text, t_last)
        });
        assert_eq!(
            give(&mut j, 2.5, "K1A_W2BC_N3DE", &calls),
            ("K1A W2 DE".into(), "K1A".into())
        );
        assert!(j.covers(0, 2.5) && j.0[&0].heard_s.is_empty());
        assert!(
            j.calls_wait(&Cleared::default(), 9.0),
            "the one that ended at 2.6 s"
        );
        // he answers while the last letter is sent: its word is over all the same, and the next one is another one
        for i in 0..3 {
            j.hear(0, 5.0 + 0.1 * f64::from(i));
        }
        let mut said = |t: f64, letters: &str, from: f64| {
            let mut chars = chars(letters, from);
            j.final_text(0, t, &mut chars, &mut vec![]);
            decode(&chars.iter().map(|c| c.token).collect::<Vec<_>>())
        };
        assert_eq!(said(7.0, "TOM_BK_", 4.8), "M B ");
        assert_eq!(said(8.0, "TEST_K_", 7.2), "", "all of it is his");
        assert!(!j.calls_wait(&Cleared::default(), 9.0));
        // the final text of a long transmission comes in parts, and the callsign with the space after its last letter; the second one lacks a letter
        for i in [30, 31, 32, 33, 35, 36, 37] {
            j.hear(0, 0.1 * f64::from(i));
        }
        let mut part = |t: f64, letters: &str, from: f64, own: Option<(&str, f64)>| {
            let mut calls = own.map_or(vec![], |(text, t)| vec![call(0, text, t)]);
            j.final_text(0, t, &mut chars(letters, from), &mut calls);
            calls.len()
        };
        assert_eq!(part(3.1, "_K1", 2.9, None), 0);
        assert_eq!(part(3.25, "A", 3.2, None), 0);
        assert_eq!(part(3.45, "_W", 3.3, Some(("K1A", 3.2))), 1);
        assert_eq!(part(3.6, "2B", 3.5, None), 0);
        assert_eq!(part(4.0, "_", 3.7, Some(("W2B", 3.6))), 0);
        // what a letter added before the first one has as its time counts as that of the first one
        j.hear(0, 1.6);
        let mut added = vec![DecodedChar::new(5, 1.6 - 1e-5, 1.0)];
        j.final_text(0, 2.0, &mut added, &mut vec![]);
        assert_eq!(added.len(), 1);
        // a channel that closed is judged whole until it opens again
        j.hear(0, 3.0);
        j.hear_call(0, 3.0);
        j.close(0, 4.0);
        assert!(j.awaits(0) && j.covers(0, 3.0) && j.channels().next().is_none());
        assert!(!j.calls_wait(&Cleared::default(), 9.0));
        j.close(1, 4.0 + 2.0 * KEEP_S);
        assert!(!j.awaits(0), "long ago");
        give(&mut j, 0.0, "", &[]);
        j.open(0);
        assert!(!j.awaits(0) && !j.covers(0, 0.0));
        // one that was silenced does not make the list wait for ever, and does not remember everything
        give(&mut j, 0.0, "", &[]);
        j.hear_call(0, 3.0);
        assert!(j.calls_wait(&Cleared::default(), 2.0 + KEEP_S));
        assert!(!j.calls_wait(&Cleared::default(), 4.0 + KEEP_S));
        (0..3000).for_each(|i| assert!(j.hear(0, f64::from(i))));
        assert!(j.0[&0].heard_s.len() <= 91);
    }

    #[test]
    fn a_long_log_is_read_again_less_often() {
        // 30 channels in one model, 3000 characters that wait
        let mut r = Reread::new(Pad::default());
        for i in 0..3000u32 {
            let ch = DecodedChar::new(5, 1.0 + 0.001 * f64::from(i), 0.9);
            r.take(Step::Char(i % 30, ch), true);
        }
        let own = |k: f64| [DecodedChar::new(encode("X").unwrap()[0], 1.0 + k, 1.0)];
        r.judged(0, 1.0005, &own(0.0), &[]);
        r.take(Step::Time(4.5), false);
        assert!(r.0.starts_with('X'), "the first time at once");
        r.judged(1, 1.0015, &own(0.001), &[]);
        for t in [5.0, 6.0, 7.0] {
            r.take(Step::Time(t), false);
            assert!(r.is_stale() && !r.0.starts_with("XX"), "{t} s");
        }
        r.take(Step::Time(8.0), false);
        assert!(!r.is_stale() && r.0.starts_with("XX") && r.0.ends_with("||||"));
        // the stream ends: no time comes any more, and the closing of the last channel reads the log again however long it is
        r.judged(2, 1.0025, &own(0.002), &[]);
        for channel in 0..30 {
            assert!(r.is_stale(), "channel {channel}");
            r.close(channel);
        }
        assert!(!r.is_stale() && r.0.starts_with("XXX") && r.log.is_empty());
    }
}
