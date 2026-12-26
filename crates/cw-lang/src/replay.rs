//! "Replay of the DX" (FUNC5.1): which part of the last minutes becomes the short film of a contact, and what happens in it when.
//! This module knows the letters, the hits of the own callsign and the operator's transmissions; it holds no sound and draws nothing.
//! The caller keeps the sound of [`Script::pieces`] next to the script (on a [`Shelf`]). CW only: an RTTY channel is
//! not announced with [`Recorder::on_opened`], so its letters are not kept.
//!
//! The film shows what the decoder read. A letter of the own callsign that was not read leaves its [`Slot`] empty, a number of callers
//! is given only when their callsigns were read, and a contact in which the DX never gave the callsign has no film.

use crate::over::OVER_GAP_S;
use crate::owncall::{OwnCallHit, OwnCallKind};
use crate::txgate::TxGate;
use crate::wf_letters::{late_s, length_dots, middle_s, DotMeter, Stamp};
use cw_core::decoder::DecodedChar;
use cw_core::score::callsign_shaped;
use cw_core::token::{encode, token_str, SPACE};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, VecDeque};

/// The shortest film with its end card, seconds.
pub const MIN_FILM_S: f64 = 12.0;
/// The longest film with its end card, seconds.
pub const MAX_FILM_S: f64 = 30.0;
/// The end card, seconds; longer only when the film would be shorter than [`MIN_FILM_S`].
pub const CARD_S: f64 = 3.0;
/// The film begins at most this long before the first answer of the DX.
pub const LEAD_S: f64 = 8.0;
/// A film that is too long keeps at least this much before the answer.
pub const LEAD_MIN_S: f64 = 3.0;
/// After the answer a silence of both stations longer than this is cut...
pub const PAUSE_MAX_S: f64 = 2.0;
/// ...and this much of it stays, half on each side of the cut.
pub const PAUSE_KEEP_S: f64 = 1.2;
/// A letter this close to the tone of the DX is the DX's (his channel can get a new number after a break in the reception).
pub const SAME_TONE_HZ: f64 = 40.0;
/// The callsign given again within this time belongs to the same contact, unless the DX closed it.
pub const JOIN_S: f64 = 30.0;
/// The DX closes the contact within this time of the callsign, else the film ends after his over and the operator's answer.
pub const CLOSE_S: f64 = 30.0;
/// The film goes on this long after the last letter.
pub const TAIL_S: f64 = 0.5;
/// Contacts on a [`Shelf`].
pub const SHELF_MAX: usize = 10;
/// Letters and hits are kept this long (the length of the monitor buffer).
pub const KEEP_S: f64 = crate::magnify::Heard::KEEP_S;

/// The closing over is followed for this long after its closing word (`TU UP`, `TU SP9XYZ`).
const CLOSING_REST_S: f64 = 3.0;
/// The film waits for the decoder this long after its last sound: a letter comes 3 dots and up to 0.42 s after its marks (measured on the
/// scene of the tests, neural decoder), and a film given out before that would lack its last one.
const READ_S: f64 = 1.0;
/// The operator's answer after the over of the DX: it begins within the first and is shown for at most the second.
const REPLY_WAIT_S: f64 = 5.0;
const REPLY_MAX_S: f64 = 10.0;
/// What stays of an own transmission in a film that is too long.
const TX_KEEP_S: f64 = 2.0;
/// Air between a cut and the letters next to it.
const CUT_AIR_S: f64 = 0.3;
/// The words by which the DX ends a contact or goes on to the next station.
const CLOSING: [&str; 6] = ["TU", "73", "QRZ", "GL", "CQ", "TEST"];
/// A transmit state is seen up to one reading of the radio (0.25 s) after it began (`crate::txgate`). Half of that is allowed for: with
/// all of it the last letter of the DX went to an operator who answers within a tenth of a second.
const TX_LATE_S: f64 = 0.125;
/// The DX gives its callsign so near its answer, seconds.
const DX_CALL_S: f64 = 120.0;
const EPS: f64 = 1e-6;

/// A letter or a space of the recorder.
#[derive(Clone, Debug)]
struct Letter {
    channel: u32,
    hz: f64,
    token: u8,
    /// The stamp of the decoder.
    time_s: f64,
    confidence: f32,
    /// The start and the end of its marks, by the rule of the letters on the waterfall (`crate::wf_letters`).
    span: (f64, f64),
    dot_s: f64,
    /// The number of its word (every channel counts on in the same row).
    word: u64,
}

impl Letter {
    fn place(&mut self, dot_s: f64, stamp: Stamp) {
        let mid = middle_s(self.token, self.time_s, dot_s, stamp);
        let half = length_dots(self.token) / 2.0 * dot_s;
        self.dot_s = dot_s;
        self.span = (mid - half, mid + half);
    }

    fn span(&self) -> (f64, f64) {
        self.span
    }

    /// Whether the operator sent it: the middle of its marks lies in one of his transmissions. [`TxGate::covers`] asks for the time of
    /// the decoder with half a second to spare, which would take the last letter of the DX when the answer follows at once.
    fn is_own(&self, tx: &TxGate) -> bool {
        let mid = 0.5 * (self.span.0 + self.span.1);
        !tx.stretches_in(mid - EPS, mid + TX_LATE_S).is_empty()
    }
}

/// An open channel: when its decoder stamps the letters and how fast it is keyed.
#[derive(Clone, Debug, Default)]
struct Keyed {
    stamp: Stamp,
    dots: DotMeter,
    /// The last letter of the word being read (none after a space).
    last: Option<(u8, f64)>,
    /// The number of the word being read.
    word: u64,
}

/// Who sent a letter of the film.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Voice {
    /// The DX station.
    Dx,
    /// The operator, heard in his own receiver while he transmits.
    Own,
    /// Any other station.
    Other,
}

/// A token as its text, the way the page and the film read it.
fn as_text<S: Serializer>(token: &u8, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(token_str(*token).unwrap_or("?"))
}

/// A letter of the film; the times are those of the film.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilmLetter {
    /// Who sent it.
    pub voice: Voice,
    /// The token (never a space); in JSON its `text`.
    #[serde(rename = "text", serialize_with = "as_text")]
    pub token: u8,
    /// Letters with the same number are one word.
    pub word: u64,
    /// The word is a callsign.
    pub call: bool,
    /// Its tone, Hz.
    pub hz: f64,
    /// The start of its marks, film seconds.
    pub t0: f64,
    /// The end of its marks, film seconds.
    pub t1: f64,
    /// Confidence in `0..=1`.
    pub confidence: f32,
}

/// One place of the own callsign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Slot {
    /// The token of the callsign that belongs here; in JSON its `text`.
    #[serde(rename = "text", serialize_with = "as_text")]
    pub token: u8,
    /// The letter of [`Script::letters`] that fills it; `None` when the decoder did not read it.
    pub letter: Option<usize>,
}

/// What a stretch of the film shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    /// The band before the DX answers.
    Calling,
    /// The DX has answered with a part of the callsign or a misread one; the whole one comes later.
    Answer,
    /// The DX sends the callsign, letter by letter.
    OwnCall,
    /// The report and the operator's answer.
    Exchange,
    /// The DX closes the contact.
    Closing,
    /// The end card (no sound of the band).
    EndCard,
}

/// A scene; the scenes of a film follow each other without gaps.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Scene {
    /// What it shows.
    pub kind: SceneKind,
    /// Its start, film seconds.
    pub t0: f64,
    /// Its end, film seconds.
    pub t1: f64,
}

/// The film of one contact; as JSON it is what `web/film.js` draws.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Script {
    /// The parts of the stream that are played one after another, `(start, end)` in stream seconds; there is a visible cut between two.
    pub pieces: Vec<(f64, f64)>,
    /// The length with the end card, seconds.
    pub film_s: f64,
    /// The scenes in order, from 0 to `film_s`; an empty one is left out.
    pub scenes: Vec<Scene>,
    /// The letters that are wholly inside a piece, by the start of their marks.
    pub letters: Vec<FilmLetter>,
    /// The own callsign, one slot for each of its characters.
    pub slots: Vec<Slot>,
    /// The operator's transmissions, film seconds.
    pub own_tx: Vec<(f64, f64)>,
    /// The tone of the DX, Hz.
    pub dx_hz: f64,
    /// The stations whose callsigns were read before the answer (there may have been more); `None` below two.
    pub callers: Option<usize>,
    /// The stream time of the first letter of the first answer.
    pub answer_s: f64,
    /// The speed of the DX, WPM (the median over its letters in the film); `None` when it was never measured.
    pub wpm: Option<f64>,
    /// The callsign of the DX, when it gave it lately: the last whole word at its tone that looks like a callsign, outside its answers (what it
    /// sends there is the operator's callsign, perhaps misread). It need not be in the film.
    pub dx: Option<String>,
}

impl Script {
    /// The film time of the stream time `t`; `None` when that moment is not in the film.
    pub fn film_time(&self, t: f64) -> Option<f64> {
        film_time(&self.pieces, t)
    }

    /// The film times of the cuts.
    pub fn cuts(&self) -> Vec<f64> {
        let mut at = 0.0;
        let mut out: Vec<f64> = self
            .pieces
            .iter()
            .map(|(a, b)| {
                at += b - a;
                at
            })
            .collect();
        out.pop();
        out
    }
}

fn film_time(pieces: &[(f64, f64)], t: f64) -> Option<f64> {
    let mut before = 0.0;
    for &(a, b) in pieces {
        if t >= a - EPS && t <= b + EPS {
            return Some(before + (t - a).clamp(0.0, b - a));
        }
        before += b - a;
    }
    None
}

/// The film time of the first moment at or after `t` that is in the film (its end when there is none).
fn film_time_from(pieces: &[(f64, f64)], t: f64) -> f64 {
    pieces
        .iter()
        .map(|&(a, b)| (t.clamp(a, b) - a).max(0.0))
        .sum()
}

fn length(pieces: &[(f64, f64)]) -> f64 {
    pieces.iter().map(|(a, b)| b - a).sum()
}

/// Takes `a..b` out of the pieces.
fn cut(pieces: &mut Vec<(f64, f64)>, a: f64, b: f64) {
    if b - a <= EPS {
        return;
    }
    *pieces = pieces
        .iter()
        .flat_map(|&(p, q)| [(p, q.min(a)), (p.max(b), q)])
        .filter(|(p, q)| q - p > EPS)
        .collect();
}

/// A word of the DX: the start and the end of its marks.
struct Word {
    text: String,
    t0: f64,
    t1: f64,
}

/// An over of the DX.
struct Over {
    t0: f64,
    t1: f64,
    words: Vec<Word>,
}

/// Divides letters of one station (in order) into overs: at a silence, and where the operator transmitted in between.
fn overs(letters: &[&Letter], tx: &TxGate) -> Vec<Over> {
    let mut out: Vec<Over> = Vec::new();
    let mut in_word = false;
    for l in letters {
        if l.token == SPACE {
            in_word = false;
            continue;
        }
        let (t0, t1) = l.span();
        let text = token_str(l.token).unwrap_or("");
        let new_over = out.last().is_none_or(|o| {
            t0 - o.t1 > OVER_GAP_S.max(10.0 * l.dot_s) || !tx.stretches_in(o.t1, t0).is_empty()
        });
        if new_over {
            out.push(Over {
                t0,
                t1,
                words: Vec::new(),
            });
            in_word = false;
        }
        let Some(over) = out.last_mut() else { continue };
        over.t1 = t1;
        match over.words.last_mut().filter(|_| in_word) {
            Some(w) => {
                w.text.push_str(text);
                w.t1 = t1;
            }
            None => over.words.push(Word {
                text: text.to_string(),
                t0,
                t1,
            }),
        }
        in_word = true;
    }
    out
}

/// A hit of the own callsign with the tone it was heard at.
#[derive(Clone, Debug)]
struct Call {
    hit: OwnCallHit,
    hz: f64,
}

/// The hits of one contact and where it ends in the stream.
struct Contact<'a> {
    calls: Vec<&'a Call>,
    main: &'a Call,
    /// The marks of the first answer begin here.
    answer: f64,
    /// The marks of the whole callsign.
    main_span: (f64, f64),
    /// The closing word of the DX begins here.
    closing: Option<f64>,
    end: f64,
    /// Nothing more is expected after this stream time.
    ready_at: f64,
}

/// Collects the letters and the hits of the last minutes and makes the films of the contacts in them.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    channels: BTreeMap<u32, Keyed>,
    letters: VecDeque<Letter>,
    calls: Vec<Call>,
    /// The words begun so far, all channels together.
    words: u64,
    /// The first hits of the contacts that [`Recorder::poll`] has given out.
    given: Vec<f64>,
    /// A hit has come whose film has not been given out: without one [`Recorder::poll`] has nothing to work out.
    waiting: bool,
}

impl Recorder {
    /// An empty recorder.
    pub fn new() -> Self {
        Self::default()
    }

    /// A channel opened whose decoder stamps the letters so. The letters of a channel that was not announced here are not kept.
    pub fn on_opened(&mut self, channel: u32, stamp: Stamp) {
        let keyed = Keyed {
            stamp,
            ..Keyed::default()
        };
        self.channels.insert(channel, keyed);
    }

    /// The channel closed.
    pub fn on_closed(&mut self, channel: u32) {
        self.channels.remove(&channel);
    }

    /// A decoded character of `channel`, which was at `hz` when it was read. One whose time or tone is not a number is ignored.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar, hz: f64) {
        let Some(st) = self.channels.get_mut(&channel) else {
            return;
        };
        if !(ch.time_s.is_finite() && hz.is_finite()) {
            return;
        }
        let before = |letters: &mut VecDeque<Letter>, f: &dyn Fn(&mut Letter)| {
            if let Some(l) = letters.iter_mut().rev().find(|l| l.channel == channel) {
                f(l);
            }
        };
        if ch.token == SPACE {
            if let (Some((_, t)), Stamp::AfterEnd) = (st.last, st.stamp) {
                let late = late_s(t, ch.time_s, st.dots.dot_s());
                before(&mut self.letters, &|l| {
                    l.span = (l.span.0 - late, l.span.1 - late)
                });
            }
            st.last = None;
        } else {
            // at 5 WPM there are more than 3 s between two letters: only a space ends the word here, and the meter refuses a long pause
            if let Some(prev) = st.last {
                let first = st.dots.is_empty();
                st.dots.measure(prev, ch.token, ch.time_s, st.stamp);
                if first {
                    // the first letter was placed before anything was known of the speed
                    let (dot_s, stamp) = (st.dots.dot_s(), st.stamp);
                    before(&mut self.letters, &|l| l.place(dot_s, stamp));
                }
            }
            if st.last.is_none() {
                self.words += 1;
                st.word = self.words;
            }
            st.last = Some((ch.token, ch.time_s));
        }
        let mut letter = Letter {
            channel,
            hz,
            token: ch.token,
            time_s: ch.time_s,
            confidence: ch.confidence,
            span: (0.0, 0.0),
            dot_s: 0.0,
            word: st.word,
        };
        letter.place(st.dots.dot_s(), st.stamp);
        self.letters.push_back(letter);
        let old = ch.time_s - KEEP_S;
        while self.letters.front().is_some_and(|l| l.time_s < old) {
            self.letters.pop_front();
        }
        self.calls.retain(|c| c.hit.t_end >= old);
        self.given.retain(|t| *t >= old);
    }

    /// A hit of the operator's own callsign (never of a watched one) on a channel with the tone `hz`.
    pub fn on_call(&mut self, hit: OwnCallHit, hz: f64) {
        if hit.t_start.is_finite() && hit.t_end.is_finite() && hz.is_finite() {
            self.waiting = true;
            self.calls.push(Call { hit, hz });
            self.calls
                .sort_by(|a, b| a.hit.t_start.total_cmp(&b.hit.t_start));
        }
    }

    /// Forgets everything (a new source).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The films of the contacts that are over at `now_s`, each given out once. `oldest_s` is the time of the oldest sound the caller
    /// still has.
    pub fn poll(&mut self, my_call: &str, tx: &TxGate, oldest_s: f64, now_s: f64) -> Vec<Script> {
        let mut out = Vec::new();
        if !self.waiting {
            return out;
        }
        self.waiting = false;
        for (first, ready_at, script) in self.make(my_call, tx, oldest_s, now_s) {
            if self.given.contains(&first) {
                continue;
            }
            if now_s >= ready_at {
                self.given.push(first);
                out.push(script);
            } else {
                self.waiting = true;
            }
        }
        out
    }

    /// The films of all contacts not given out yet, whether they are over or not: the stream has ended.
    pub fn finish(&mut self, my_call: &str, tx: &TxGate, oldest_s: f64, now_s: f64) -> Vec<Script> {
        self.waiting = false;
        let made = self.make(my_call, tx, oldest_s, now_s);
        let mut out = Vec::new();
        for (first, _, script) in made {
            if !self.given.contains(&first) {
                self.given.push(first);
                out.push(script);
            }
        }
        out
    }

    /// The film of the latest contact as it is at `now_s`, also when the contact is still going on (a click on the banner).
    pub fn latest(&self, my_call: &str, tx: &TxGate, oldest_s: f64, now_s: f64) -> Option<Script> {
        let last = self.make(my_call, tx, oldest_s, now_s).pop();
        last.map(|(_, _, script)| script)
    }

    /// The films of all contacts with the time of the first hit and the time from which nothing more is expected.
    fn make(
        &self,
        my_call: &str,
        tx: &TxGate,
        oldest_s: f64,
        now_s: f64,
    ) -> Vec<(f64, f64, Script)> {
        let Ok(own) = encode(&my_call.trim().to_uppercase()) else {
            return Vec::new();
        };
        if own.is_empty() || !oldest_s.is_finite() || !now_s.is_finite() {
            return Vec::new();
        }
        let groups = self.groups(tx);
        let mut out = Vec::new();
        let mut from = oldest_s;
        for (i, group) in groups.iter().enumerate() {
            // the next contact begins after this one, whoever it is with: both are in the same sound
            let until = groups
                .get(i + 1)
                .and_then(|g| g.first())
                .map_or(now_s, |c| self.start_of(&c.hit).min(now_s));
            let Some(contact) = self.contact(group, tx, until) else {
                continue;
            };
            if let Some(script) = self.script(&contact, &own, tx, from) {
                from = contact.end;
                out.push((contact.calls[0].hit.t_start, contact.ready_at, script));
            }
        }
        out
    }

    /// The letters within the tone of the DX that the operator did not send himself, in order.
    fn of_dx(&self, hz: f64, tx: &TxGate) -> Vec<&Letter> {
        let mut v: Vec<&Letter> = self
            .letters
            .iter()
            .filter(|l| (l.hz - hz).abs() <= SAME_TONE_HZ && !l.is_own(tx))
            .collect();
        v.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        v
    }

    /// The letters of a hit, spaces left out.
    fn letters_of(&self, hit: &OwnCallHit) -> Vec<(usize, &Letter)> {
        self.letters
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.channel == hit.channel
                    && l.token != SPACE
                    && l.time_s >= hit.t_start - EPS
                    && l.time_s <= hit.t_end + EPS
            })
            .collect()
    }

    /// Where the marks of a hit begin.
    fn start_of(&self, hit: &OwnCallHit) -> f64 {
        self.letters_of(hit)
            .first()
            .map_or(hit.t_start, |(_, l)| l.span().0)
    }

    /// The hits divided into contacts.
    fn groups(&self, tx: &TxGate) -> Vec<Vec<&Call>> {
        let mut out: Vec<Vec<&Call>> = Vec::new();
        for c in &self.calls {
            if self.letters_of(&c.hit).iter().any(|(_, l)| l.is_own(tx)) {
                continue;
            }
            let same = out.last().and_then(|g| g.last()).is_some_and(|p| {
                (p.hz - c.hz).abs() <= SAME_TONE_HZ
                    && c.hit.t_start - p.hit.t_end <= JOIN_S
                    && !self.closed_between(p, c, tx)
            });
            match out.last_mut().filter(|_| same) {
                Some(g) => g.push(c),
                None => out.push(vec![c]),
            }
        }
        out
    }

    /// Whether the DX closed the contact in an over between two hits; the over of the second one does not count (`TU SP9XYZ`).
    fn closed_between(&self, a: &Call, b: &Call, tx: &TxGate) -> bool {
        let b0 = self.start_of(&b.hit);
        overs(&self.of_dx(a.hz, tx), tx)
            .iter()
            .filter(|o| o.t1 < b0)
            .flat_map(|o| &o.words)
            .any(|w| w.t0 > a.hit.t_end - EPS && CLOSING.contains(&w.text.as_str()))
    }

    fn contact<'a>(&self, calls: &[&'a Call], tx: &TxGate, until: f64) -> Option<Contact<'a>> {
        // the first whole callsign; without one the first misread one; a part of it alone is no answer to this station
        let main = [OwnCallKind::Exact, OwnCallKind::Near]
            .iter()
            .find_map(|k| calls.iter().find(|c| c.hit.kind == *k))?;
        let word = self.letters_of(&main.hit);
        let main_span = (word.first()?.1.span().0, word.last()?.1.span().1);
        let answer = self.start_of(&calls.first()?.hit).min(main_span.0);
        // the overs of the DX from the one with the callsign on
        let all = overs(&self.of_dx(main.hz, tx), tx);
        let mut after = all
            .iter()
            .filter(|o| o.t1 >= main_span.1 - EPS && o.t0 < until - EPS);
        let call_over = after.next()?;
        let closing_word = |o: &Over| {
            o.words
                .iter()
                .find(|w| {
                    w.t0 > main_span.1
                        && w.t0 - call_over.t1 <= CLOSE_S
                        && CLOSING.contains(&w.text.as_str())
                })
                .map(|w| (w.t0, w.t1, o.t1.min(w.t1 + CLOSING_REST_S)))
        };
        let (closing, end, ready_at) = match after.find_map(closing_word) {
            Some((t0, t1, end)) => (Some(t0), end, t1 + CLOSING_REST_S + TAIL_S + READ_S),
            None => {
                let reply = tx
                    .stretches_in(call_over.t1, until)
                    .into_iter()
                    .find(|s| s.0 - call_over.t1 <= REPLY_WAIT_S)
                    .map_or(call_over.t1, |s| s.1.min(s.0 + REPLY_MAX_S));
                // `SP9XYZ 5NN TU` in one over
                let closing = closing_word(call_over).map(|w| w.0);
                (closing, reply, call_over.t1 + CLOSE_S)
            }
        };
        Some(Contact {
            calls: calls.to_vec(),
            main,
            answer,
            main_span,
            closing,
            end: (end + TAIL_S).min(until).max(main_span.1),
            ready_at,
        })
    }

    /// The parts of the stream to play; `None` when the callsign itself does not fit or its sound is gone.
    fn pieces(&self, c: &Contact, tx: &TxGate, from: f64) -> Option<Vec<(f64, f64)>> {
        let max = MAX_FILM_S - CARD_S;
        let (m0, m1) = c.main_span;
        if m0 < from - EPS {
            return None;
        }
        let answer = c.answer.max(from);
        let start = (answer - LEAD_S).max(from);
        let mut p = vec![(start, c.end)];
        // silences of both stations
        let own = tx.stretches_in(start, c.end);
        let mut busy: Vec<(f64, f64)> = self
            .of_dx(c.main.hz, tx)
            .iter()
            .filter(|l| l.token != SPACE)
            .map(|l| l.span())
            .chain(own.iter().copied())
            .collect();
        busy.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut last = answer;
        for (a, b) in busy {
            if a > last + PAUSE_MAX_S && a <= c.end {
                cut(&mut p, last + PAUSE_KEEP_S / 2.0, a - PAUSE_KEEP_S / 2.0);
            }
            last = last.max(b);
        }
        // too long: the start first
        let over = |p: &[(f64, f64)]| length(p) - max;
        let spare = (answer - start - LEAD_MIN_S).max(0.0);
        let less = over(&p).clamp(0.0, spare);
        cut(&mut p, start, start + less);
        // the operator's transmissions
        for (a, b) in own {
            let less = over(&p).clamp(0.0, (b - a - TX_KEEP_S).max(0.0));
            cut(&mut p, a + TX_KEEP_S / 2.0, a + TX_KEEP_S / 2.0 + less);
        }
        // the earlier parts of the callsign
        if over(&p) > 0.0 && m0 - answer > EPS {
            let mut q = p.clone();
            cut(&mut q, f64::MIN, m0);
            let lead = (-over(&q)).clamp(LEAD_MIN_S, LEAD_S).min(m0 - from);
            if let Some(first) = q.first_mut() {
                first.0 = m0 - lead;
            }
            p = q;
        }
        // the middle, up to the closing word
        if over(&p) > 0.0 {
            let b = c.closing.map_or(c.end, |t| t - CUT_AIR_S);
            let less = over(&p);
            let mut b1 = b;
            let mut a1 = (b1 - less).max(m1 + CUT_AIR_S);
            // earlier cuts may lie inside: go back until enough is gone
            let whole = p.clone();
            for _ in 0..8 {
                p.clone_from(&whole);
                cut(&mut p, a1, b1);
                let left = over(&p);
                if left <= EPS || a1 <= m1 + CUT_AIR_S + EPS {
                    break;
                }
                a1 = (a1 - left).max(m1 + CUT_AIR_S);
                b1 = b1.max(a1);
            }
        }
        // the rest of the start
        let first = p.first()?.0;
        let less = over(&p).clamp(0.0, (m0 - first).max(0.0));
        cut(&mut p, first, first + less);
        (over(&p) <= EPS).then_some(p)
    }

    /// See [`Script::dx`].
    fn dx_call(&self, c: &Contact, tx: &TxGate) -> Option<String> {
        // a word: its start, its tokens and whether a space ended it
        let mut words: BTreeMap<u64, (f64, Vec<u8>, bool)> = BTreeMap::new();
        for l in self.of_dx(c.main.hz, tx) {
            if l.token == SPACE {
                if let Some(w) = words.get_mut(&l.word) {
                    w.2 = true;
                }
            } else {
                let w = words
                    .entry(l.word)
                    .or_insert((l.span().0, Vec::new(), false));
                w.1.push(l.token);
            }
        }
        words
            .into_values()
            .rev()
            .filter(|(t, _, ended)| *ended && (t - c.answer).abs() <= DX_CALL_S)
            .filter(|(t, _, _)| *t < c.answer - EPS || *t > c.main_span.1 - EPS)
            .map(|(_, w, _)| cw_core::token::decode(&w))
            .find(|w| callsign_shaped(w))
    }

    fn script(&self, c: &Contact, own: &[u8], tx: &TxGate, from: f64) -> Option<Script> {
        let pieces = self.pieces(c, tx, from)?;
        let sound = length(&pieces);
        let film_s = (sound + CARD_S).max(MIN_FILM_S);
        let mut words: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
        for l in self.letters.iter().filter(|l| l.token != SPACE) {
            words.entry(l.word).or_default().push(l.token);
        }
        let calls: Vec<u64> = words
            .into_iter()
            .filter(|(_, w)| callsign_shaped(&cw_core::token::decode(w)))
            .map(|(n, _)| n)
            .collect();
        // the letters that a piece holds from their first mark to their last
        let mut placed: Vec<(usize, FilmLetter)> = Vec::new();
        for (i, l) in self.letters.iter().enumerate() {
            let (a, b) = l.span();
            let Some(piece) = pieces
                .iter()
                .find(|p| l.token != SPACE && a >= p.0 - EPS && b <= p.1 + EPS)
            else {
                continue;
            };
            let voice = if l.is_own(tx) {
                Voice::Own
            } else if (l.hz - c.main.hz).abs() <= SAME_TONE_HZ {
                Voice::Dx
            } else {
                Voice::Other
            };
            let t0 = film_time_from(&pieces, piece.0) + (a - piece.0).max(0.0);
            placed.push((
                i,
                FilmLetter {
                    voice,
                    token: l.token,
                    word: l.word,
                    call: calls.contains(&l.word),
                    hz: l.hz,
                    t0,
                    t1: t0 + (b - a),
                    confidence: l.confidence,
                },
            ));
        }
        placed.sort_by(|a, b| a.1.t0.total_cmp(&b.1.t0));
        let mut dots: Vec<f64> = placed
            .iter()
            .filter(|(_, l)| l.voice == Voice::Dx)
            .filter_map(|(i, _)| self.letters.get(*i))
            .map(|l| l.dot_s)
            .filter(|d| *d > 0.0)
            .collect();
        dots.sort_by(f64::total_cmp);
        let word = self.letters_of(&c.main.hit);
        let read: Vec<u8> = word.iter().map(|(_, l)| l.token).collect();
        let slots = align(own, &read)
            .into_iter()
            .zip(own)
            .map(|(at, &token)| Slot {
                token,
                letter: at
                    .and_then(|k| word.get(k))
                    .and_then(|(i, _)| placed.iter().position(|(j, _)| j == i)),
            })
            .collect();
        // the scenes
        let at = |t: f64| film_time_from(&pieces, t);
        let starts = [
            (SceneKind::Calling, 0.0),
            (SceneKind::Answer, at(c.answer)),
            (SceneKind::OwnCall, at(c.main_span.0)),
            (SceneKind::Exchange, at(c.main_span.1)),
            (SceneKind::Closing, c.closing.map_or(sound, at)),
            (SceneKind::EndCard, sound),
        ];
        let ends = starts.iter().skip(1).map(|s| s.1).chain([film_s]);
        let scenes = starts
            .iter()
            .zip(ends)
            .map(|(&(kind, t0), t1)| Scene { kind, t0, t1 })
            .filter(|s| s.t1 - s.t0 > EPS)
            .collect();
        let own_tx = pieces
            .iter()
            .flat_map(|&(a, b)| tx.stretches_in(a, b))
            .map(|(a, b)| (at(a), at(b)))
            .collect();
        Some(Script {
            film_s,
            scenes,
            letters: placed.into_iter().map(|(_, l)| l).collect(),
            slots,
            own_tx,
            dx_hz: c.main.hz,
            callers: self.callers(c, own, tx, pieces.first()?.0),
            answer_s: c.answer,
            wpm: dots.get(dots.len() / 2).map(|d| 1.2 / d),
            dx: self.dx_call(c, tx),
            pieces,
        })
    }

    /// The stations beside the DX whose callsign was read between `from` and the answer, counted by tone (a callsign misread once is
    /// not two stations); `None` below two.
    fn callers(&self, c: &Contact, own: &[u8], tx: &TxGate, from: f64) -> Option<usize> {
        let mut words: Vec<(u32, f64, Vec<u8>, bool)> = Vec::new(); // channel, tone, tokens, open
        for l in &self.letters {
            let (a, b) = l.span();
            if a < from || b > c.answer || l.is_own(tx) {
                continue;
            }
            let open = words.iter_mut().rev().find(|w| w.0 == l.channel && w.3);
            match (l.token == SPACE, open) {
                (true, Some(w)) => w.3 = false,
                (false, Some(w)) => w.2.push(l.token),
                (false, None) => words.push((l.channel, l.hz, vec![l.token], true)),
                (true, None) => {}
            }
        }
        let mut tones: Vec<f64> = words
            .iter()
            .filter(|w| (w.1 - c.main.hz).abs() > SAME_TONE_HZ && w.2 != own)
            .filter(|w| callsign_shaped(&cw_core::token::decode(&w.2)))
            .map(|w| w.1)
            .collect();
        tones.sort_by(f64::total_cmp);
        let mut n = 0;
        let mut last = f64::NEG_INFINITY;
        for t in tones {
            if t - last > SAME_TONE_HZ {
                n += 1;
                last = t;
            }
        }
        (n >= 2).then_some(n)
    }
}

/// For each token of `own` the place of the equal one in `read` (the longest common subsequence).
fn align(own: &[u8], read: &[u8]) -> Vec<Option<usize>> {
    let (n, m) = (own.len(), read.len());
    let mut l = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            l[i][j] = if own[i] == read[j] {
                l[i + 1][j + 1] + 1
            } else {
                l[i + 1][j].max(l[i][j + 1])
            };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if own[i] == read[j] {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if l[i + 1][j] >= l[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// A film put aside with the sound of its pieces.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept<S> {
    /// The number of the film (never used twice).
    pub id: u64,
    /// The film.
    pub script: Script,
    /// The sound of [`Script::pieces`].
    pub sound: S,
}

/// The last [`SHELF_MAX`] films in memory, so nobody has to click in the middle of a pile-up. Nothing here goes to the disk.
#[derive(Clone, Debug)]
pub struct Shelf<S> {
    items: VecDeque<Kept<S>>,
    next: u64,
}

impl<S> Default for Shelf<S> {
    fn default() -> Self {
        Shelf {
            items: VecDeque::new(),
            next: 1,
        }
    }
}

impl<S> Shelf<S> {
    /// An empty shelf.
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a film aside and returns its number; the oldest one goes when the shelf is full.
    pub fn keep(&mut self, script: Script, sound: S) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push_front(Kept { id, script, sound });
        self.items.truncate(SHELF_MAX);
        id
    }

    /// The film with the number `id`, if it is still there.
    pub fn get(&self, id: u64) -> Option<&Kept<S>> {
        self.items.iter().find(|k| k.id == id)
    }

    /// The films, the newest first.
    pub fn iter(&self) -> impl Iterator<Item = &Kept<S>> {
        self.items.iter()
    }

    /// Forgets all films.
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::txgate::TxSource;
    use cw_core::morse::dit_seconds;

    const ME: &str = "SP9QSO";
    const DX_HZ: f64 = 600.0;

    fn read(token: u8, time_s: f64) -> DecodedChar {
        DecodedChar {
            token,
            time_s,
            confidence: 0.9,
            alt_token: cw_core::token::BLANK,
            alt_prob: 0.0,
            line_break: false,
        }
    }

    /// Feeds a recorder with texts keyed at known times, the way the decoder reports them.
    struct Band {
        rec: Recorder,
        tx: TxGate,
        now: f64,
    }

    impl Band {
        fn new() -> Self {
            Band {
                rec: Recorder::new(),
                tx: TxGate::new(),
                now: 0.0,
            }
        }

        /// Keys `text` from `t0`; returns the start and the end of the marks of every letter.
        fn send(
            &mut self,
            ch: u32,
            hz: f64,
            text: &str,
            wpm: f64,
            t0: f64,
        ) -> Vec<(char, f64, f64)> {
            let dot = dit_seconds(wpm);
            let mut t = t0;
            let mut out = Vec::new();
            if !self.rec.channels.contains_key(&ch) {
                self.rec.on_opened(ch, Stamp::AfterEnd);
            }
            let mut push = |token: u8, time_s: f64| {
                self.now = self.now.max(time_s);
                self.rec.on_char(ch, &read(token, time_s), hz);
            };
            for word in text.split(' ') {
                for c in word.chars() {
                    let token = encode(&c.to_string()).unwrap()[0];
                    let end = t + length_dots(token) * dot;
                    push(token, end + 3.0 * dot);
                    out.push((c, t, end));
                    t = end + 3.0 * dot;
                }
                // 8 dots after the last letter, which lies 3 dots before `t`
                push(SPACE, t + 5.0 * dot);
                t += 4.0 * dot;
            }
            out
        }

        /// The DX sends `text`; the hit of the kind covers its first `n` letters.
        fn answer(
            &mut self,
            text: &str,
            wpm: f64,
            t0: f64,
            n: usize,
            kind: OwnCallKind,
        ) -> Vec<(char, f64, f64)> {
            let sent = self.send(0, DX_HZ, text, wpm, t0);
            let at = |k: usize| sent[k].2 + 3.0 * dit_seconds(wpm);
            let hit = OwnCallHit {
                kind,
                channel: 0,
                t_start: at(0),
                t_end: at(n - 1),
                heard: text.chars().take(n).collect(),
                cost: 0.0,
            };
            self.rec.on_call(hit, DX_HZ);
            sent
        }

        fn transmit(&mut self, a: f64, b: f64) {
            self.tx.report(TxSource::Radio, a, true);
            self.tx.report(TxSource::Radio, b, false);
        }

        fn films(&mut self, now: f64) -> Vec<Script> {
            let films = self.rec.poll(ME, &self.tx, 0.0, now);
            for f in &films {
                check(f);
            }
            films
        }
    }

    /// What holds for every film.
    fn check(f: &Script) {
        assert!((MIN_FILM_S - EPS..=MAX_FILM_S + EPS).contains(&f.film_s));
        assert!(f.answer_s - f.pieces[0].0 <= LEAD_S + EPS);
        assert!(f.pieces.windows(2).all(|w| w[0].1 < w[1].0));
        assert!((f.scenes[0].t0).abs() < EPS);
        assert!((f.scenes.last().unwrap().t1 - f.film_s).abs() < EPS);
        assert!(f.scenes.windows(2).all(|w| (w[0].t1 - w[1].t0).abs() < EPS));
        assert_eq!(f.scenes.last().unwrap().kind, SceneKind::EndCard);
        let sound = length(&f.pieces);
        assert!(f
            .letters
            .iter()
            .all(|l| l.t0 >= -EPS && l.t1 <= sound + EPS));
        assert_eq!(f.cuts().len(), f.pieces.len() - 1);
    }

    fn slots(f: &Script) -> String {
        f.slots
            .iter()
            .map(|s| match s.letter {
                Some(i) => {
                    assert_eq!(f.letters[i].token, s.token);
                    assert_eq!(f.letters[i].voice, Voice::Dx);
                    token_str(s.token).unwrap()
                }
                None => "_",
            })
            .collect()
    }

    fn kinds(f: &Script) -> Vec<SceneKind> {
        f.scenes.iter().map(|s| s.kind).collect()
    }

    #[test]
    fn the_letters_lie_where_they_were_keyed() {
        let mut b = Band::new();
        let sent = b.send(0, DX_HZ, "K1QRZ UP", 33.0, 10.0);
        let letters = b.rec.letters.iter().filter(|l| l.token != SPACE);
        for (l, s) in letters.zip(&sent) {
            // also the first one, read before the speed was known
            assert!((l.span.0 - s.1).abs() < 1e-9 && (l.span.1 - s.2).abs() < 1e-9);
        }
        // the last letter of a word is stamped late; the space puts it right
        let mut b = Band::new();
        b.send(0, DX_HZ, "PARIS", 24.0, 10.0);
        let (dot, t) = (dit_seconds(24.0), b.now);
        b.rec.on_char(0, &read(encode("E").unwrap()[0], t), DX_HZ);
        b.rec.on_char(0, &read(SPACE, t + 3.0 * dot), DX_HZ);
        let e = b.rec.letters.iter().rev().nth(1).unwrap();
        assert!((e.span.1 - (t - 5.0 * dot)).abs() < 1e-9);
    }

    #[test]
    fn a_channel_that_was_not_announced_or_is_closed_is_not_kept() {
        let mut rec = Recorder::new();
        let e = read(encode("E").unwrap()[0], 1.0);
        rec.on_char(3, &e, DX_HZ);
        rec.on_opened(3, Stamp::Start);
        rec.on_char(3, &e, DX_HZ);
        rec.on_closed(3);
        rec.on_char(3, &e, DX_HZ);
        assert_eq!(rec.letters.len(), 1);
        assert!(
            (rec.letters[0].span.0 - 1.0).abs() < 1e-9,
            "stamped at its start"
        );
    }

    #[test]
    fn a_contact_becomes_a_film_with_its_scenes() {
        let mut b = Band::new();
        let sent = b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        b.transmit(24.8, 26.5);
        let tu = b.send(0, DX_HZ, "TU", 28.0, 27.2);
        assert!(b.films(28.0).is_empty(), "the DX may go on");
        let f = b.films(40.0).pop().unwrap();
        assert!(b.films(41.0).is_empty(), "each film is given once");
        assert_eq!(slots(&f), ME);
        assert_eq!(
            kinds(&f),
            [
                SceneKind::Calling,
                SceneKind::OwnCall,
                SceneKind::Exchange,
                SceneKind::Closing,
                SceneKind::EndCard
            ]
        );
        assert!((f.pieces[0].0 - 12.0).abs() < 1e-6 && f.cuts().is_empty());
        assert!((f.scenes[1].t0 - 8.0).abs() < 1e-6);
        assert!((f.scenes[1].t1 - (sent[5].2 - 12.0)).abs() < 1e-6);
        assert!((f.scenes[3].t0 - (tu[0].1 - 12.0)).abs() < 1e-6);
        assert_eq!(f.own_tx.len(), 1);
        assert!((f.own_tx[0].0 - 12.8).abs() < 1e-6);
        assert_eq!(f.callers, None);
        assert!((f.film_time(20.0).unwrap() - 8.0).abs() < 1e-9 && f.film_time(5.0).is_none());
    }

    #[test]
    fn the_film_as_json_has_texts_and_words() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        let f = b.films(60.0).pop().unwrap();
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["scenes"][0]["kind"], "calling");
        assert_eq!(v["slots"][0]["text"], "S");
        let l = &v["letters"];
        assert_eq!((&l[0]["voice"], &l[0]["text"]), (&"dx".into(), &"S".into()));
        assert!(l[0]["call"] == true && l[6]["call"] == false);
        assert!(l[0]["word"] == l[5]["word"] && l[5]["word"] != l[6]["word"]);
    }

    #[test]
    fn the_film_knows_the_speed_and_the_callsign_of_the_dx() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 25.0, 20.0, 6, OwnCallKind::Exact);
        let tx = TxGate::new();
        // the contact is still going on: `poll` gives nothing, the end of the stream gives it once
        let f = b.rec.finish("SP9QSO", &tx, 0.0, 28.0);
        assert_eq!(f.len(), 1);
        assert!((f[0].wpm.unwrap() - 25.0).abs() < 1.0, "{:?}", f[0].wpm);
        // it gave only the operator's callsign
        assert_eq!(f[0].dx, None);
        assert!(b.rec.finish("SP9QSO", &tx, 0.0, 28.0).is_empty());
        assert!(b.rec.poll("SP9QSO", &tx, 0.0, 90.0).is_empty());

        // its callsign before the film and, not finished yet, after it; a caller at another tone is not the DX
        let mut b = Band::new();
        b.send(6, DX_HZ, "TU VK0QRV UP", 25.0, 2.0);
        b.send(7, DX_HZ + 300.0, "K1QRZ", 25.0, 14.0);
        b.answer("SP9QSO 5NN", 25.0, 20.0, 6, OwnCallKind::Exact);
        let f = b.rec.latest("SP9QSO", &tx, 0.0, 28.0).unwrap();
        assert_eq!(f.dx.as_deref(), Some("VK0QRV"));
    }

    #[test]
    fn the_film_waits_for_the_letters_of_its_last_half_second() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 25.0, 20.0, 6, OwnCallKind::Exact);
        let tu = b.send(0, DX_HZ, "TU", 25.0, 30.0);
        let end = tu[1].2 + CLOSING_REST_S + TAIL_S;
        let tx = TxGate::new();
        assert!(b.rec.poll("SP9QSO", &tx, 0.0, end + 0.5).is_empty());
        assert_eq!(b.rec.poll("SP9QSO", &tx, 0.0, end + 1.1).len(), 1);
    }

    #[test]
    fn the_latest_film_does_not_wait_for_the_end() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        let f = b.rec.latest(ME, &b.tx, 0.0, 24.0).unwrap();
        check(&f);
        assert_eq!(slots(&f), ME);
        assert!(f.pieces[0].1 <= 24.0);
    }

    #[test]
    fn a_letter_that_was_not_read_leaves_its_place_empty() {
        let mut b = Band::new();
        b.answer("SP9SO 5NN", 25.0, 20.0, 5, OwnCallKind::Near);
        assert_eq!(slots(&b.films(60.0)[0]), "SP9_SO");
        let mut b = Band::new();
        b.answer("SP9QSM 5NN", 25.0, 20.0, 6, OwnCallKind::Near);
        let f = b.films(60.0).pop().unwrap();
        assert_eq!(slots(&f), "SP9QS_");
        let m = encode("M").unwrap()[0];
        assert!(
            f.letters.iter().any(|l| l.token == m),
            "shown as it was read"
        );
    }

    #[test]
    fn a_part_of_the_callsign_and_then_the_whole_is_one_film() {
        let mut b = Band::new();
        b.answer("SP9?", 28.0, 20.0, 4, OwnCallKind::Partial);
        b.transmit(22.5, 25.0);
        let whole = b.answer("SP9QSO 5NN", 28.0, 26.0, 6, OwnCallKind::Exact);
        b.send(0, DX_HZ, "TU", 28.0, 33.0);
        let films = b.films(60.0);
        assert_eq!(films.len(), 1);
        let f = &films[0];
        assert_eq!(slots(f), ME);
        assert_eq!(f.scenes[1].kind, SceneKind::Answer);
        assert!((f.answer_s - 20.0).abs() < 1e-6);
        assert!((f.scenes[2].t0 - f.film_time(whole[0].1).unwrap()).abs() < 1e-6);
    }

    #[test]
    fn no_film_without_the_whole_callsign_from_the_dx() {
        let mut b = Band::new();
        b.answer("SP9?", 28.0, 20.0, 4, OwnCallKind::Partial);
        assert!(b.films(90.0).is_empty(), "a part of it only");
        let mut b = Band::new();
        b.transmit(19.5, 24.0);
        b.answer("SP9QSO", 28.0, 20.0, 6, OwnCallKind::Exact);
        assert!(b.films(90.0).is_empty(), "his own sending");
        let mut b = Band::new();
        b.send(0, DX_HZ, "K1QRZ 5NN TU", 28.0, 20.0);
        assert!(b.films(90.0).is_empty(), "no answer");
    }

    #[test]
    fn an_answer_that_follows_at_once_does_not_take_the_letters_of_the_dx() {
        let mut b = Band::new();
        let s = b.answer("SP9QSO", 28.0, 20.0, 6, OwnCallKind::Exact);
        let end = s[5].2;
        // a short last letter
        let mut c = Band::new();
        let s = c.answer("SP9QSO 5NN", 26.0, 20.0, 6, OwnCallKind::Exact);
        c.transmit(s[8].2 + 0.05, s[8].2 + 2.0);
        let f = c.films(80.0).pop().unwrap();
        assert!(f.letters.iter().all(|l| l.voice == Voice::Dx));
        // the state is seen a quarter of a second late, or at once
        for late in [0.05, 0.3] {
            let mut b = Band {
                rec: b.rec.clone(),
                tx: TxGate::new(),
                now: 0.0,
            };
            b.transmit(end + late, end + 2.0);
            assert_eq!(slots(&b.films(80.0)[0]), ME);
        }
    }

    #[test]
    fn two_contacts_in_a_row_are_two_films_that_do_not_overlap() {
        let mut b = Band::new();
        for t in [20.0, 32.0] {
            b.answer("SP9QSO 5NN", 28.0, t, 6, OwnCallKind::Exact);
            b.transmit(t + 4.5, t + 6.0);
            b.send(0, DX_HZ, "TU", 28.0, t + 6.8);
        }
        let films = b.films(60.0);
        assert_eq!(films.len(), 2);
        assert!(films[0].pieces.last().unwrap().1 <= films[1].pieces[0].0 + EPS);
        assert!(films.iter().all(|f| slots(f) == ME));
    }

    #[test]
    fn the_callsign_in_the_thanks_belongs_to_the_same_contact() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        b.transmit(24.8, 26.5);
        b.answer("SP9QSO TU", 28.0, 27.2, 6, OwnCallKind::Exact);
        assert_eq!(b.films(80.0).len(), 1);
    }

    #[test]
    fn a_new_channel_number_at_the_same_tone_is_still_the_dx() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        b.transmit(24.8, 26.5);
        b.send(7, DX_HZ + 12.0, "TU", 28.0, 27.2);
        assert!(kinds(&b.films(60.0)[0]).contains(&SceneKind::Closing));
    }

    #[test]
    fn long_silences_are_cut_and_no_letter_of_the_dx_is_lost() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        b.send(0, DX_HZ, "TU", 28.0, 36.0);
        let f = b.films(80.0).pop().unwrap();
        assert_eq!(f.cuts().len(), 1);
        assert_eq!(f.letters.len(), 11);
        assert!(f.film_s < 20.0);
    }

    #[test]
    fn a_long_contact_is_shortened_and_the_callsign_stays_whole() {
        for wpm in [10.0, 14.0, 20.0, 28.0] {
            let mut b = Band::new();
            b.answer("SP9?", wpm, 20.0, 4, OwnCallKind::Partial);
            b.transmit(32.0, 40.0);
            let s = b.answer(
                "SP9QSO 5NN 5NN UR 599 IN KRAKOW",
                wpm,
                42.0,
                6,
                OwnCallKind::Exact,
            );
            let t = s.last().unwrap().2;
            b.transmit(t + 1.0, t + 12.0);
            b.send(0, DX_HZ, "TU", wpm, t + 13.0);
            let f = b.films(t + 90.0).pop().unwrap();
            assert_eq!(slots(&f), ME, "{wpm}");
            assert!(kinds(&f).contains(&SceneKind::Closing), "{wpm}");
            let own = f.scenes.iter().find(|s| s.kind == SceneKind::OwnCall);
            let own = own.unwrap();
            assert!((own.t1 - own.t0 - (s[5].2 - s[0].1)).abs() < 1e-6, "{wpm}");
        }
    }

    #[test]
    fn a_callsign_too_slow_for_a_film_has_none() {
        let mut b = Band::new();
        let long = "SP9QSO/QRP";
        b.answer(long, 5.2, 20.0, 10, OwnCallKind::Exact);
        assert!(b.rec.poll(long, &b.tx, 0.0, 200.0).is_empty());
        // at an ordinary speed the same callsign has one
        let mut b = Band::new();
        b.answer(long, 20.0, 20.0, 10, OwnCallKind::Exact);
        let f = b.rec.poll(long, &b.tx, 0.0, 200.0).pop().unwrap();
        check(&f);
        assert_eq!(slots(&f), long);
    }

    #[test]
    fn a_film_near_the_start_of_the_sound_is_not_too_short() {
        let mut b = Band::new();
        b.answer("SP9QSO", 30.0, 1.0, 6, OwnCallKind::Exact);
        let f = b.films(60.0).pop().unwrap();
        assert!((f.film_s - MIN_FILM_S).abs() < 1e-9);
        assert!(f.pieces[0].0 >= 0.0);
        // the sound of the callsign is gone
        assert!(b.rec.latest(ME, &b.tx, 3.0, 60.0).is_none());
    }

    #[test]
    fn callers_are_counted_by_the_callsigns_that_were_read() {
        let mut b = Band::new();
        b.send(1, 900.0, "K1QRZ", 28.0, 14.0);
        b.send(2, 1100.0, "OK1QRV", 28.0, 15.0);
        b.send(3, 1110.0, "OK1QRU", 28.0, 15.0);
        b.send(4, 1500.0, "TEE", 28.0, 15.0);
        b.send(5, 1700.0, "SP9QSO", 28.0, 15.0);
        let mut one = Band::new();
        one.send(1, 900.0, "K1QRZ", 28.0, 14.0);
        for (band, want) in [(&mut b, Some(2)), (&mut one, None)] {
            band.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
            let f = band.films(60.0).pop().unwrap();
            assert_eq!(f.callers, want);
            assert!(f.letters.iter().any(|l| l.voice == Voice::Other));
        }
    }

    #[test]
    fn bad_input_makes_no_film() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        assert!(b.rec.latest("", &b.tx, 0.0, 60.0).is_none());
        assert!(b.rec.latest(ME, &b.tx, f64::NAN, 60.0).is_none());
        let n = b.rec.letters.len();
        b.rec.on_char(0, &read(5, f64::NAN), DX_HZ);
        b.rec.on_char(0, &read(5, 61.0), f64::NAN);
        assert_eq!(b.rec.letters.len(), n);
        b.send(0, DX_HZ, "E", 28.0, 400.0);
        assert!(b.rec.calls.is_empty(), "older than the sound");
        b.rec.clear();
        assert!(b.rec.letters.is_empty());
    }

    #[test]
    fn the_shelf_keeps_the_last_ten() {
        let mut b = Band::new();
        b.answer("SP9QSO 5NN", 28.0, 20.0, 6, OwnCallKind::Exact);
        let f = b.films(60.0).pop().unwrap();
        let mut s = Shelf::new();
        let first = s.keep(f.clone(), vec![0i16; 4]);
        for _ in 0..SHELF_MAX {
            s.keep(f.clone(), vec![1]);
        }
        assert!(s.get(first).is_none() && s.iter().count() == SHELF_MAX);
        let newest = s.iter().next().unwrap().id;
        assert_eq!(s.get(newest).unwrap().sound, [1]);
        s.clear();
        assert!(s.iter().next().is_none() && s.keep(f, vec![]) > newest);
    }
}
