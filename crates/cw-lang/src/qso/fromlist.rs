//! The callsign that an exchange card takes from the list of callsigns (T67.20, SPEC §18 "Znak z listy"): a card reads a callsign in one transmission, the
//! list puts it together from all of them. Where the two differ by a letter or two and nobody knows the callsign of the card, the card shows that of the
//! list. Only what is shown changes: the trackers behind the cards know the callsign that they read.

use super::{Area, Areas, CardEngine, QsoBank};
use crate::calls::CallBook;
use crate::calltracker::{display_worthy, listed, CallCandidate};
use crate::cty::CtyTable;
use crate::exchtracker::ExchangeView;
use crate::roles::Role;
use crate::sender::{is_operator_call, without_portable_suffix, ONE_LETTER_MIN_LEN};
use cw_core::morse::morse_distance;
use cw_core::token::encode_lossy;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Most letters by which the callsign of the card and that of the list differ [P].
const LETTERS_APART: usize = 2;

/// Or the keying differs by so much, as [`morse_distance`] counts it: the same dots and dashes parted into other letters (`YL7BFF`, `YL7TIESF`) [P].
const KEYING_APART: f32 = 2.0;

/// A callsign that the book does not have is good enough for the run station when it was heard so many times [P].
const RUN_SEEN: u32 = 2;

/// The callsign of the list was heard at most so long before the exchange of a caller, seconds [P]. What the list heard for the first time later than this
/// after an exchange says nothing about it.
const HEARD_AGO_S: f64 = 60.0;

/// So many callsigns are kept of a channel, those heard last [P].
const CALLS_KEPT: usize = 64;

/// So many channels are kept, those with a callsign last [P].
const CHANNELS_KEPT: usize = 256;

/// So many changes of the one signal are kept: the list under the card is much shorter.
const SIGNALS_KEPT: usize = 64;

/// So many finished exchanges are looked at for the callers before the one of now.
const BEFORE_SCAN: usize = 32;

/// The answers of the book for so many callsigns are kept.
const ANSWERS_KEPT: usize = 1024;

/// Slack of the times of the final text against those of the raw one, seconds.
const SLACK_S: f64 = 1e-4;

/// A callsign of the list.
#[derive(Clone, Debug)]
struct Heard {
    id: u32,
    text: String,
    seen: u32,
    t_first: f64,
    t_last: f64,
}

/// The known callsigns, with what they were asked before: the cards ask for the same few callsigns at every refresh, and a `?` takes a look at every one of the
/// book.
#[derive(Clone, Debug, Default)]
struct Known {
    book: Arc<CallBook>,
    /// Whether the book has it, of each callsign that was asked for. A book never changes, a new one begins without answers.
    answers: RefCell<BTreeMap<String, bool>>,
}

impl Known {
    fn new(book: Arc<CallBook>) -> Self {
        Known {
            book,
            answers: RefCell::default(),
        }
    }

    /// Whether the book has `call`, whose `?` fits every letter.
    fn has(&self, call: &str) -> bool {
        let before = self.answers.try_borrow().ok();
        if let Some(known) = before.and_then(|a| a.get(call).copied()) {
            return known;
        }
        let known = match call.contains('?') {
            true => self.book.iter().any(|c| fits(call, c)),
            false => self.book.contains(call),
        };
        if let Ok(mut answers) = self.answers.try_borrow_mut() {
            if answers.len() >= ANSWERS_KEPT {
                answers.clear();
            }
            answers.insert(call.to_string(), known);
        }
        known
    }

    /// The same for a callsign that may have a portable suffix: it is known when it is known without.
    fn has_station(&self, call: &str) -> bool {
        let without = without_portable_suffix(call);
        self.has(call) || without != call && self.has(without)
    }
}

/// The list of callsigns, as the cards know it: by the channel of the newest word, also of channels that are long closed (the one card shows their exchanges).
#[derive(Clone, Debug, Default)]
pub(super) struct CallList {
    book: Option<Known>,
    channels: BTreeMap<u32, Vec<Heard>>,
    /// The mode has one signal ([`QsoBank::set_tone_calls`]).
    one: bool,
    /// The signals of that mode after the first one: when the operator left the one before, seconds, and the first number of a channel since then.
    signals: Vec<(f64, u32)>,
    /// The number that the next channel has at least: the cards forget the channels that closed long ago, and the signals are told apart by these numbers.
    next: u32,
    /// The channel and the time of the last character.
    last: Option<(u32, f64)>,
    /// What was sent until then was sent before the cards were cleared.
    cleared_s: Option<f64>,
}

impl CallList {
    /// An empty list (Clear). The final text of what was heard so far is not for it.
    pub(super) fn fresh(&self) -> Self {
        CallList {
            book: self.book.clone(),
            one: self.one,
            next: self.next,
            last: self.last,
            cleared_s: self.last.map(|(_, t)| t),
            ..CallList::default()
        }
    }

    /// Clear is taken back: this is the list from before, `since` the one from then on, which has the newer counts.
    pub(super) fn take_back(&mut self, since: CallList) {
        for (channel, calls) in since.channels {
            calls.into_iter().for_each(|h| self.put(channel, h));
        }
        self.signals.extend(since.signals);
        (self.book, self.one) = (since.book, since.one);
        (self.next, self.last) = (since.next, since.last);
    }

    /// The stream time begins again (a playback).
    pub(super) fn restart(&mut self) {
        (self.last, self.cleared_s) = (None, None);
    }

    /// The mode has one signal, or many.
    pub(super) fn set_one(&mut self, one: bool) {
        self.one = one;
    }

    /// Whether the mode has one signal.
    pub(super) fn is_one(&self) -> bool {
        self.one
    }

    /// The engine opened `channel`.
    pub(super) fn opened(&mut self, channel: u32) {
        self.next = self.next.max(channel.saturating_add(1));
    }

    /// A new session of the engine begins, whose channels have numbers of their own.
    pub(super) fn forget_numbers(&mut self) {
        self.next = 0;
    }

    /// A character of `channel` was heard at `t`.
    pub(super) fn heard(&mut self, channel: u32, t: f64) {
        self.last = Some((channel, t));
    }

    /// The list on the screen has `call`, whose newest word came from `channel`.
    pub(super) fn add(&mut self, channel: u32, call: &CallCandidate) {
        let heard = Heard {
            id: call.id,
            text: call.text.clone(),
            seen: call.seen,
            t_first: call.t_first,
            t_last: call.t_last,
        };
        self.put(channel, heard);
    }

    /// Whether the callsign `call` of a final text has a place on the list.
    pub(super) fn has_place(&self, call: &CallCandidate) -> bool {
        listed(call) && self.cleared_s.is_none_or(|t| call.t_last > t + SLACK_S)
    }

    /// One place for a callsign, as on the screen: that of its newest hearing.
    fn put(&mut self, channel: u32, heard: Heard) {
        for calls in self.channels.values_mut() {
            calls.retain(|h| h.id != heard.id);
        }
        if !self.channels.contains_key(&channel) && self.channels.len() >= CHANNELS_KEPT {
            let newest = |calls: &[Heard]| calls.iter().map(|h| h.t_last).reduce(f64::max);
            let silent = self.channels.iter().map(|(c, calls)| (newest(calls), *c));
            let silent =
                silent.min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((_, c)) = silent {
                self.channels.remove(&c);
            }
        }
        let calls = self.channels.entry(channel).or_default();
        calls.retain(|h| h.text != heard.text || h.text.contains('?'));
        if calls.len() >= CALLS_KEPT {
            calls.sort_by(|a, b| b.t_last.total_cmp(&a.t_last));
            calls.truncate(CALLS_KEPT - 1);
        }
        calls.push(heard);
    }

    /// `new` took over the card of the closed channel `old`: it is the same station.
    pub(super) fn take_over(&mut self, old: u32, new: u32) {
        let before = self.channels.remove(&old).unwrap_or_default();
        let now = self.channels.remove(&new).unwrap_or_default();
        before.into_iter().chain(now).for_each(|h| self.put(new, h));
    }

    /// The operator chose another signal at the stream time `now_s`: the channels that open from now on are of that one.
    pub(super) fn leave_all(&mut self, now_s: f64) {
        self.leave(now_s, self.next);
    }

    /// The same where the channel `first` of the other signal may be open.
    pub(super) fn leave(&mut self, now_s: f64, first: u32) {
        if self.signals.last().is_some_and(|(_, f)| *f == first) {
            return;
        }
        // (the time of the bank is up to half a second behind the last character)
        let left_s = self.last.map_or(now_s, |(_, t)| t.max(now_s));
        self.signals.push((left_s, first));
        if self.signals.len() > SIGNALS_KEPT {
            self.signals.remove(0);
        }
    }

    /// The number of the one signal that `channel` is of.
    fn signal_of(&self, channel: u32) -> usize {
        self.signals.partition_point(|(_, first)| *first <= channel)
    }

    /// The callsigns that were heard where the card of `channel` is; of the one card (`None`): on the signal of now, or on that of the exchange that stood on
    /// it at `then_s`. The one card of many signals has none.
    fn of_card(&self, channel: Option<u32>, then_s: Option<f64>) -> Vec<&Heard> {
        let signal = match (channel, then_s) {
            (Some(c), _) => return self.channels.get(&c).into_iter().flatten().collect(),
            (None, _) if !self.one => return Vec::new(),
            (None, Some(t)) => self.signals.partition_point(|(left_s, _)| *left_s < t),
            (None, None) => self.last.map_or(0, |(c, _)| self.signal_of(c)),
        };
        let here = |x: &(&u32, &Vec<Heard>)| self.signal_of(*x.0) == signal;
        let channels = self.channels.iter().filter(here);
        channels.flat_map(|(_, calls)| calls).collect()
    }

    /// Whether `call` was heard where the card of `channel` is now.
    pub(super) fn has(&self, channel: Option<u32>, call: &str) -> bool {
        self.of_card(channel, None).iter().any(|h| h.text == call)
    }
}

/// A callsign that a card has read.
struct Reading<'a> {
    call: &'a str,
    /// It is that of the station that calls CQ.
    runs: bool,
    /// The last word of its exchange, seconds; `None`: it is the station that calls CQ now.
    at_s: Option<f64>,
    /// It was read so more than once in the contact.
    repeated: bool,
}

/// The callsign of `list` that the card shows in the place of `read`, none that is `taken`; `None`: the card shows its own.
fn instead<'a>(
    list: &[&'a Heard],
    book: &Known,
    read: &Reading,
    taken: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    // a callsign read twice alike is no slip of the reading, whoever knows it (T67.46a)
    if read.repeated || !display_worthy(read.call) {
        return None;
    }
    let known_then = |h: &&&Heard| read.at_s.is_none_or(|t| h.t_first <= t + HEARD_AGO_S);
    let then = || list.iter().filter(known_then);
    // 1. somebody knows the callsign of the card. A callsign with `/P` is known when it is known without
    let without = without_portable_suffix(read.call);
    let is_it =
        |h: &Heard| fits(read.call, &h.text) || without != read.call && fits(without, &h.text);
    if then().any(|h| is_it(h)) {
        return None;
    }
    let ago = |h: &Heard| read.at_s.map_or(0.0, |t| t - h.t_last);
    let best = then()
        // 2. a whole callsign a letter or two away
        .filter(|h| !h.text.contains('?') && !far_apart(read.call, &h.text))
        .map(|h| (letters_apart(read.call, &h.text), *h))
        .filter(|(apart, _)| (1..=LETTERS_APART).contains(apart))
        // 4. the caller was heard with it not long ago
        .filter(|(_, h)| read.runs || ago(h) <= HEARD_AGO_S)
        // 3. it is known, or that of the run station and heard more than once
        .map(|(apart, h)| (apart, book.has_station(&h.text), h))
        .filter(|(_, known, h)| *known || read.runs && h.seen >= RUN_SEEN)
        .filter(|(.., h)| !taken(&h.text))
        .min_by(|(a, a_known, x), (b, b_known, y)| {
            a.cmp(b)
                .then(b_known.cmp(a_known))
                .then(y.seen.cmp(&x.seen))
                .then(y.t_last.total_cmp(&x.t_last))
        });
    // (1., the book)
    let (.., best) = best?;
    (!book.has_station(read.call)).then_some(best.text.as_str())
}

/// Whether the two can be one callsign: a `?` stands for any letter.
fn fits(a: &str, b: &str) -> bool {
    let same = |(a, b): (u8, u8)| a == b || a == b'?' || b == b'?';
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(same)
}

/// Whether the callsign of the card has more letters that the one of the list does not have at all than [`LETTERS_APART`]. Each of them was changed or added,
/// so nobody has to count further ([`letters_apart`]): most of the list is so.
fn far_apart(card: &str, listed: &str) -> bool {
    let strange = |b: &u8| *b != b'?' && !listed.as_bytes().contains(b);
    card.as_bytes().iter().filter(|b| strange(b)).count() > LETTERS_APART
}

/// How many letters were changed, left out or added between the callsign of the card, whose `?` fits every letter, and that of the list. Where one is longer
/// by more than [`LETTERS_APART`], that is enough to know.
fn letters_apart(card: &str, listed: &str) -> usize {
    let longer = card.len().abs_diff(listed.len());
    if longer > LETTERS_APART {
        return longer;
    }
    let listed = listed.as_bytes();
    // (the cards ask this of the whole list at every refresh: a callsign needs no memory of its own)
    let (mut short, mut long) = ([0; 16], Vec::new());
    let row = match short.get_mut(..=listed.len()) {
        Some(row) => row,
        None => {
            long.resize(listed.len() + 1, 0);
            &mut long[..]
        }
    };
    row.iter_mut().enumerate().for_each(|(i, x)| *x = i);
    for (i, a) in card.bytes().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in listed.iter().enumerate() {
            let changed = before + usize::from(a != *b && a != b'?');
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    row[listed.len()]
}

/// Whether the reading `now` may be a slip in the callsign `sure`, not another station: a letter or two (one in a short callsign, which has many near it), about
/// the same keying, or `sure` read with more before or after it as one word.
fn may_be_slip(now: &str, sure: &str) -> bool {
    let short = usize::from(sure.len() < ONE_LETTER_MIN_LEN);
    letters_apart(now, sure) <= LETTERS_APART - short
        || now.len() > sure.len() + LETTERS_APART && now.contains(sure)
        || morse_distance(&encode_lossy(now), &encode_lossy(sure)) <= KEYING_APART
}

impl QsoBank {
    /// The known callsigns, for those that the cards take from the list (T67.20). Without them nobody can say that a callsign is not known, so the cards show
    /// what they read.
    pub fn set_book(&mut self, book: Option<Arc<CallBook>>) {
        self.list.book = book.map(Known::new);
    }

    /// What the card of `channel` (`None`: the one card), which shows `areas`, has read itself where the callsign is one of the list (T67.20): of the run area
    /// and of the caller area; also where the tracker of the exchange took it from there ([`crate::exchtracker::ExchangeTracker::set_call`], T67.46d). `None`
    /// for a callsign that it has read as it shows it, or has from the label at the tone.
    pub fn read_on(&self, channel: Option<u32>, areas: &Areas) -> [Option<String>; 2] {
        // (without the book only the station that calls CQ may have another callsign, in the other area when the operator swapped the roles)
        let swapped = || match channel {
            Some(c) => self.roles_swapped_on(c),
            None => self.main_swap_raw().swapped,
        };
        let (may, all) = (self.takes_from_list(), self.list.book.is_some());
        let (of_run, of_caller) = (may && (all || !swapped()), may && (all || swapped()));
        let raw = self.without_logged(channel, self.areas_raw(channel, None));
        let both = [
            (raw.run, &areas.run, of_run),
            (raw.caller, &areas.caller, of_caller),
        ];
        both.map(|(raw, shown, by_list)| {
            let its = raw.exchange.filter(|x| x.call == raw.call);
            let noted = its.and_then(|x| x.read);
            let other = |c: &String| c != "?" && shown.call.as_ref().is_some_and(|s| s != c);
            noted.or(raw.call.filter(|_| by_list)).filter(other)
        })
    }

    /// The newest `n` finished exchanges of the card that is shown, oldest first, and the one of now when it has a report, with the callsigns that the card has
    /// read itself: the quiz asks about what stands in the text.
    pub fn exchanges_as_read(&self, n: usize, zones: Option<&CtyTable>) -> Vec<ExchangeView> {
        let now = self.view_as_read(zones).filter(|v| v.report.is_some());
        let mut all = self.previous_as_read(n, zones);
        all.extend(now);
        all
    }

    /// The callers before the one of now on the card of `channel` (`None`: the one card), as the card has read them itself, each with the last word of its
    /// exchange: a contact that is logged late may be that of one of these, and not of a similar callsign that the card shows by the list.
    pub fn callers_before(&self, channel: Option<u32>) -> Vec<(String, f64)> {
        let list = match channel {
            Some(c) => self.channel_previous_as_read(c, BEFORE_SCAN, None),
            None => self.previous_as_read(BEFORE_SCAN, None),
        };
        let callers = list.into_iter().filter(|x| x.role != Role::Run);
        let named = callers.filter(|x| x.call_is_sender);
        named.filter_map(|x| Some((x.call?, x.t_last))).collect()
    }

    /// The exchange now of the card that is shown (`None` before the first report); on the `Automaton` engine the automaton's.
    pub fn view(&self, zones: Option<&CtyTable>) -> Option<ExchangeView> {
        let now = self.view_as_read(zones).into_iter().collect();
        self.as_shown(None, now, true, zones).pop()
    }

    /// The newest `n` finished exchanges of the card that is shown, oldest first; on the `Automaton` engine the automaton's list.
    pub fn previous(&self, n: usize, zones: Option<&CtyTable>) -> Vec<ExchangeView> {
        self.as_shown(None, self.previous_as_read(n, zones), false, zones)
    }

    /// The newest `n` exchanges of one channel's card, oldest first (the list under the card follows the card, RU-7). The
    /// card of a channel that has none: the list is empty.
    pub fn channel_previous(
        &self,
        channel: u32,
        n: usize,
        zones: Option<&CtyTable>,
    ) -> Vec<ExchangeView> {
        let list = self.channel_previous_as_read(channel, n, zones);
        self.as_shown(Some(self.resolve(channel)), list, false, zones)
    }

    /// Whether the cards that are shown may have another callsign than the one they read.
    fn takes_from_list(&self) -> bool {
        self.engine != CardEngine::Automaton
    }

    /// [`instead`] for a callsign on the card of `channel`, in an exchange of now or (`then`) of the list under it. `others`: the other station of the card.
    fn call_of_list(
        &self,
        channel: Option<u32>,
        read: &Reading,
        then: bool,
        others: [Option<&str>; 2],
    ) -> Option<String> {
        let own = self.main.own_call();
        let is_own = |c: &str| own.is_some_and(|o| is_operator_call(o, c));
        if is_own(read.call) {
            return None;
        }
        let book = self.list.book.as_ref();
        let list = self.list.of_card(channel, read.at_s.filter(|_| then));
        // (a portable suffix makes no other station)
        let same = |a: &str, b: &str| without_portable_suffix(a) == without_portable_suffix(b);
        let taken = |c: &str| others.iter().flatten().any(|o| same(o, c)) || is_own(c);
        // the station that calls CQ: a callsign that it has sent in two transmissions stands until another one is as certain (T67.48); only one that the book
        // has takes its place from the list, as before. The one card of many signals has many such stations
        let card = match channel {
            Some(c) => self.channels.get(&c),
            None => self.list.is_one().then_some(&self.main),
        };
        let known = |c: &str| book.is_some_and(|b| b.has_station(c));
        let sure = card.filter(|_| read.runs && read.at_s.is_none());
        let certain = |now| sure.and_then(|m| m.tracker.certain_run(now, may_be_slip, known));
        if let Some(sure) = certain(read.call).filter(|c| !taken(c)) {
            let of_it = Reading {
                call: sure,
                repeated: read.repeated && sure == read.call,
                ..*read
            };
            let listed = book.and_then(|b| instead(&list, b, &of_it, taken));
            // (not one that stood beside it in one transmission)
            let better = listed.filter(|c| known(c) && certain(c) != Some(sure));
            let shown = better.unwrap_or(sure);
            return (shown != read.call).then(|| shown.to_string());
        }
        instead(&list, book?, read, taken).map(str::to_string)
    }

    /// Puts the callsigns of the list on the card of `channel` (`None`: the one card), which has read `areas`. `swapped`: the operator swapped the roles, so the
    /// run station stands in the area of the caller; `named`: that station has its callsign from the label at the tone.
    pub(super) fn take_from_list(
        &self,
        channel: Option<u32>,
        areas: &mut Areas,
        (swapped, named): (bool, bool),
        zones: Option<&CtyTable>,
    ) {
        if !self.takes_from_list() {
            return;
        }
        let (run, caller) = match swapped {
            true => (&mut areas.caller, &mut areas.run),
            false => (&mut areas.run, &mut areas.caller),
        };
        let last = |a: &Area| a.exchange.as_ref().map(|x| x.t_last);
        // a caller who has sent no exchange yet was named in the newest one
        let newest = || {
            let card = channel.map_or(Some(&self.main), |c| self.channels.get(&c));
            let now = card.and_then(|card| card.view(None)).map(|x| x.t_last);
            now.into_iter().chain(last(run)).reduce(f64::max)
        };
        let caller_s = last(caller).or_else(newest);
        let tracker = channel
            .map_or(Some(&self.main), |c| self.channels.get(&c))
            .map(|card| &card.tracker);
        let of_exchange = |a: &Area, call: &str| {
            let x = a.exchange.as_ref();
            x.is_some_and(|x| x.call_repeated && x.call.as_deref() == Some(call))
        };
        let noted = [&*run, &*caller].map(|a| {
            let call = a.call.as_deref();
            call.filter(|c| of_exchange(a, c)).map(str::to_string)
        });
        let repeated = |call: &str| {
            noted.iter().flatten().any(|c| c == call) || tracker.is_some_and(|t| t.repeated(call))
        };
        let (run_read, caller_read) = (run.call.clone(), caller.call.clone());
        let reading = |call: &Option<String>, runs, at_s, others| {
            let call = call.as_deref()?;
            let repeated = repeated(call);
            let read = Reading {
                call,
                runs,
                at_s,
                repeated,
            };
            self.call_of_list(channel, &read, false, others)
        };
        let run_call = match named {
            true => None,
            false => reading(&run_read, true, None, [caller_read.as_deref(), None]),
        };
        let others = [run_read.as_deref(), run_call.as_deref()];
        let caller_call = reading(&caller_read, false, caller_s, others);
        let names = [(run_read, run_call), (caller_read, caller_call)];
        for (area, (_, call)) in [run, caller].into_iter().zip(&names) {
            if let Some(call) = call {
                let x = area.exchange.take();
                area.exchange = x.map(|x| self.of_station(x, call, zones));
                area.call = Some(call.clone());
            }
            // the station that the exchange was sent to has one name on the card
            let to = area.to.as_ref();
            let to = names
                .iter()
                .find(|(read, _)| read.is_some() && read.as_ref() == to);
            if let Some((_, Some(call))) = to {
                area.to = Some(call.clone());
            }
        }
    }

    /// The exchange `x` with the callsign `call`, against which its zone is checked.
    fn of_station(&self, x: ExchangeView, call: &str, zones: Option<&CtyTable>) -> ExchangeView {
        let x = ExchangeView {
            call: Some(call.to_string()),
            read: x.read.or(x.call),
            zone_ok: None,
            zone_note: None,
            ..x
        };
        match zones {
            Some(table) => self.main.tracker.check_view(x, table),
            None => x,
        }
    }

    /// The exchanges `list` of the card of `channel` (`None`: the one card), the one of `now` or finished ones, with the callsigns as the card shows them.
    fn as_shown(
        &self,
        channel: Option<u32>,
        list: Vec<ExchangeView>,
        now: bool,
        zones: Option<&CtyTable>,
    ) -> Vec<ExchangeView> {
        if !self.takes_from_list() || list.is_empty() {
            return list;
        }
        let card = channel.map_or(Some(&self.main), |c| self.channels.get(&c));
        let run = card.and_then(|card| card.tracker.area_run_call());
        let run_call = run.and_then(|call| {
            let read = Reading {
                call,
                runs: true,
                at_s: None,
                repeated: card.is_some_and(|card| card.tracker.repeated(call)),
            };
            self.call_of_list(channel, &read, false, [None, None])
        });
        let shown = |x: ExchangeView| {
            let runs = x.role == Role::Run;
            let call = x.call.as_deref().filter(|_| x.call_is_sender)?;
            let read = Reading {
                call,
                runs,
                at_s: (!runs || !now).then_some(x.t_last),
                repeated: x.call_repeated,
            };
            let others = match runs {
                true => [x.lead.as_deref(), None],
                false => [run, run_call.as_deref()],
            };
            let call = self.call_of_list(channel, &read, !now, others)?;
            Some(self.of_station(x, &call, zones))
        };
        let shown = |x: ExchangeView| shown(x.clone()).unwrap_or(x);
        list.into_iter().map(shown).collect()
    }

    /// The `label` that was made of what the card of `channel` has read, with the callsign that the card shows.
    pub(super) fn label_as_shown(&self, channel: u32, label: String) -> String {
        if !self.takes_from_list() {
            return label;
        }
        let read = self.areas_raw(Some(channel), None);
        let mut shown = read.clone();
        let swapped = self.roles_swapped_on(channel);
        self.take_from_list(Some(channel), &mut shown, (swapped, false), None);
        // `CQ DL1ABC`, `DL1ABC`, `DL1ABC?`
        let call = label.trim_start_matches("CQ ").trim_end_matches('?');
        let areas = [(&read.run, &shown.run), (&read.caller, &shown.caller)];
        let area = areas.iter().find(|(a, _)| a.call.as_deref() == Some(call));
        match area.and_then(|(_, shown)| shown.call.as_deref()) {
            Some(shown) => label.replacen(call, shown, 1),
            None => label,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AtTone, SwapState, ToldCall, ToneCall};
    use super::*;
    use crate::calltracker::{CallTracker, TrackerConfig};
    use crate::exchange::ExchangeFormat;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::{encode, SPACE};

    fn book(calls: &str) -> Arc<CallBook> {
        let calls = calls.split(' ').map(str::to_string);
        Arc::new(CallBook::from_calls(calls))
    }

    #[test]
    fn letters_apart_counts_what_was_changed_left_out_or_added() {
        for (card, listed, apart) in [
            ("K1ABC", "K1ABC", 0),
            ("K1ABX", "K1ABC", 1),
            ("K1AB", "K1ABC", 1),
            ("K1AABC", "K1ABC", 1),
            ("K1BAC", "K1ABC", 2),
            ("K1B", "K1ABC", 2),
            ("W2AX", "K1ABC", 4),
            ("", "K1A", 3),
            // a `?` of the card is any letter, but still one letter
            ("?1A?C", "K1ABC", 0),
            ("K?ABX", "K1ABC", 1),
            ("K1A?BC", "K1ABC", 1),
            // that of the list is none
            ("K1ABC", "K1?BC", 1),
            // longer than any callsign
            ("SP/DL1ABC/SP9XYZ/MM", "SP/DL1ABD/SP9XYZ/M", 2),
        ] {
            assert_eq!(letters_apart(card, listed), apart, "{card} {listed}");
            // the quick look never says so of two that are near
            assert!(!far_apart(card, listed) || apart > LETTERS_APART);
        }
    }

    #[test]
    fn a_callsign_with_other_letters_is_far_without_counting() {
        assert!(far_apart("W2XYZ", "K1ABC") && far_apart("K2XYC", "K1ABC"));
        assert!(!far_apart("K2XBC", "K1ABC") && !far_apart("K?XY?", "K1ABC"));
        // the same letters in another order: that takes counting
        assert!(!far_apart("CBA1K", "K1ABC") && letters_apart("CBA1K", "K1ABC") > 2);
    }

    /// The book is asked once for a callsign, whatever number of refreshes the card stays, and a new book is asked again.
    #[test]
    fn the_book_is_read_once_for_a_callsign_that_stays_on_the_card() {
        let known = Known::new(book("K1ABC DL1ABC"));
        let asked = |known: &Known| known.answers.borrow().clone();
        for _ in 0..3 {
            let calls = ["K1AB?", "K2AB?", "K1ABC", "DL1ABC/P", "DL1AB?/P"];
            let has = calls.map(|c| known.has_station(c));
            assert_eq!(has, [true, false, true, true, true]);
            assert_eq!(asked(&known).len(), 7);
        }
        // what was answered is not looked for again
        let answers = BTreeMap::from([("K2AB?".to_string(), true)]);
        let told = Known {
            answers: RefCell::new(answers),
            ..known
        };
        assert!(told.has("K2AB?"));
        for i in 0..2 * ANSWERS_KEPT {
            told.has(&format!("K{i}A"));
        }
        assert!(asked(&told).len() <= ANSWERS_KEPT);
        // the cards ask so, and another book knows other callsigns
        let (mut air, _) = Air::contact(true, "5NN 15");
        let answers = |b: &QsoBank| asked(b.list.book.as_ref().unwrap());
        assert_eq!(air.card(Some(0))[3], "SM8AEC");
        assert_eq!(answers(&air.bank).get("SM8AEC"), Some(&false));
        air.bank.set_book(Some(book("SP8ABC SM8AEC")));
        assert!(answers(&air.bank).is_empty());
        assert_eq!(air.card(Some(0))[1], "SM8AEC");
    }

    /// A callsign on the list: its text, how often it was heard, first and last.
    type Entry = (&'static str, u32, f64, f64);

    /// What a card shows for `call`; the last word of a caller's exchange was at 100 s.
    fn shows(call: &str, runs: bool, list: &[Entry], taken: &str) -> Option<String> {
        let list: Vec<Heard> = (list.iter().zip(0..))
            .map(|((text, seen, t_first, t_last), id)| Heard {
                id,
                text: (*text).to_string(),
                seen: *seen,
                t_first: *t_first,
                t_last: *t_last,
            })
            .collect();
        let read = Reading {
            call,
            runs,
            at_s: (!runs).then_some(100.0),
            repeated: false,
        };
        let known = Known::new(book("K1A K1ABC K1ABD N1ABC W1AW W1AW/M DL1ABC"));
        let list: Vec<&Heard> = list.iter().collect();
        instead(&list, &known, &read, |c| c == taken).map(str::to_string)
    }

    #[test]
    fn each_condition_alone_decides_whether_the_callsign_of_the_list_is_shown() {
        const NEAR: Entry = ("K1ABC", 1, 90.0, 91.0);
        const UNKNOWN: Entry = ("K1ABZ", 1, 90.0, 91.0);
        type Case = (
            &'static str,
            &'static str,
            &'static [Entry],
            Option<&'static str>,
        );
        let callers: [Case; 26] = [
            ("nobody knows it", "K1ABX", &[NEAR], Some("K1ABC")),
            // 1. it is on the list
            ("on the list", "K1ABZ", &[NEAR, UNKNOWN], None),
            ("a ? of the card", "K1AB?", &[NEAR], None),
            (
                "a ? of the list",
                "K1ABX",
                &[NEAR, ("K?ABX", 1, 90.0, 91.0)],
                None,
            ),
            // ... or in the book
            ("in the book", "K1ABD", &[NEAR], None),
            ("a ? that the book has", "N1AB?", &[NEAR], None),
            ("a ? that it has not", "K?ABX", &[NEAR], Some("K1ABC")),
            // a portable station is no other reading of its callsign
            (
                "/P, on the list",
                "DL1ABC/P",
                &[("DL1ABC", 1, 90.0, 91.0)],
                None,
            ),
            (
                "/P, in the book",
                "W1AW/P",
                &[("W1AW/M", 1, 90.0, 91.0)],
                None,
            ),
            // 2. a letter or two: changed, left out, added
            ("two changed", "K1XBX", &[NEAR], Some("K1ABC")),
            ("three changed", "K2XBX", &[NEAR], None),
            ("left out", "K1AB", &[NEAR], Some("K1ABC")),
            ("two left out", "K1B", &[NEAR], Some("K1ABC")),
            ("added", "K1ABCE", &[NEAR], Some("K1ABC")),
            ("two added", "K1EABCE", &[NEAR], Some("K1ABC")),
            // ... and a whole callsign
            (
                "a list with a ?",
                "K1ABX",
                &[("K1?BC", 1, 90.0, 91.0)],
                None,
            ),
            // 3. the book knows it, however often it was heard
            (
                "not in the book",
                "K1ABX",
                &[("K1ABZ", 9, 90.0, 91.0)],
                None,
            ),
            // ... also with a portable suffix
            (
                "/P, the book has it without",
                "K1AXC/P",
                &[("K1ABC/P", 1, 90.0, 91.0)],
                Some("K1ABC/P"),
            ),
            (
                "/P, the book has it neither way",
                "K1AXZ/P",
                &[("K1ABZ/P", 1, 90.0, 91.0)],
                None,
            ),
            // 4. a minute
            (
                "60 s ago",
                "K1ABX",
                &[("K1ABC", 1, 39.0, 40.0)],
                Some("K1ABC"),
            ),
            ("longer ago", "K1ABX", &[("K1ABC", 1, 39.0, 39.9)], None),
            (
                "60 s later",
                "K1ABX",
                &[("K1ABC", 1, 160.0, 161.0)],
                Some("K1ABC"),
            ),
            ("later still", "K1ABX", &[("K1ABC", 1, 160.1, 161.0)], None),
            // what was heard so late does not make the callsign of the card a known one either
            (
                "on the list later",
                "K1ABZ",
                &[NEAR, ("K1ABZ", 1, 160.1, 161.0)],
                Some("K1ABC"),
            ),
            // no callsign, and one that is not shown
            ("a sender not known", "?", &[("K1A", 1, 90.0, 91.0)], None),
            ("too little of it", "?2???", &[NEAR], None),
        ];
        for (what, call, list, shown) in callers {
            assert_eq!(shows(call, false, list, "").as_deref(), shown, "{what}");
        }
        let run: [Case; 9] = [
            ("known", "K1ABX", &[NEAR], Some("K1ABC")),
            ("on the list", "K1ABZ", &[NEAR, UNKNOWN], None),
            ("in the book", "K1ABD", &[NEAR], None),
            // 3. or heard twice
            ("heard once", "K1ABX", &[UNKNOWN], None),
            (
                "heard twice",
                "K1ABX",
                &[("K1ABZ", 2, 90.0, 91.0)],
                Some("K1ABZ"),
            ),
            ("three changed", "K2XBX", &[("K1ABZ", 2, 90.0, 91.0)], None),
            // ... but not with a `?`
            ("a ?", "K1ABX", &[("K1?BC", 2, 90.0, 91.0)], None),
            // 4. is for callers
            (
                "long ago",
                "K1ABX",
                &[("K1ABC", 1, 1.0, 2.0)],
                Some("K1ABC"),
            ),
            // the station signs with `/P`, and the card has read it once without
            (
                "/P",
                "DL1ABX",
                &[("DL1ABX/P", 2, 90.0, 91.0)],
                Some("DL1ABX/P"),
            ),
        ];
        for (what, call, list, shown) in run {
            assert_eq!(shows(call, true, list, "").as_deref(), shown, "{what}");
        }
    }

    #[test]
    fn of_several_callsigns_the_nearest_the_known_the_most_heard_and_the_newest_wins_in_this_order()
    {
        type Case = (&'static str, &'static [Entry], &'static str);
        let cases: [Case; 5] = [
            // `N1ABC` is two letters away, known and heard often
            (
                "nearer",
                &[("N1ABC", 9, 80.0, 99.0), ("K1ABZ", 2, 80.0, 81.0)],
                "K1ABZ",
            ),
            (
                "known",
                &[("K1ABZ", 9, 80.0, 99.0), ("K1ABC", 1, 80.0, 81.0)],
                "K1ABC",
            ),
            (
                "more often",
                &[("K1ABC", 1, 80.0, 99.0), ("K1ABD", 2, 80.0, 81.0)],
                "K1ABD",
            ),
            (
                "newer",
                &[("K1ABD", 2, 80.0, 99.0), ("K1ABC", 2, 80.0, 81.0)],
                "K1ABD",
            ),
            (
                "newer",
                &[("K1ABD", 2, 80.0, 81.0), ("K1ABC", 2, 80.0, 99.0)],
                "K1ABC",
            ),
        ];
        for (what, list, best) in cases {
            assert_eq!(
                shows("K1ABX", true, list, "").as_deref(),
                Some(best),
                "{what}"
            );
        }
        // the other station of the card is not taken, the next one is
        let both: [Entry; 2] = [("K1ABC", 5, 80.0, 81.0), ("K1ABD", 1, 80.0, 81.0)];
        assert_eq!(
            shows("K1ABX", false, &both, "K1ABC").as_deref(),
            Some("K1ABD")
        );
        assert_eq!(shows("K1ABX", false, &both[..1], "K1ABC"), None);
    }

    /// A bank as both editions feed it, with the callsign trackers of the engine: of the first reading and of the final text.
    struct Air {
        bank: QsoBank,
        calls: [CallTracker; 2],
        /// The channels have a second opinion.
        second: bool,
    }

    impl Air {
        /// The operator is SP9XYZ and hears one signal; the book has the callsigns `known`.
        fn new(known: &str, second: bool) -> Self {
            let book = book(known);
            let mut bank = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            bank.set_book(Some(book.clone()));
            bank.set_collect_channels(true);
            bank.set_tone_calls(Vec::new(), true);
            let tracker = || CallTracker::new(TrackerConfig::default(), Some(book.clone()));
            let calls = [tracker(), tracker()];
            Air {
                bank,
                calls,
                second,
            }
        }

        /// The first reading of what `channel` sent from `t0` on, ten characters a second. The channels are 100 Hz from each other.
        fn read(&mut self, channel: u32, t0: f64, text: &str) -> Vec<DecodedChar> {
            let tokens = encode(text).unwrap().into_iter().chain([SPACE]);
            let at = |(i, token)| DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
            let chars: Vec<DecodedChar> = tokens.enumerate().map(at).collect();
            for ch in &chars {
                self.bank.hear(channel, ch, self.second);
                let hz = 500.0 + 100.0 * f64::from(channel);
                if let Some(c) = self.calls[0].push(channel, hz, ch) {
                    self.bank.candidate(&c, self.second);
                }
            }
            self.bank.tick(t0 + 0.1 * chars.len() as f64);
            chars
        }

        /// The second opinion reads `text`, as long as it is, where the first reading had `raw`.
        fn judge(&mut self, channel: u32, raw: &[DecodedChar], text: &str) {
            let tokens = encode(text).unwrap().into_iter().chain([SPACE]);
            let at = |(token, ch): (u8, &DecodedChar)| DecodedChar::new(token, ch.time_s, 1.0);
            let chars: Vec<DecodedChar> = tokens.zip(raw).map(at).collect();
            assert_eq!(chars.len(), raw.len(), "{text}");
            let hz = 500.0 + 100.0 * f64::from(channel);
            let calls = chars
                .iter()
                .filter_map(|ch| self.calls[1].push(channel, hz, ch));
            let calls: Vec<CallCandidate> = calls.collect();
            let end = chars[chars.len() - 1].time_s;
            self.bank.final_text(channel, end, &chars, &calls);
            self.bank.tick(end + 0.5);
        }

        /// Both read the same.
        fn say(&mut self, channel: u32, t0: f64, text: &str) {
            let raw = self.read(channel, t0, text);
            if self.second {
                self.judge(channel, &raw, text);
            }
        }

        /// The run station and the caller on the card of `channel` (`None`: the one card), and what the card has read itself in their places.
        fn card(&self, channel: Option<u32>) -> [String; 4] {
            let areas = self.areas(channel);
            let [run, caller] = self.bank.read_on(channel, &areas);
            [areas.run.call, areas.caller.call, run, caller].map(|c| c.unwrap_or_default())
        }

        fn areas(&self, channel: Option<u32>) -> Areas {
            let cards = self.bank.channel_cards(None);
            match channel {
                Some(c) => (cards.into_iter().find(|x| x.channel == c)).unwrap().areas,
                None => self.bank.areas(None),
            }
        }

        /// DL1ABC, which the book does not have, calls CQ, and SP8ABC, which it has, answers. The first reading of the next transmission has another letter or
        /// two in the callsign of the caller, who sends `report`.
        fn contact(per_channel: bool, report: &str) -> (Self, [Vec<DecodedChar>; 2]) {
            Air::contact_on(CardEngine::Legacy, per_channel, report)
        }

        fn contact_on(
            engine: CardEngine,
            per_channel: bool,
            report: &str,
        ) -> (Self, [Vec<DecodedChar>; 2]) {
            let mut air = Air::new("SP8ABC", true);
            air.bank.set_engine(engine);
            air.bank.set_per_channel(per_channel);
            air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
            air.say(0, 10.0, "SP8ABC");
            let answer = air.read(0, 14.0, "SM8AEC 5NN 14");
            let report = air.read(0, 20.0, report);
            (air, [answer, report])
        }
    }

    fn table() -> CtyTable {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../databases/cty.dat");
        CtyTable::load(std::path::Path::new(path)).unwrap()
    }

    #[test]
    fn the_card_shows_the_callsign_of_the_list_and_remembers_its_own() {
        for channel in [None, Some(0)] {
            let (air, _) = Air::contact(channel.is_some(), "5NN 15");
            assert_eq!(air.card(channel), ["DL1ABC", "SP8ABC", "", "SM8AEC"]);
            // the exchange is that of the station that is shown, and so is the check of its zone: a Swede would send 14
            let zones = table();
            let caller = |b: &QsoBank| match channel {
                Some(_) => b.channel_cards(Some(&zones)).remove(0).areas.caller,
                None => b.areas(Some(&zones)).caller,
            };
            let x = caller(&air.bank).exchange.unwrap();
            assert_eq!(
                (x.call.as_deref(), x.field.as_deref()),
                (Some("SP8ABC"), Some("15"))
            );
            assert_eq!(x.zone_note, None);
            let read = air.bank.cards_as_heard(Some(&zones));
            for areas in &read {
                let x = areas.caller.exchange.as_ref().unwrap();
                assert_eq!(areas.caller.call.as_deref(), Some("SM8AEC"));
                assert_eq!(x.zone_note.as_ref().unwrap().call, "SM8AEC");
            }
            // without the known callsigns nobody can say which one is not known
            let mut plain = air.bank.clone();
            plain.set_book(None);
            assert_eq!(caller(&plain).call.as_deref(), Some("SM8AEC"));
            assert_eq!(plain.read_on(channel, &air.areas(channel)), [None, None]);
            // a zone that fits only the callsign that was read is noted beside that of the list
            let (air, _) = Air::contact(channel.is_some(), "5NN 14");
            let x = caller(&air.bank).exchange.unwrap();
            assert_eq!(x.zone_note.unwrap().call, "SP8ABC");
            for areas in air.bank.cards_as_heard(Some(&zones)) {
                assert_eq!(areas.caller.exchange.unwrap().zone_note, None);
            }
        }
    }

    #[test]
    fn what_the_second_opinion_reads_later_is_on_the_card_at_once() {
        for channel in [None, Some(0)] {
            let (mut air, [answer, report]) = Air::contact(channel.is_some(), "5NN 15");
            // the callsign of the list is no first reading, unlike the rest of the exchange, and no value that the second opinion has put on the card
            let areas = air.areas(channel);
            let [_, caller] = air.bank.unjudged(channel, &areas);
            assert_eq!(caller, [false, true, true, false]);
            assert_eq!(
                air.bank.put_on(channel, &areas),
                [const { [const { None }; 4] }; 2]
            );
            let mut other = Air {
                bank: air.bank.clone(),
                calls: Air::new("SP8ABC", true).calls,
                second: true,
            };
            // it reads the callsign of the list: the card has it itself now
            air.judge(0, &answer, "SP8ABC 5NN 14");
            air.judge(0, &report, "5NN 15");
            assert_eq!(air.card(channel), ["DL1ABC", "SP8ABC", "", ""]);
            // it reads another callsign, which comes on the list: that one stands on the card, though nobody knows it
            other.judge(0, &answer, "SM8AEC 5NN 14");
            other.judge(0, &report, "5NN 15");
            assert_eq!(other.card(channel), ["DL1ABC", "SM8AEC", "", ""]);
        }
    }

    #[test]
    fn what_the_card_has_read_is_known_as_long_as_it_shows_another_callsign() {
        // T67.46d: K1ABC worked before, K1ABE is heard once; with and without the known callsigns, on both kinds of card
        for (channel, known) in [
            (None, "K1ABC"),
            (Some(0), "K1ABC"),
            (None, ""),
            (Some(0), ""),
        ] {
            let mut air = Air::new(known, true);
            if known.is_empty() {
                air.bank.set_book(None);
            }
            air.bank.set_per_channel(channel.is_some());
            for (t, text) in [
                (1.0, "CQ TEST DL1ABC DL1ABC TEST"),
                (8.0, "K1ABC"),
                (12.0, "K1ABC 5NN 14"),
                (16.0, "TU DL1ABC TEST"),
                (20.0, "K1ABE"),
                (24.0, "5NN 14"),
                (28.0, "5NN 15"),
            ] {
                air.say(0, t, text);
                let shown = air.areas(channel);
                let [_, caller, _, read] = air.card(channel);
                // (at 20 s it still has the contact before)
                if t < 24.0 {
                    assert_eq!(read, "", "{t}");
                    continue;
                }
                // whoever put K1ABC there, the list or the tracker of the exchange, the card says what it has read
                match caller.as_str() {
                    "K1ABC" => assert_eq!(read, "K1ABE", "{t} {known:?} {channel:?}"),
                    "K1ABE" => assert_eq!(read, ""),
                    _ => {}
                }
                let x = shown
                    .caller
                    .exchange
                    .filter(|x| x.call.as_deref() == Some("K1ABC"));
                if let Some(x) = x.filter(|_| t > 24.0) {
                    assert_eq!(x.read.as_deref(), Some("K1ABE"));
                }
            }
            assert_eq!(air.card(channel)[1], "K1ABC", "{known:?} {channel:?}");
        }
    }

    /// A caller whose callsign is a letter from that of the station worked before, and who sends it twice (T67.46a).
    #[test]
    fn a_callsign_read_twice_in_the_contact_stays_whatever_the_list_has() {
        for known in ["K1ABC", "K1ABC K1ABD", "OK1XYZ"] {
            for (channel, second) in [
                (None, false),
                (None, true),
                (Some(0), false),
                (Some(0), true),
            ] {
                let mut air = Air::new(known, second);
                air.bank.set_per_channel(channel.is_some());
                air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
                air.say(0, 6.0, "K1ABC");
                air.say(0, 9.0, "K1ABC 5NN 5");
                air.say(0, 13.0, "R 5NN 14");
                air.say(0, 17.0, "TU DL1ABC TEST");
                air.say(0, 21.0, "K1ABD");
                air.say(0, 24.0, "K1ABD 5NN 14");
                let what = format!("{known} {channel:?} {second}");
                assert_eq!(air.card(channel)[1], "K1ABD", "{what}, called");
                air.say(0, 28.0, "R 5NN 5");
                assert_eq!(air.card(channel)[1], "K1ABD", "{what}, in the contact");
                air.say(0, 32.0, "TU DL1ABC TEST");
                let list = match channel {
                    Some(c) => air.bank.channel_previous(c, 9, None),
                    None => air.bank.previous(9, None),
                };
                let calls: Vec<String> = list.into_iter().filter_map(|x| x.call).collect();
                assert!(calls.iter().any(|c| c == "K1ABD"), "{what}: {calls:?}");
            }
        }
    }

    #[test]
    fn a_callsign_that_the_list_corrects_is_corrected_on_the_card() {
        let mut air = Air::new("OK1XYZ", false);
        air.say(0, 1.0, "CQ TEST DL1AXC TEST");
        assert_eq!(air.card(None), ["DL1AXC", "", "", ""]);
        // the list takes both for one callsign and has the letter that was read more often; the card still knows the last reading
        air.say(0, 10.0, "CQ TEST DL1ABC TEST");
        air.say(0, 20.0, "CQ TEST DL1ABC TEST");
        assert_eq!(air.card(None), ["DL1ABC", "", "", ""]);
        air.say(0, 30.0, "CQ TEST DL1AXC TEST");
        assert_eq!(
            air.card(None),
            ["DL1AXC", "", "", ""],
            "two of each, the first one stays"
        );
        air.say(0, 40.0, "CQ TEST DL1ABC TEST");
        air.say(0, 50.0, "CQ TEST DL1AXC TEST");
        air.say(0, 60.0, "CQ TEST DL1ABC TEST");
        air.say(0, 70.0, "CQ TEST DL1AXC TEST");
        assert_eq!(air.calls[0].candidates().len(), 1);
    }

    #[test]
    fn the_lists_under_the_card_the_lines_and_the_label_name_the_station_as_the_card_does() {
        let call = |x: &ExchangeView| x.call.clone().unwrap();
        for channel in [None, Some(0)] {
            let (mut air, _) = Air::contact(channel.is_some(), "5NN 15");
            let previous = |b: &QsoBank| match channel {
                Some(c) => b.channel_previous(c, 5, None),
                None => b.previous(5, None),
            };
            // the next contact: the exchange goes to the list as it stood on the card
            air.read(0, 30.0, "TU DL1ABC TEST");
            air.read(0, 40.0, "OK1XYZ 5NN 14");
            let list = previous(&air.bank);
            let calls: Vec<String> = list.iter().map(call).collect();
            assert_eq!(calls, ["DL1ABC", "SP8ABC"]);
            // ... and stays so, whatever comes on the list much later, here a known callsign that is nearer to what was read
            let later = CallCandidate {
                id: 50,
                seen: 5,
                t_first: 200.0,
                t_last: 210.0,
                ..CallCandidate::named("SM8ABC", 0)
            };
            air.bank.candidate(&later, false);
            air.bank.set_book(Some(book("SP8ABC SM8ABC")));
            assert_eq!(previous(&air.bank), list);
            let soon = CallCandidate {
                t_first: 70.0,
                ..later
            };
            let mut other = air.bank.clone();
            other.candidate(&soon, false);
            assert_eq!(call(&previous(&other)[1]), "SM8ABC");
            // the quiz asks about what the text says
            let read = air.bank.exchanges_as_read(5, None);
            let calls: Vec<String> = read.iter().map(call).collect();
            assert_eq!(calls, ["DL1ABC", "SM8AEC", "DL1ABC"]);
            // ... and a contact that is logged late looks for its station there
            let callers = air.bank.callers_before(channel);
            let calls: Vec<&str> = callers.iter().map(|(call, _)| call.as_str()).collect();
            assert_eq!(calls, ["SM8AEC"]);
            assert!((20.4..20.6).contains(&callers[0].1), "{callers:?}");
            // so does the certainty of the Radar
            let read = air.bank.cards_as_heard(None);
            assert!(read
                .iter()
                .all(|a| a.caller.call.as_deref() != Some("SP8ABC")));
        }
        // the label at the trace: its rules compare what was read, and it says what the card shows
        let mut air = Air::new("SP8ABC", true);
        air.bank.set_per_channel(true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.say(1, 2.0, "SP8ABC");
        air.read(0, 8.0, "CQ TEST DL2AXC TEST");
        air.read(1, 9.0, "SM8AEC");
        let label = |b: &QsoBank, c: usize| {
            let card = b.channel_cards(None).remove(c);
            b.card_label(card.channel, &card.areas, None)
        };
        assert_eq!(label(&air.bank, 0).as_deref(), Some("CQ DL1ABC"));
        assert_eq!(air.card(Some(1)), ["", "", "", ""]);
        let row = |b: &QsoBank| b.channel_cards(None)[0].row(&ExchangeFormat::RstZone).run;
        assert_eq!(row(&air.bank), "DL1ABC");
        air.bank.set_per_channel(false);
        assert_eq!(
            air.bank.channel_label(0, None, None).as_deref(),
            Some("CQ DL1ABC")
        );
        // a station that was only called is not at the tone, by whatever name the card has it
        let mut air = Air::new("SP8ABC", true);
        air.bank.set_per_channel(true);
        let listed = CallCandidate::named("SP8ABC", 0);
        air.bank.candidate(&listed, false);
        air.read(0, 1.0, "SM8AEC 5NN 14");
        assert_eq!(air.card(Some(0))[1], "SP8ABC");
        assert_eq!(label(&air.bank, 0), None);
    }

    #[test]
    fn a_callsign_stands_only_once_on_the_card() {
        for channel in [None, Some(0)] {
            // the run station is known and one letter from what was read as the callsign of the caller
            let mut air = Air::new("DL1ABC", true);
            air.bank.set_per_channel(channel.is_some());
            air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
            air.read(0, 10.0, "DK1ABX 5NN 14");
            assert_eq!(
                air.card(channel),
                ["DL1ABC", "DK1ABX", "", ""],
                "the caller is another station"
            );
            // the caller is on the list, and what was read as the callsign of the run station is near it
            let mut air = Air::new("DK1ABX", true);
            air.bank.set_per_channel(channel.is_some());
            air.say(0, 1.0, "DK1ABX");
            air.read(0, 10.0, "CQ TEST DL1ABC TEST");
            air.read(0, 20.0, "DK1ABX 5NN 14");
            assert_eq!(
                air.card(channel),
                ["DL1ABC", "DK1ABX", "", ""],
                "the run station is another one"
            );
            // the operator is never taken for another station
            let mut air = Air::new("SP9XYZ", true);
            air.bank.set_per_channel(channel.is_some());
            air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
            air.say(0, 10.0, "SP9XYZ");
            air.read(0, 20.0, "SP7XYA 5NN 14");
            assert_eq!(
                air.card(channel),
                ["DL1ABC", "SP7XYA", "", ""],
                "the callsign of the operator"
            );
        }
    }

    /// A station is the same with a portable suffix and without: it does not stand on the card twice under two names.
    #[test]
    fn a_callsign_stands_only_once_on_the_card_also_with_a_portable_suffix() {
        for channel in [None, Some(0)] {
            let card = |known: &str, run: &str, wrong: &str, caller: &str| {
                let mut air = Air::new(known, true);
                air.bank.set_per_channel(channel.is_some());
                air.say(0, 1.0, &format!("CQ TEST {run} {run} TEST"));
                air.read(0, 10.0, &format!("CQ TEST {wrong} TEST"));
                air.read(0, 20.0, &format!("{caller} 5NN 14"));
                air.card(channel)
            };
            // what was read as the caller is the station of the list that the run station would take
            let shown = card("DL1ABC", "DL1ABC/P", "DL1AXC/P", "DL1ABC");
            assert_eq!(shown, ["DL1AXC/P", "DL1ABC", "", ""]);
            // another caller takes nothing from it
            let shown = card("DL1ABC", "DL1ABC/P", "DL1AXC/P", "OK1XYZ");
            assert_eq!(shown, ["DL1ABC/P", "OK1XYZ", "DL1AXC/P", ""]);
        }
    }

    #[test]
    fn a_station_has_one_name_on_the_card_and_the_marks_of_the_second_opinion_are_not_for_it() {
        for channel in [None, Some(0)] {
            let mut air = Air::new("SP8ABC", true);
            air.bank.set_per_channel(channel.is_some());
            air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
            air.read(0, 10.0, "CQ TEST DK1AXC TEST");
            // who sent this is not known, only to whom
            air.read(0, 20.0, "5NN 15");
            let areas = air.areas(channel);
            assert_eq!(air.card(channel), ["DL1ABC", "?", "DK1AXC", ""]);
            assert_eq!(areas.caller.to.as_deref(), Some("DL1ABC"));
            // the Radar has the callsign of the list at the tone, by the final text: that is no value of the card
            let mut told = None;
            let call = ToneCall {
                text: "DL1ABC".to_string(),
                signed: true,
                uncertain: false,
            };
            ToldCall::tell(&mut told, Some(call), 2.0);
            let at = AtTone::SoFar { row: Some(4), told };
            air.bank.set_tone_calls(vec![(0, at)], true);
            assert_eq!(air.areas(channel), areas);
            let [run, _] = air.bank.put_on(channel, &areas);
            assert_eq!(run, [const { None }; 4]);
        }
    }

    #[test]
    fn a_swap_of_the_roles_takes_each_station_with_the_callsign_that_it_shows() {
        for channel in [None, Some(0)] {
            let (mut air, _) = Air::contact(channel.is_some(), "5NN 15");
            // heard twice, not known: good enough for the run station only
            air.read(0, 30.0, "CQ TEST DL1AXD TEST");
            air.read(0, 40.0, "SM8AEC 5NN 14");
            assert_eq!(air.card(channel), ["DL1ABC", "SP8ABC", "DL1AXD", "SM8AEC"]);
            air.bank.swap_roles(None);
            assert!(air.bank.swap_state(None).swapped);
            assert_eq!(air.card(channel), ["SP8ABC", "DL1ABC", "SM8AEC", "DL1AXD"]);
            air.bank.swap_roles(None);
            assert_eq!(air.card(channel), ["DL1ABC", "SP8ABC", "DL1AXD", "SM8AEC"]);
        }
    }

    #[test]
    fn a_card_takes_only_callsigns_of_its_own_channel() {
        let mut air = Air::new("DL1ABC SP8ABC", true);
        air.bank.set_per_channel(true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.say(3, 2.0, "CQ TEST OK1XYZ TEST");
        air.read(3, 10.0, "CQ TEST DL1AXC TEST");
        air.read(0, 11.0, "CQ TEST DL1AXC TEST");
        assert_eq!(air.card(Some(3)), ["DL1AXC", "", "", ""]);
        assert_eq!(air.card(Some(0)), ["DL1ABC", "", "DL1AXC", ""]);
        // the station comes back on another channel, which takes over the card, before its callsign is on the list again
        air.bank.set_channel_freq(0, 500.0);
        air.bank.end_channel(0);
        air.bank.set_channel_freq(5, 505.0);
        air.read(5, 40.0, "CQ TEST DL1AYC TEST");
        assert_eq!(air.bank.was(5), [0]);
        assert_eq!(air.card(Some(5)), ["DL1ABC", "", "DL1AYC", ""]);
        // a callsign of the old number is of the card of now, too
        let late = CallCandidate {
            id: 77,
            seen: 9,
            t_last: 41.0,
            ..CallCandidate::named("DL1AYD", 0)
        };
        air.bank.candidate(&late, false);
        air.bank.set_book(Some(book("DL1AYD")));
        assert_eq!(air.card(Some(5))[0], "DL1AYD");
    }

    #[test]
    fn the_one_card_takes_callsigns_of_the_one_signal_that_it_shows() {
        let mut air = Air::new("SP8ABC", true);
        air.bank.open_channel(0, 600.0);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.read(0, 10.0, "CQ TEST DL1AXC TEST");
        let shown = ["DL1ABC", "", "DL1AXC", ""];
        assert_eq!(air.card(None), shown);
        // a card of all of many signals has none
        assert_eq!(air.bank.tones().count(), 0);
        air.bank.set_tone_calls(Vec::new(), false);
        assert_eq!(air.bank.tones().collect::<Vec<_>>(), [(0, 600.0)]);
        assert_eq!(air.card(None), ["DL1AXC", "", "", ""]);
        air.bank.set_tone_calls(Vec::new(), true);
        // steps of the tuning keep the signal; the choice of another one leaves the card as it is until that one is heard
        air.bank.tune_signal(10.0, 10.0);
        assert_eq!(air.card(None), shown);
        air.bank.tune_signal(200.0, 0.0);
        assert_eq!(air.card(None), shown);
        air.bank.end_channel(0);
        assert_eq!(air.card(None), shown);
        air.bank.open_channel(1, 600.0);
        air.read(1, 20.0, "CQ TEST DL1AYC TEST");
        assert_eq!(
            air.card(None),
            ["DL1AYC", "", "", ""],
            "another station at the same tone"
        );
        // the dial of the radio brings another station to the tone, and then the first one again
        let mut air = Air::new("SP8ABC", true);
        air.bank.open_channel(0, 600.0);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        for (channel, by_hz, read, card) in [
            (1, -360.0, "DL1AYC", ["DL1AYC", "", "", ""]),
            (2, 360.0, "DL1AXC", shown),
        ] {
            air.bank.turn_dial(by_hz, Some(600.0), 200.0..=3500.0);
            air.bank.end_channel(channel - 1);
            assert!(air.bank.open_channel(channel, 600.0));
            let t0 = 10.0 * f64::from(channel);
            air.read(channel, t0, &format!("CQ TEST {read} TEST"));
            assert_eq!(air.card(None), card);
        }
        // the exchange with the station before keeps its callsign in the list under the card
        let mut air = Air::new("SP8ABC", true);
        air.bank.open_channel(0, 600.0);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.read(0, 10.0, "CQ TEST DL1AXC TEST");
        air.read(0, 20.0, "OK1XYZ 5NN 14");
        assert_eq!(air.bank.view(None).unwrap().call.as_deref(), Some("DL1ABC"));
        air.bank.tune_signal(200.0, 0.0);
        air.bank.end_channel(0);
        air.bank.open_channel(1, 600.0);
        air.read(1, 40.0, "CQ TEST F5XYZ TEST");
        air.read(1, 50.0, "OK1XYZ 5NN 14");
        let previous = air.bank.previous(5, None);
        assert_eq!(previous[0].call.as_deref(), Some("DL1ABC"));
        // many signals, then one of them is picked
        let mut air = Air::new("SP8ABC", true);
        air.bank.set_tone_calls(Vec::new(), false);
        for c in [0, 1] {
            air.bank.open_channel(c, 500.0 + 100.0 * f64::from(c));
        }
        air.say(1, 1.0, "CQ TEST DL1AXD DL1AXD TEST");
        air.say(0, 5.0, "CQ TEST DL1ABC DL1ABC TEST");
        [0, 1].into_iter().for_each(|c| air.bank.end_channel(c));
        air.bank.pick_signal();
        air.bank.set_tone_calls(Vec::new(), true);
        air.bank.open_channel(2, 600.0);
        air.read(2, 10.0, "CQ TEST DL1AXC TEST");
        assert_eq!(
            air.card(None),
            ["DL1AXD", "", "DL1AXC", ""],
            "that of the signal that was picked"
        );
    }

    /// The channels of the signal before may be closed so long that the cards have forgotten them.
    #[test]
    fn another_signal_after_a_long_silence_has_its_own_callsigns() {
        for silence_s in [30.0, 70.0] {
            for from_many in [true, false] {
                let mut air = Air::new("SP8ABC", true);
                air.bank.set_tone_calls(Vec::new(), !from_many);
                air.bank.open_channel(0, 600.0);
                air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
                air.bank.end_channel(0);
                air.bank.tick(5.0 + silence_s);
                assert_eq!(air.bank.freqs.is_empty(), silence_s > 60.0);
                match from_many {
                    true => air.bank.pick_signal(),
                    false => air.bank.tune_signal(600.0, 0.0),
                }
                air.bank.set_tone_calls(Vec::new(), true);
                air.bank.open_channel(1, 1200.0);
                air.read(1, 10.0 + silence_s, "CQ TEST DL1AYC TEST");
                let shown = air.card(None);
                assert_eq!(shown, ["DL1AYC", "", "", ""], "{silence_s} {from_many}");
            }
        }
        // a new session gives the numbers anew
        let mut bank = Air::new("SP8ABC", true).bank;
        bank.open_channel(7, 600.0);
        assert_eq!(bank.fresh().list.next, 8);
        bank.forget_tones();
        assert_eq!(bank.list.next, 0);
    }

    /// The bank is told of the time later than of the characters: the exchange that ends with the last one is of the signal before.
    #[test]
    fn the_signal_is_left_after_its_last_character() {
        let mut list = CallList::default();
        list.set_one(true);
        list.add(0, &CallCandidate::named("DL1ABC", 0));
        list.heard(0, 12.3);
        list.leave(12.0, 1);
        list.heard(1, 20.0);
        let of = |then_s: Option<f64>| -> Vec<&str> {
            let calls = list.of_card(None, then_s);
            calls.iter().map(|h| h.text.as_str()).collect()
        };
        assert_eq!(of(Some(12.3)), ["DL1ABC"]);
        assert!(of(Some(12.4)).is_empty() && of(None).is_empty());
        // ... and not before the operator left it
        list.leave(30.0, 2);
        assert_eq!(list.signals, [(12.3, 1), (30.0, 2)]);
    }

    #[test]
    fn a_clear_begins_a_new_list_and_the_undo_brings_the_old_one_back() {
        let mut air = Air::new("SP8ABC", true);
        air.bank.set_per_channel(true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        let late = air.read(0, 10.0, "TU DL1ABC TEST");
        let old = air.bank.clone();
        air.bank = air.bank.fresh();
        // the final text of what was sent before is not for the new list
        air.judge(0, &late, "TU DL1ABC TEST");
        air.read(0, 20.0, "CQ TEST DL1AXC TEST");
        for channel in [None, Some(0)] {
            assert_eq!(air.card(channel), ["DL1AXC", "", "", ""]);
        }
        let mut undone = air.bank.clone();
        undone.take_back(old);
        let areas = undone.areas(None);
        assert_eq!(areas.run.call.as_deref(), Some("DL1ABC"));
        for ch in &air.read(0, 30.0, "CQ TEST DL1AXC TEST") {
            undone.hear(0, ch, true);
        }
        undone.tick(33.0);
        air.bank = undone;
        for channel in [None, Some(0)] {
            assert_eq!(air.card(channel), ["DL1ABC", "", "DL1AXC", ""]);
        }
        // a playback begins again, and with it the times
        let bank = air.bank.fresh();
        let mut air = Air {
            bank,
            ..Air::new("SP8ABC", true)
        };
        air.bank.forget_tone_calls();
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.read(0, 10.0, "CQ TEST DL1AXC TEST");
        assert_eq!(air.card(None), ["DL1ABC", "", "DL1AXC", ""]);
        // what is on the list since then is on it after the undo, too
        let mut air = Air::new("SP8ABC", true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        let old = air.bank.clone();
        air.bank = air.bank.fresh();
        air.say(0, 20.0, "CQ TEST DL1AXC DL1AXC DL1AXC TEST");
        air.bank.take_back(old);
        air.read(0, 30.0, "CQ TEST DL1AXC TEST");
        assert_eq!(
            air.card(None),
            ["DL1AXC", "", "", ""],
            "the list has it now"
        );
    }

    #[test]
    fn a_card_that_the_log_closed_stays_closed_when_the_list_changes() {
        for channel in [None, Some(0)] {
            let (mut air, [answer, report]) = Air::contact(channel.is_some(), "5NN 15");
            air.bank.close_logged(channel, "1", "SP8ABC", 1);
            assert_eq!(air.areas(channel), Areas::default());
            assert_eq!(air.bank.read_on(channel, &air.areas(channel)), [None, None]);
            let list = |b: &QsoBank| {
                let list = match channel {
                    Some(c) => b.channel_previous(c, 5, None),
                    None => b.previous(5, None),
                };
                list.into_iter().filter_map(|x| x.call).collect::<Vec<_>>()
            };
            // the exchanges went under the card, with the callsigns that stood on it
            assert_eq!(list(&air.bank), ["SP8ABC", "DL1ABC"]);
            // the second opinion has another callsign for the same station
            air.judge(0, &answer, "SM8AEC 5NN 14");
            air.judge(0, &report, "5NN 15");
            assert_eq!(air.areas(channel), Areas::default());
            assert_eq!(list(&air.bank), ["SM8AEC", "DL1ABC"]);
            assert_eq!(air.bank.swap_state(None), SwapState::default());
        }
    }

    #[test]
    fn a_callsign_from_the_label_at_the_tone_is_not_changed_and_the_automaton_takes_none() {
        let mut air = Air::new("DL1ABC", true);
        air.say(0, 1.0, "DL1ABC");
        air.say(0, 10.0, "CQ TEST");
        air.read(0, 14.0, "OK1XYZ 5NN 14");
        let tone = |text: &str| {
            let call = ToneCall {
                text: text.to_string(),
                signed: true,
                uncertain: false,
            };
            vec![(0, AtTone::Now(call))]
        };
        air.bank.set_tone_calls(tone("DL1AXC"), true);
        assert_eq!(air.card(None), ["DL1AXC", "OK1XYZ", "", ""]);
        for (engine, caller) in [
            (CardEngine::Legacy, "SP8ABC"),
            (CardEngine::Shadow, "SP8ABC"),
            (CardEngine::Automaton, "SM8AEC"),
        ] {
            for channel in [None, Some(0)] {
                let (air, _) = Air::contact_on(engine, channel.is_some(), "5NN 15");
                assert_eq!(air.card(channel)[..2], ["DL1ABC", caller], "{engine:?}");
            }
        }
    }

    #[test]
    fn a_piece_of_a_callsign_is_not_on_the_list_until_it_is_heard_again() {
        let mut air = Air::new("DL6A", true);
        air.say(0, 1.0, "DL6A");
        air.say(0, 10.0, "CQ TEST DL6 TEST");
        assert_eq!(air.card(None), ["DL6A", "", "DL6", ""]);
        air.say(0, 20.0, "CQ TEST DL6 TEST");
        assert_eq!(air.card(None), ["DL6", "", "", ""]);
    }

    #[test]
    fn the_cards_keep_the_newest_callsigns_and_channels_of_a_long_contest() {
        let mut list = CallList::default();
        let call = |id: u32, channel: u32| CallCandidate {
            id,
            t_last: f64::from(id),
            ..CallCandidate::named(&format!("K{}AB", id), channel)
        };
        for id in 0..1000 {
            list.add(0, &call(id, 0));
        }
        let kept: Vec<u32> = list.channels[&0].iter().map(|h| h.id).collect();
        assert_eq!(
            (kept.len(), kept.iter().min()),
            (CALLS_KEPT, Some(&(1000 - 64)))
        );
        // the same callsign again takes the place of the older one, and a corrected one the place of its first text
        list.add(
            0,
            &CallCandidate {
                id: 2000,
                ..call(999, 0)
            },
        );
        list.add(
            0,
            &CallCandidate {
                id: 998,
                ..call(3000, 0)
            },
        );
        let texts: Vec<&str> = list.channels[&0].iter().map(|h| h.text.as_str()).collect();
        assert_eq!(texts.len(), CALLS_KEPT);
        assert_eq!(texts.iter().filter(|t| **t == "K999AB").count(), 1);
        assert!(texts.contains(&"K3000AB") && !texts.contains(&"K998AB"));
        for c in 1..1000 {
            list.add(c, &call(4000 + c, c));
            // channel 0 goes on
            list.add(0, &call(6000 + c, 0));
        }
        assert_eq!(list.channels.len(), CHANNELS_KEPT);
        assert!(list.channels.contains_key(&0) && list.channels.contains_key(&999));
        assert!(!list.channels.contains_key(&1));
        for i in 0..1000 {
            list.leave(f64::from(i), i);
        }
        assert_eq!(list.signals.len(), SIGNALS_KEPT);
    }

    /// T67.18 gives the numbers of `<CALL> 5NN 14 5NN 15` by the callsigns that were read. The callsign of the list comes after that: the second number is the
    /// caller's under its new name too, and its zone is judged by that name.
    #[test]
    fn the_numbers_of_two_stations_in_one_transmission_stay_with_their_stations() {
        let zones = Arc::new(table());
        for channel in [None, Some(0)] {
            for text in ["SM8AEC 5NN 14 5NN 15 TU", "SM8AEC SM8AEC 5NN 14 5NN 15 TU"] {
                let mut air = Air::new("SP8ABC", true);
                air.bank.set_per_channel(channel.is_some());
                air.bank.set_zones(Some(&zones));
                air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
                air.say(0, 8.0, "SP8ABC");
                air.read(0, 12.0, text);
                assert_eq!(air.card(channel), ["DL1ABC", "SP8ABC", "", "SM8AEC"]);
                let areas = |b: &QsoBank| match channel {
                    Some(_) => b.channel_cards(Some(&zones)).remove(0).areas,
                    None => b.areas(Some(&zones)),
                };
                let x = areas(&air.bank);
                let (run, caller) = (x.run.exchange.unwrap(), x.caller.exchange.unwrap());
                let fields = [run.field.as_deref(), caller.field.as_deref()];
                assert_eq!(fields, [Some("14"), Some("15")], "{text}");
                assert_eq!((run.zone_note, caller.zone_note), (None, None));
                // the callsign that was read would be a Swede in zone 15
                air.bank.set_book(None);
                let x = areas(&air.bank).caller.exchange.unwrap();
                assert_eq!(x.zone_note.unwrap().call, "SM8AEC");
            }
        }
    }

    /// What the rule cannot know: the list takes another station with a similar callsign for the one that it has, as long as it was heard less often. Until then
    /// the card has the old name, and the tooltip the one that was read.
    #[test]
    fn a_new_station_with_a_similar_callsign_has_its_own_name_when_the_list_has_it() {
        // another station calls CQ at the same tone
        let mut air = Air::new("DL1ABC", true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.say(0, 20.0, "CQ TEST DL1ABD TEST");
        assert_eq!(air.card(None), ["DL1ABC", "", "DL1ABD", ""]);
        air.say(0, 30.0, "CQ TEST DL1ABD TEST");
        air.say(0, 40.0, "CQ TEST DL1ABD TEST");
        assert_eq!(air.card(None), ["DL1ABD", "", "", ""]);
        // ... and long after the first one the list has both at once
        air.say(0, 1200.0, "CQ TEST DL1ABE TEST");
        assert_eq!(air.card(None), ["DL1ABE", "", "", ""]);
        // of two callers in one pile-up the run station answers the one that nobody knows
        let mut air = Air::new("DL1ABC SP8ABC", true);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.say(0, 8.0, "SP8ABC");
        air.say(0, 9.5, "SP8ABD");
        air.say(0, 13.0, "SP8ABD 5NN 14");
        assert_eq!(air.card(None), ["DL1ABC", "SP8ABD", "", ""]);
        // a portable station is not the known one with a similar callsign
        air.say(0, 20.0, "TU DL1ABC TEST");
        air.say(0, 24.0, "SP8ABE/P 5NN 14");
        assert_eq!(air.card(None), ["DL1ABC", "SP8ABE/P", "", ""]);
    }

    /// What the rule adds to a refresh of the page, which asks for every card, what it has read and the list under it. Not a check but a measurement:
    /// `cargo test --release -p cw-lang --lib cost_of_a_refresh -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_a_refresh() {
        const PLACES: [&str; 7] = ["SP", "OK", "HA", "ON", "LZ", "F", "G"];
        let scp = concat!(env!("CARGO_MANIFEST_DIR"), "/../../databases/MASTER.SCP");
        let scp = CallBook::load(std::path::Path::new(scp)).unwrap();
        for (channels, doubt) in [(1, false), (1, true), (16, false), (16, true)] {
            let mut known: Vec<String> = scp.iter().map(str::to_string).collect();
            let mut bank = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            bank.set_tone_calls(Vec::new(), false);
            bank.set_per_channel(true);
            let digit = |c: u32| c % 10;
            let suffix = |i: u32| char::from(b'A' + (i % 26) as u8);
            for c in 0..channels {
                bank.open_channel(c, 400.0 + 100.0 * f64::from(c));
                let say = |bank: &mut QsoBank, t0: f64, text: &str| {
                    let tokens = encode(text).unwrap().into_iter().chain([SPACE]);
                    for (i, token) in tokens.enumerate() {
                        let ch = DecodedChar::new(token, t0 + 0.05 * i as f64, 0.9);
                        bank.hear(c, &ch, false);
                    }
                };
                let run = format!("DL{}AJB", digit(c));
                say(&mut bank, 1.0, &format!("CQ TEST {run} TEST"));
                // seven contacts, each caller misread; a `?` comes with the callsign of the first reading
                for i in 0..7 {
                    let t0 = 10.0 + 7.0 * f64::from(i);
                    let call = format!("{}{}{}JB", PLACES[i as usize], digit(c), suffix(i));
                    say(&mut bank, t0, &call);
                    if doubt {
                        let first = CallCandidate {
                            id: 9000 + i,
                            t_first: t0,
                            t_last: t0 + 0.3,
                            ..CallCandidate::named(&call.replace("JB", "J?"), c)
                        };
                        bank.candidate(&first, true);
                    }
                    say(&mut bank, t0 + 0.35, "5NN 14");
                    bank.tick(t0 + 1.5);
                    say(&mut bank, t0 + 2.0, "5NN 15");
                    bank.tick(t0 + 3.5);
                    say(&mut bank, t0 + 4.0, &format!("TU {run} TEST"));
                    bank.tick(t0 + 6.0);
                }
                let run = format!("DL{}AEB", digit(c));
                let callers =
                    (0..7).map(|i| format!("{}{}{}EB", PLACES[i as usize], digit(c), suffix(i)));
                let others = (0..56).map(|i| format!("W{}{}{}K", digit(i), suffix(i), suffix(c)));
                for (i, text) in (0..).zip([run].into_iter().chain(callers).chain(others)) {
                    let call = CallCandidate {
                        id: 100 * c + i,
                        seen: 1,
                        t_first: 1.0,
                        t_last: 60.0,
                        ..CallCandidate::named(&text, c)
                    };
                    bank.candidate(&call, false);
                    known.push(text);
                }
            }
            let book = Arc::new(CallBook::from_calls(known));
            let refresh = |bank: &QsoBank| {
                let mut shown = 0;
                for card in bank.channel_cards(None) {
                    let read = bank.read_on(Some(card.channel), &card.areas);
                    shown += read.iter().flatten().count();
                    std::hint::black_box(bank.channel_previous(card.channel, 5, None));
                }
                let areas = bank.areas(None);
                std::hint::black_box(bank.read_on(None, &areas));
                std::hint::black_box(bank.previous(5, None));
                shown
            };
            let mut median = |book: Option<Arc<CallBook>>| {
                bank.set_book(book);
                let shown = refresh(&bank);
                let mut ms: Vec<f64> = (0..301)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        refresh(&bank);
                        1000.0 * t.elapsed().as_secs_f64()
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                (ms[150], shown)
            };
            let ((without, _), (with, shown)) = (median(None), median(Some(book)));
            println!(
                "{channels} channels, a ? {doubt}: {without:.3} ms without the rule, {with:.3} ms with it, +{:.3} ms; {shown} callsigns of the list",
                with - without
            );
        }
    }

    /// The run station on the card, and what the card has read itself in its place.
    fn run_of(air: &Air, channel: Option<u32>) -> [String; 2] {
        let [run, _, read, _] = air.card(channel);
        [run, read]
    }

    /// DL1ABC calls CQ, works SP8ABC and signs: its callsign was read in two transmissions.
    fn a_known_run(per_channel: bool, book: &str, second: bool) -> Air {
        let mut air = Air::new(book, second);
        air.bank.set_per_channel(per_channel);
        air.say(0, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        air.say(0, 10.0, "SP8ABC");
        air.say(0, 14.0, "SP8ABC 5NN 14");
        air.say(0, 20.0, "5NN 15");
        air.say(0, 24.0, "TU DL1ABC TEST");
        air
    }

    #[test]
    fn a_slip_is_a_letter_or_two_the_same_keying_or_the_callsign_with_more_in_one_word() {
        for (now, sure, slip) in [
            ("HK9CKJ", "HB9CDJ", true),
            ("DL1AB", "DL1ABC", true),
            ("DL1XYC", "DL1ABC", true),
            ("DL1XYZ", "DL1ABC", false),
            // the same dots and dashes, parted into other letters
            ("YL7TIESF", "YL7BFF", true),
            ("JA7UJA7UE", "JA7UE", true),
            // a short callsign
            ("W7AK", "W7SK", true),
            ("HL3K", "AD3K", false),
            ("KE7LCS", "KE7L", false),
        ] {
            assert_eq!(may_be_slip(now, sure), slip, "{now} {sure}");
        }
    }

    #[test]
    fn one_wrong_reading_does_not_take_the_place_of_a_callsign_read_twice() {
        for (channel, second) in [(None, true), (Some(0), true), (Some(0), false)] {
            for known in ["SP8ABC", "DL1ABC", "DL1ABC DL1XBK"] {
                let mut air = a_known_run(channel.is_some(), known, second);
                assert_eq!(run_of(&air, channel), ["DL1ABC", ""]);
                // two letters, the same keying in other letters, and two callsigns in one word
                for (i, slip) in ["DL1XBK", "DL1TSABC", "DL1ABDL1ABC"].iter().enumerate() {
                    let mut air = Air {
                        bank: air.bank.clone(),
                        calls: Air::new(known, second).calls,
                        second,
                    };
                    air.say(0, 40.0, &format!("CQ TEST {slip}"));
                    let shown = run_of(&air, channel);
                    assert_eq!(shown, ["DL1ABC", slip], "{i} {known}");
                    // what is told by the card's own reading stays as it was
                    let read = air.bank.cards_as_heard(None);
                    assert!(read.iter().all(|a| a.run.call.as_deref() == Some(slip)));
                }
                // the second reading of it is certain
                air.say(0, 40.0, "CQ TEST DL1XBK TEST");
                air.say(0, 50.0, "CQ TEST DL1XBK TEST");
                assert_eq!(run_of(&air, channel), ["DL1XBK", ""]);
            }
        }
    }

    #[test]
    fn another_station_comes_at_once_or_after_its_second_transmission() {
        // known, where the one before is not: at once; and one with a callsign far from the one before
        for (known, call) in [("DL1ABK", "DL1ABK"), ("SP8ABC", "OK2XYZ")] {
            let mut air = a_known_run(true, known, true);
            air.say(0, 40.0, &format!("CQ TEST {call} {call} TEST"));
            assert_eq!(run_of(&air, Some(0)), [call, ""]);
        }
        // nobody knows either: the list has one place for both, that of the station before
        let mut air = a_known_run(true, "SP8ABC", true);
        air.say(0, 40.0, "CQ TEST DL1ABK DL1ABK TEST");
        assert_eq!(run_of(&air, Some(0)), ["DL1ABC", "DL1ABK"]);
        air.say(0, 50.0, "CQ TEST DL1ABK DL1ABK TEST");
        assert_eq!(run_of(&air, Some(0)), ["DL1ABK", ""]);
        // the TU of a contact is its second transmission too
        let mut air = a_known_run(true, "SP8ABC", true);
        air.say(0, 40.0, "CQ TEST DL1ABK DL1ABK TEST");
        air.say(0, 46.0, "OK2XYZ 5NN 14");
        air.say(0, 52.0, "TU DL1ABK TEST");
        assert_eq!(run_of(&air, Some(0)), ["DL1ABK", ""]);
        // the station before calls it: it is the caller, and has one place on the card
        let mut air = a_known_run(true, "SP8ABC", true);
        air.say(0, 40.0, "CQ TEST DL1XBK TEST");
        air.say(0, 46.0, "DL1ABC");
        air.say(0, 50.0, "DL1ABC 5NN 14");
        air.say(0, 56.0, "5NN 15");
        assert_eq!(air.card(Some(0))[..2], ["DL1XBK", "DL1ABC"]);
    }

    #[test]
    fn a_known_callsign_of_the_list_takes_the_place_of_a_certain_one_that_nobody_knows() {
        // the list has `listed`, the card has read DL1ABC in both transmissions
        let card = |known: &str, listed: &str, after: &str| {
            let mut air = Air::new(known, false);
            air.bank.set_per_channel(true);
            air.say(0, 0.0, listed);
            for (t0, text) in [
                (5.0, "CQ TEST DL1ABC DL1ABC TEST"),
                (14.0, "SP8ABC 5NN 14"),
                (20.0, "5NN 15"),
                (24.0, "TU DL1ABC TEST"),
                (40.0, after),
            ] {
                let tokens = encode(text).unwrap().into_iter().chain([SPACE]);
                for (i, token) in tokens.enumerate() {
                    let ch = DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
                    air.bank.hear(0, &ch, false);
                }
                air.bank.tick(t0 + 3.0);
            }
            run_of(&air, Some(0))
        };
        let cq = "CQ TEST DL1ABC TEST";
        for listed in ["DL1XBD", "DL1AB"] {
            assert_eq!(card(listed, listed, cq), [listed, "DL1ABC"]);
            assert_eq!(card("SP8ABC", listed, cq), ["DL1ABC", ""]);
        }
        // but not the one that a gap has cut from it
        assert_eq!(
            card("DL1AB", "DL1AB", "CQ TEST DL1AB C TEST"),
            ["DL1ABC", ""]
        );
    }

    #[test]
    fn a_certain_callsign_beside_a_wrong_one_or_cut_by_a_gap_is_that_of_the_station() {
        for (text, read) in [
            ("CQ TEST W8K DL1ABC TEST", "W8K"),
            ("CQ TEST DL1AB C TEST", "DL1AB"),
        ] {
            // also where the book has the wrong one
            let mut air = a_known_run(true, "SP8ABC W8K DL1AB", true);
            air.say(0, 40.0, text);
            assert_eq!(run_of(&air, Some(0)), ["DL1ABC", read]);
            // and the next transmission does not take it back, nor does the list
            air.say(0, 50.0, "TU DL1ABC TEST");
            assert_eq!(run_of(&air, Some(0)), ["DL1ABC", read]);
        }
        // a callsign that a caller sends right after that of the station is his own
        let mut air = a_known_run(true, "SP8ABC", true);
        air.say(0, 40.0, "CQ TEST W8K OK2XYZ TEST");
        assert_eq!(run_of(&air, Some(0)), ["W8K", ""]);
    }

    #[test]
    fn the_k_of_a_cq_is_no_letter_of_a_callsign() {
        for (known, end) in [
            ("DL1ABC", "K"),
            ("SP8ABC", "K"),
            ("DL1ABC", "UP"),
            ("DL1ABC", "T"),
        ] {
            for second in [false, true] {
                let mut air = Air::new(known, second);
                air.bank.set_per_channel(true);
                let glued = format!("DL1ABC{end}");
                air.say(0, 1.0, &format!("CQ CQ {glued}"));
                for i in 0..4 {
                    air.say(0, 10.0 * f64::from(i + 1), &format!("CQ CQ DL1ABC {end}"));
                    assert_eq!(run_of(&air, Some(0)), ["DL1ABC", ""], "{glued} {i}");
                }
                // also where it was glued twice
                air.say(0, 60.0, &format!("CQ CQ {glued}"));
                air.say(0, 70.0, &format!("CQ CQ DL1ABC {end}"));
                assert_eq!(run_of(&air, Some(0)), ["DL1ABC", ""], "{glued}");
            }
        }
    }

    #[test]
    fn a_station_that_calls_right_after_the_one_before_comes_at_once() {
        let mut air = a_known_run(true, "DL1ABC W8K", true);
        air.say(0, 40.0, "TU DL1ABC TEST CQ TEST W8K TEST");
        assert_eq!(run_of(&air, Some(0)), ["W8K", ""]);
        air.say(0, 50.0, "SP8ABC 5NN 14");
        assert_eq!(run_of(&air, Some(0)), ["W8K", ""]);
    }

    #[test]
    fn a_certain_callsign_of_the_first_reading_only_is_marked_so() {
        let mut air = Air::new("SP8ABC", true);
        air.bank.set_per_channel(true);
        let waits = |air: &Air| air.bank.unjudged(Some(0), &air.areas(Some(0)))[0][0];
        let mut raw = Vec::new();
        for (t0, call) in [(1.0, "DL1ABC"), (11.0, "DL1ABC"), (21.0, "DL1ABK")] {
            let text = format!("CQ TEST {call} TEST");
            raw.push((air.read(0, t0, &text), text));
            assert_eq!(run_of(&air, Some(0))[0], "DL1ABC");
            assert!(waits(&air), "{t0}");
        }
        for (raw, text) in &raw[..2] {
            air.judge(0, raw, text);
        }
        assert_eq!(run_of(&air, Some(0))[0], "DL1ABC");
        assert!(!waits(&air));
    }

    #[test]
    fn the_rule_needs_no_book_and_not_the_one_card_of_many_signals() {
        for swapped in [false, true] {
            let mut air = a_known_run(true, "SP8ABC", true);
            air.bank.set_book(None);
            air.say(0, 40.0, "CQ TEST DL1ABK TEST");
            assert_eq!(run_of(&air, Some(0)), ["DL1ABC", "DL1ABK"]);
            if swapped {
                air.say(0, 46.0, "SP9AAA 5NN 14");
                air.bank.swap_roles(Some(0));
                let card = air.card(Some(0));
                assert_eq!([&card[1], &card[3]], ["DL1ABC", "DL1ABK"]);
            }
        }
        let mut air = a_known_run(false, "SP8ABC", true);
        air.bank.set_tone_calls(Vec::new(), false);
        air.say(1, 40.0, "CQ TEST DL1ABK TEST");
        assert_eq!(run_of(&air, None), ["DL1ABK", ""]);
        // Clear forgets the station
        let mut air = a_known_run(true, "SP8ABC", true);
        air.bank = air.bank.fresh();
        air.bank.set_per_channel(true);
        air.calls = Air::new("SP8ABC", true).calls;
        air.say(0, 40.0, "CQ TEST DL1ABK TEST");
        assert_eq!(run_of(&air, Some(0)), ["DL1ABK", ""]);
    }
}
