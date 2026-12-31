//! The one door to what the program knows about the QSO on the card: who sent the exchange, its report and field, how often the
//! field was heard, and whether the zone fits the sender's country. The cards of both editions (the program's `AppState`, the
//! page's `cw_web::Cards`) and the scenario table of the tests talk to this type only; the tracker behind it
//! ([`crate::exchtracker`]) and the sender rule ([`crate::sender`]) are not part of the public surface.
//!
//! The plan of the steps and the fixes that followed are in the project's private development notes.

mod fromlist;

use crate::calltracker::display_worthy;
use crate::card::{CardState, Mode};
use crate::cty::CtyTable;
use crate::exchange::ExchangeFormat;
use crate::exchtracker::{ExchangeTracker, ExchangeView};
use crate::firstwords::{AreaPut, Put};
use crate::qsofsm::{QsoFsm, TextSource};
use crate::reread::{Reader, Reread, Step};
use crate::roles::Role;
use crate::tunecheck::base;
use crate::turns::FastTurns;
use crate::wf_letters::Stamp;
use crate::CallCandidate;
use cw_core::decoder::DecodedChar;
use std::sync::Arc;

mod onetone;

/// Which card the bank shows (T38.20 B2, plan B 2.1 and 3). `Legacy` is today's card and the default: nothing changes. `Shadow` feeds
/// the old card and the automaton with the same characters and events, and shows the old card; `Automaton` shows the automaton. The
/// old card is fed in every engine, so that the switch back needs no replay. Read through [`QsoBank::automaton`] and
/// [`QsoBank::shadow_state`] for the automaton's own state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardEngine {
    /// The old card (today's behaviour, bit for bit).
    #[default]
    Legacy,
    /// Both cards run; the old one is shown.
    Shadow,
    /// Both cards run; the automaton is shown.
    Automaton,
}

impl CardEngine {
    /// The engine a flag names (the hidden switch of T38.20 B2–B4: the program's setting `card_engine` and the page's `?card=`):
    /// `automaton` or `b` is the automaton, `shadow` or `s` both with the old card shown; anything else (and empty) is the old card.
    pub fn from_flag(flag: &str) -> CardEngine {
        match flag.trim().to_ascii_lowercase().as_str() {
            "automaton" | "b" => CardEngine::Automaton,
            "shadow" | "s" => CardEngine::Shadow,
            _ => CardEngine::Legacy,
        }
    }

    /// The name of the engine in the results and the settings (`legacy`, `shadow`, `automaton`).
    pub fn name(self) -> &'static str {
        match self {
            CardEngine::Legacy => "legacy",
            CardEngine::Shadow => "shadow",
            CardEngine::Automaton => "automaton",
        }
    }
}

/// How many of the latest exchanges the areas of the card look at.
pub const AREA_SCAN: usize = 64;

/// One of the two fixed areas of the exchange card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Area {
    /// The callsign the area shows: the station's, `?` when its role is not known, `None` when the area is empty.
    pub call: Option<String>,
    /// The callsign that stood in front of the report when the sender is not known (`to S52AB`).
    pub to: Option<String>,
    /// The newest exchange of the station of this area, `None` before one was heard.
    pub exchange: Option<ExchangeView>,
}

/// What the Radar says of the callsign at the tone of a channel ([`crate::radar::RadarBoard::tone_calls`]).
#[derive(Clone, Debug)]
pub enum AtTone {
    /// It is there now.
    Now(ToneCall),
    /// The channel has a second opinion (T67.16): the last one that was there, by the text as it is read now. It takes the place of all that this row of the
    /// Radar said of the channel before.
    SoFar {
        /// The number of the row. One that began anew (after a clear, a fine tuning, a long silence) knows nothing of what the one before has said. `None`: the
        /// row that said the last one.
        row: Option<u64>,
        /// The callsign.
        told: Option<ToldCall>,
    },
}

impl AtTone {
    fn call(&self) -> Option<&ToneCall> {
        match self {
            AtTone::Now(call) => Some(call),
            AtTone::SoFar { told, .. } => told.as_ref().map(|t| &t.call),
        }
    }

    /// The cards have the callsigns `now`, and `settled` by the final text alone, each up to a time: one of them is as sure at the tone.
    fn on_cards(&mut self, now: &[String], settled: &[(String, f64)]) {
        match self {
            AtTone::Now(call) => call.uncertain &= !now.contains(&call.text),
            AtTone::SoFar { told: None, .. } => {}
            AtTone::SoFar { told: Some(t), .. } => {
                t.on_a_card = now.contains(&t.call.text);
                let text = settled.iter().filter(|(c, _)| *c == t.call.text);
                let newest = text.max_by(|a, b| a.1.total_cmp(&b.1));
                t.read_s = newest.cloned().into_iter().collect();
            }
        }
    }
}

impl Area {
    /// The callsign, the report, the field and the second field, as the card shows them; `None` for one that is not there, and for a callsign that is `?` or
    /// too unknown to show.
    fn values(&self) -> [Option<&str>; 4] {
        let x = self.exchange.as_ref();
        [
            self.call.as_deref().filter(|c| display_worthy(c)),
            x.and_then(|x| x.report.as_deref()),
            x.and_then(|x| x.field.as_deref()),
            x.and_then(|x| x.field2.as_deref()),
        ]
        .map(|value| value.filter(|v| !v.is_empty()))
    }

    /// When its exchange began.
    fn t_first(&self) -> Option<f64> {
        self.exchange.as_ref().map(|x| x.t_first)
    }
}

/// Whether these are the start of one exchange, s: a letter that was added before the first one moves it a little.
fn same_start(a: Option<f64>, b: Option<f64>) -> bool {
    a.zip(b).is_some_and(|(a, b)| (a - b).abs() < 0.5)
}

/// Which of the values of the two areas of a card (the run station, the caller) only the first reading has, while the second opinion has not judged them: the
/// callsign, the report, the field and the second field ([`QsoBank::unjudged`]).
pub type Unjudged = [[bool; 4]; 2];

/// The callsign at a tone.
#[derive(Clone, Debug, PartialEq)]
pub struct ToneCall {
    /// The callsign.
    pub text: String,
    /// The station called CQ with it or signed a transmission; else it is the last one read there.
    pub signed: bool,
    /// The Radar doubts it. A card that has it is sure of it all the same ([`crate::exch_card::card_certainty`]).
    pub uncertain: bool,
}

/// A callsign with the stream times between which it was at the tone, s; without the second one it still is.
#[derive(Clone, Debug)]
pub struct ToldCall {
    call: ToneCall,
    /// A card has it: the doubt of the Radar does not count.
    on_a_card: bool,
    /// It was told as [`AtTone::SoFar`].
    so_far: bool,
    /// By this row of the Radar; `None`: none on this channel yet.
    row: Option<u64>,
    from_s: f64,
    to_s: Option<f64>,
    /// The callsigns that a card read from the final text while they were at the tone, each with the time up to which it did. The first reading may put
    /// another one in their place for a moment.
    read_s: Vec<(String, f64)>,
    /// What was told of the tone before the channel of now opened there, and when it did.
    before: Option<(Box<ToldCall>, f64)>,
    /// The final text put it there.
    put: Option<Put>,
}

/// A callsign that is told now and was known this long ago comes from a text that was read again, seconds; the stream time goes in steps of 0.5 s. The
/// final text of a whole transmission comes at the earliest 1.5 s after the last letter, that of a short part already 0.64 s after its end: a callsign
/// at the end of a part that is corrected so soon may count as one of the first reading.
const TOLD_LATE_S: f64 = 0.75;

impl ToldCall {
    /// The same callsign told on the channel before: it is known since then, and what it signed there counts.
    fn after(mut self, before: &ToldCall) -> Self {
        if self.call.text == before.call.text {
            self.from_s = self.from_s.min(before.from_s);
            self.call.signed |= before.call.signed;
            self.call.uncertain &= before.call.uncertain;
            self.on_a_card |= before.on_a_card;
        }
        self
    }

    /// Another channel opened at the tone at `now_s`, and `told` was told of the one before.
    fn next_channel(mut self, told: &ToldCall, now_s: f64) -> Self {
        let before = ToldCall {
            to_s: told.to_s.or(Some(now_s)),
            before: None,
            ..told.clone()
        };
        self.before = Some((Box::new(before), now_s));
        self.row = None;
        self
    }

    /// The Radar says `now` of the channel; `None`: nothing.
    fn hear(told: &mut Option<Self>, now: Option<AtTone>, now_s: f64) {
        let (row, so_far) = match now {
            Some(AtTone::SoFar { row, told }) => (row, told),
            Some(AtTone::Now(call)) => return Self::tell(told, Some(call), now_s),
            None => return Self::tell(told, None, now_s),
        };
        // a row that began anew is like that of another channel
        let anew = |t: &&ToldCall| t.row.zip(row).is_some_and(|(before, now)| before != now);
        if let Some(t) = told.as_ref().filter(anew) {
            *told = Some(t.clone().next_channel(t, now_s));
        }
        let was = told.as_ref().map(|t| {
            let sure = !t.call.uncertain || t.on_a_card;
            (t.call.text.clone(), sure, t.put.clone())
        });
        // a callsign that only the first reading had is gone
        let (mut read_s, before) = told
            .take()
            .map(|o| (o.read_s, o.before))
            .unwrap_or_default();
        *told = match (so_far, before) {
            // it was there from the beginning of the channel on: it went on from the one before
            (Some(new), Some((before, at))) if new.from_s <= at => {
                Some(new.after(&before).next_channel(&before, at))
            }
            (Some(new), Some((before, at))) => Some(new.next_channel(&before, at)),
            (None, Some((before, at))) => Some(ToldCall::clone(&before).next_channel(&before, at)),
            (new, None) => new,
        };
        let Some(t) = told else {
            return;
        };
        let text = t.call.text.as_str();
        read_s.retain(|(c, s)| c == text || now_s - s < crate::reread::KEEP_S);
        for (call, s) in t.read_s.drain(..) {
            match read_s.iter_mut().find(|(c, _)| *c == call) {
                Some(x) => x.1 = x.1.max(s),
                None => read_s.push((call, s)),
            }
        }
        t.on_a_card |= read_s.iter().any(|(c, s)| c == text && *s >= t.from_s);
        t.put = match was {
            Some((before, _, put)) if before == text => put,
            was => (t.from_s < now_s - TOLD_LATE_S).then(|| Put {
                value: text.to_string(),
                shown: was.filter(|(_, sure, _)| *sure).map(|(before, ..)| before),
                upto_s: now_s,
            }),
        };
        (t.read_s, t.so_far, t.row) = (read_s, true, row);
    }

    /// The channel is not among those of the Radar any more: the callsign it still had, once more ([`AtTone::on_cards`]).
    fn at_the_end(&self) -> Option<AtTone> {
        let ends = self.so_far && self.to_s.is_none();
        ends.then(|| AtTone::SoFar {
            row: self.row,
            told: Some(self.clone()),
        })
    }

    /// At `now_s` the callsign at the tone is `call`; `None`: nobody is named.
    pub(crate) fn tell(told: &mut Option<Self>, call: Option<ToneCall>, now_s: f64) {
        match (call, told) {
            (Some(new), Some(told)) if told.to_s.is_none() && told.call.text == new.text => {
                told.call.signed |= new.signed;
                told.call.uncertain &= new.uncertain;
            }
            (Some(call), told) => {
                *told = Some(ToldCall {
                    call,
                    on_a_card: false,
                    so_far: false,
                    row: None,
                    from_s: now_s,
                    to_s: None,
                    read_s: Vec::new(),
                    before: None,
                    put: None,
                });
            }
            (None, Some(told)) => {
                told.to_s.get_or_insert(now_s);
            }
            (None, None) => {}
        }
    }
}

/// The two fixed areas of the exchange card: the run station (CQ / run) and the caller (the station
/// worked). A station whose role is not known is shown as `?` in the area of the caller; nothing is guessed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Areas {
    /// The station that runs.
    pub run: Area,
    /// The station worked.
    pub caller: Area,
}

/// Puts the exchange `v`, which no card shows, on the `list` of at most `n`, by its time; one without a report, or one that is there, is not put.
fn put_newest(list: &mut Vec<ExchangeView>, v: ExchangeView, n: usize) {
    if v.report.is_none() || list.iter().any(|x| same_exchange(x, &v)) {
        return;
    }
    let at = list.partition_point(|x| x.t_first <= v.t_first);
    list.insert(at, v);
    list.drain(..list.len().saturating_sub(n));
}

/// Whether these are one exchange. Two of one paragraph have the same `t_start`.
fn same_exchange(a: &ExchangeView, b: &ExchangeView) -> bool {
    same_start(Some(a.t_first), Some(b.t_first))
}

impl Areas {
    /// Whether one of the areas shows the exchange `v`.
    fn have(&self, v: &ExchangeView) -> bool {
        let shown = [&self.run, &self.caller];
        let mut shown = shown.iter().filter_map(|a| a.exchange.as_ref());
        shown.any(|x| same_exchange(x, v))
    }

    /// The callsign label of the tone these areas were heard at (T39.2): `CQ <call>` for the station that runs, else the callsign of the one
    /// station heard. A callsign with a `?` is not known. While the station that runs is not named (`DL5QSL 5NN`: its area shows `?`), nobody
    /// is: the other callsign is the station it works, not the one at this tone ([`QsoBank::card_label`] knows the exception).
    pub fn label(&self) -> Option<String> {
        let known = |c: &&str| !c.is_empty() && !c.contains('?');
        match self.run.call.as_deref() {
            Some(run) => Some(run).filter(known).map(|c| format!("CQ {c}")),
            None => self
                .caller
                .call
                .as_deref()
                .filter(known)
                .map(str::to_string),
        }
    }
}

/// What the card shows of the operator's swap (UX38-6, UX38-10): whether the roles of the current exchange are swapped, and whether
/// the swap can do anything now (there is a current exchange on the card). The page and the program read the same two flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwapState {
    /// The roles of the current exchange are swapped by the operator (a second swap takes it back).
    pub swapped: bool,
    /// A swap would change the card now: there is a current exchange. Without one the button and the key X do nothing.
    pub swappable: bool,
}

/// What one card of a [`QsoBank`] shows to the read-only checks of the card invariants (T38.20, krok 0a): the channel (`None` for the
/// main card), how many QSOs the card has started, and whether the operator's swap is on it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardProbe {
    /// The channel of the card, `None` for the main card.
    pub channel: Option<u32>,
    /// The QSO starts of the card so far (see [`QsoModel::qso_starts`]).
    pub qso_starts: u64,
    /// The card's roles are swapped by the operator now (see [`QsoModel::roles_swapped`]).
    pub swapped: bool,
}

/// The QSO model of the card: fed the decoded characters, and the callsigns the callsign tracker found.
#[derive(Clone, Debug)]
pub struct QsoModel {
    tracker: ExchangeTracker,
    /// The swap of the operator on the card (T38.19, D-5), see [`SwapMark`].
    swapped: Option<SwapMark>,
    /// Every swap made on the card and not undone, in order: the exchanges of the list under the card that were finished in one
    /// of them show the swapped roles (UX38c-1).
    swap_log: Vec<SwapMark>,
    /// The run station and the caller on the card when a contact was logged last, by the text as it is read now ([`CardTold::Logged`]).
    logged_calls: [Option<String>; 2],
    /// The callsigns that were on the card by the final text, each with the last time ([`Reader::settle`]).
    settled_calls: Vec<(String, f64)>,
    /// The values on the card that the final text put there ([`Reader::corrected`]).
    puts: Vec<PutMark>,
}

/// A value that the final text put on the card.
#[derive(Clone, Debug)]
struct PutMark {
    /// Its place among [`Area::values`].
    what: usize,
    put: Put,
    /// The start of the exchange of a report or a field.
    t_first: Option<f64>,
    /// How many contacts the card had seen begin then.
    starts: u64,
}

impl PutMark {
    fn is(&self, what: usize, value: &str, t_first: Option<f64>) -> bool {
        let same = self.what == what && self.put.value == value;
        same && (what == 0 || same_start(self.t_first, t_first))
    }
}

/// How many swaps of the operator the card keeps for the list under it (CR38c-1).
const SWAPS_KEPT: usize = 64;

/// Where the operator swapped the roles (D-5, UX38c-1). The swap is kept while the QSO on the card is there: it holds through the
/// exchanges of that QSO and ends with the first transmission of the next one (a `CQ`, or the first exchange after a `TU`). A `TU`
/// alone does not end it. The list under the card keeps the swap: an exchange finished inside the swap's window is listed with the
/// caller of the swapped roles, the run station (the words of its report are kept as heard).
#[derive(Clone, Debug, PartialEq)]
struct SwapMark {
    /// The QSO starts of the card when the swap was made: the swap ends at the next one.
    next: u64,
    /// The stream time the swap was made (the exchange on the card then starts there).
    from: f64,
    /// The run station of the swapped roles: the caller the list shows for the exchanges inside the swap.
    run: Option<String>,
}

/// What a card is told besides the text (T67.16, [`Reader`]).
#[derive(Clone, Debug)]
pub enum CardTold {
    /// The key silence of a channel ([`QsoModel::set_key_silence`]).
    KeySilence(u32, Option<f64>),
    /// A channel closed ([`QsoModel::end_channel`]).
    End(u32),
    /// A channel closed, its station is not forgotten ([`QsoModel::flush_channel`]).
    Flush(u32),
    /// The station is forgotten ([`QsoModel::forget_station`]).
    Forget,
    /// The dial of the radio brought another station to the tone.
    NextStation,
    /// The dial of the radio moved the tones by so many Hz, read at that stream time.
    Turned(f64, f64),
    /// All the fast turns of the dial that are known.
    Turns(FastTurns),
    /// The format of the exchange ([`QsoModel::set_format`]).
    Format(ExchangeFormat),
    /// The callsign of the operator ([`QsoModel::set_own_call`]).
    OwnCall(String),
    /// The country table ([`QsoModel::set_zones`]).
    Zones(Option<Arc<CtyTable>>),
    /// When the decoder stamps its letters ([`QsoModel::set_stamp`]).
    Stamp(Option<Stamp>),
    /// The operator swapped the roles: who runs and who is the caller then.
    Swap(Option<String>, Option<String>),
    /// The contact on the card is in the log ([`QsoBank::close_logged`]).
    Logged,
}

impl Reader for QsoModel {
    type Told = CardTold;

    fn take(&mut self, step: &Step<CardTold>) {
        match step {
            Step::Char(channel, ch) => self.push(*channel, ch),
            Step::Call(c) => self.set_call(&c.text),
            Step::Time(now_s) => self.tick(*now_s),
            Step::Told(CardTold::KeySilence(channel, silence_s)) => {
                self.set_key_silence(*channel, *silence_s)
            }
            Step::Told(CardTold::End(channel)) => self.end_channel(*channel),
            Step::Told(CardTold::Flush(channel)) => self.flush_channel(*channel),
            Step::Told(CardTold::Forget) => self.forget_station(),
            Step::Told(CardTold::NextStation) => self.next_station(),
            Step::Told(CardTold::Turned(delta_hz, at_s)) => self.note_turn(*delta_hz, *at_s),
            Step::Told(CardTold::Turns(turns)) => self.tracker.set_turns(turns.clone()),
            Step::Told(CardTold::Format(format)) => self.set_format(format.clone()),
            Step::Told(CardTold::OwnCall(call)) => self.set_own_call(call),
            Step::Told(CardTold::Zones(zones)) => self.set_zones(zones.as_ref()),
            Step::Told(CardTold::Stamp(stamp)) => self.set_stamp(*stamp),
            Step::Told(CardTold::Swap(run, caller)) => {
                // the second opinion may have named the two as the operator wanted them
                let now = self.areas(None);
                let is = |a: &Area, wanted: &Option<String>| a.call.is_some() && a.call == *wanted;
                let done = is(&now.run, run) || is(&now.caller, caller);
                if !done || is(&now.run, caller) || is(&now.caller, run) {
                    self.swap_roles();
                }
            }
            Step::Told(CardTold::Logged) => {
                let now = self.areas(None);
                self.logged_calls = [now.run.call, now.caller.call];
            }
        }
    }

    fn settle(&mut self, t: f64) {
        let areas = self.areas(None);
        self.settled_calls
            .retain(|(_, s)| t - s < crate::reread::KEEP_S);
        for call in [areas.run.call, areas.caller.call].into_iter().flatten() {
            match self.settled_calls.iter_mut().find(|(c, _)| *c == call) {
                Some(x) => x.1 = t,
                None => self.settled_calls.push((call, t)),
            }
        }
    }

    fn corrected(&mut self, before: &Self, upto_s: f64) {
        let (mut old, new) = (before.areas(None), self.areas(None));
        let same = |a: &Area, b: &Area| {
            let call = a.values()[0];
            call.is_some() && call == b.values()[0]
        };
        // the swap of the operator ended with the final text, or went on with it: both stations stand in the other area now, each with what it had
        let moved = before.roles_swapped() != self.roles_swapped();
        if moved && !same(&old.run, &new.run) && !same(&old.caller, &new.caller) {
            std::mem::swap(&mut old.run, &mut old.caller);
        }
        let starts = self.tracker.qso_nexts();
        let mut puts = Vec::new();
        for (old, new) in [(&old.run, &new.run), (&old.caller, &new.caller)] {
            let t_first = new.t_first();
            for (what, (shown, value)) in old.values().into_iter().zip(new.values()).enumerate() {
                let Some(value) = value else { continue };
                if shown == Some(value) {
                    // it keeps its mark
                    let mark = before.puts.iter().find(|p| p.is(what, value, t_first));
                    puts.extend(mark.cloned());
                    continue;
                }
                let put = Put {
                    value: value.to_string(),
                    shown: shown.map(str::to_string),
                    upto_s,
                };
                puts.push(PutMark {
                    what,
                    put,
                    t_first,
                    starts,
                });
            }
        }
        self.puts = puts;
    }
}

impl Reread<QsoModel> {
    fn tell(&mut self, what: CardTold) {
        self.take(Step::Told(what), false);
    }

    /// [`QsoModel::set_format`]: the cards call it every frame.
    fn set_format(&mut self, format: &ExchangeFormat) {
        if format != self.format() {
            self.tell(CardTold::Format(format.clone()));
        }
    }

    /// [`QsoModel::set_own_call`].
    fn set_own_call(&mut self, call: &str) {
        if call.trim().to_uppercase() != self.own_call().unwrap_or("") {
            self.tell(CardTold::OwnCall(call.to_string()));
        }
    }

    /// [`QsoModel::set_zones`]: the cards call it every frame, too.
    fn set_zones(&mut self, zones: Option<&Arc<CtyTable>>) {
        if zones.map(Arc::as_ptr) != self.tracker.zones().map(Arc::as_ptr) {
            self.tell(CardTold::Zones(zones.cloned()));
        }
    }

    /// [`QsoModel::set_stamp`].
    fn set_stamp(&mut self, stamp: Option<Stamp>) {
        if stamp != self.tracker.stamp() {
            self.tell(CardTold::Stamp(stamp));
        }
    }

    /// [`QsoModel::swap_roles`], with the roles that the operator wants.
    fn swap_roles(&mut self) {
        if self.can_swap() {
            let now = self.areas(None);
            self.tell(CardTold::Swap(now.caller.call, now.run.call));
        }
    }
}

impl Default for QsoModel {
    /// No operator, the format that rewards only the report word.
    fn default() -> Self {
        Self::new(ExchangeFormat::RstAny, "")
    }
}

impl QsoModel {
    /// A model for `format` and the operator `own_call` (empty = none).
    pub fn new(format: ExchangeFormat, own_call: &str) -> Self {
        let mut tracker = ExchangeTracker::new(format);
        tracker.set_own_call(own_call);
        QsoModel {
            tracker,
            swapped: None,
            swap_log: Vec::new(),
            logged_calls: [None, None],
            settled_calls: Vec::new(),
            puts: Vec::new(),
        }
    }

    /// A model with nothing heard, for the same format and operator (Clear: the operator stays the operator, L7-5) and with the same country table.
    pub fn fresh(&self) -> Self {
        let own = self.tracker.own_call().unwrap_or("");
        let mut m = Self::new(self.tracker.format().clone(), own);
        m.tracker.set_zones(self.tracker.zones());
        m.tracker.set_stamp(self.tracker.stamp());
        m.tracker.set_turns(self.tracker.turns().clone());
        m
    }

    /// Starts over with another format (what was heard is forgotten, the swap too); the same format changes nothing, so the
    /// swap of the operator stays (the cards call this every frame, T38.19).
    pub fn set_format(&mut self, format: ExchangeFormat) {
        if format != *self.tracker.format() {
            self.tracker.set_format(format);
            self.swapped = None;
            self.swap_log.clear();
        }
    }

    /// The format.
    pub fn format(&self) -> &ExchangeFormat {
        self.tracker.format()
    }

    /// Swaps the roles of the current exchange (T38.19): the run station and the caller trade their callsigns, reports and fields
    /// (the areas of [`QsoModel::areas`] trade their places). A second swap takes it back. Without a current exchange nothing
    /// happens. The swap is kept while the QSO is on the card (D-5, UX38c-1): a `TU` does not end it; the first transmission of the
    /// next QSO (a `CQ`, or the first exchange after a `TU`) does.
    pub fn swap_roles(&mut self) {
        if !self.can_swap() {
            return;
        }
        if self.roles_swapped() {
            // the swap is taken back: it is not listed either
            self.swapped = None;
            self.swap_log.pop();
        } else {
            let mark = SwapMark {
                next: self.tracker.qso_nexts(),
                from: self.tracker.view().map_or(0.0, |v| v.t_start),
                run: self.tracker.area_run_call().map(str::to_string),
            };
            self.swapped = Some(mark.clone());
            self.swap_log.push(mark);
            // the list of the swaps is bounded: the swaps of the exchanges still listed are the last ones (CR38c-1)
            if self.swap_log.len() > SWAPS_KEPT {
                self.swap_log.remove(0);
            }
        }
    }

    /// Whether the roles of the card are swapped by the operator (T38.19, D-5, UX38c-1): the swap holds until the next QSO starts
    /// on the card (the first transmission of it: a `CQ`, or the first exchange after a `TU`); a `TU` alone does not end it.
    pub fn roles_swapped(&self) -> bool {
        self.swapped
            .as_ref()
            .is_some_and(|m| m.next == self.tracker.qso_nexts())
    }

    /// Whether `t` (an exchange's start) lies in a swap of the list: made before it, and before the next QSO started.
    fn swap_of(&self, t: f64) -> Option<&SwapMark> {
        self.swap_log
            .iter()
            .find(|m| t >= m.from && self.tracker.qso_next_at(m.next).is_none_or(|end| t < end))
    }

    /// Whether there is a current exchange, so that a swap changes the card (UX38-10; the swap of the operator needs it).
    pub fn can_swap(&self) -> bool {
        self.tracker.view().is_some()
    }

    /// The swap state of the card of this model (UX38-6, UX38-10).
    pub fn swap_state(&self) -> SwapState {
        SwapState {
            swapped: self.roles_swapped(),
            swappable: self.can_swap(),
        }
    }

    /// How many QSOs this card has started so far (a `CQ` heard, or the first exchange after a QSO ended). Read-only: the checks of
    /// the card invariants (`crates/cw-lang/tests/scenarios.rs`, T38.20 krok 0a) use it to see where a QSO ends.
    pub fn qso_starts(&self) -> u64 {
        self.tracker.qso_nexts()
    }

    /// The values of `area` that the final text put there. That of the callsign of the station that `runs` ends when the next contact begins: it stands on the
    /// card for hours.
    fn put_on(&self, area: &Area, runs: bool) -> AreaPut {
        let (values, t_first) = (area.values(), area.t_first());
        std::array::from_fn(|what| {
            let is = |p: &&PutMark| values[what].is_some_and(|v| p.is(what, v, t_first));
            let mark = self.puts.iter().find(is)?;
            let over = what == 0 && runs && self.tracker.qso_nexts() > mark.starts;
            (!over).then(|| mark.put.clone())
        })
    }

    /// When the last contact began.
    fn last_start_s(&self) -> Option<f64> {
        let last = self.tracker.qso_nexts().checked_sub(1)?;
        self.tracker.qso_next_at(last)
    }

    /// The operator's callsign (upper case, empty = none): his own overs are not on the card.
    pub fn set_own_call(&mut self, call: &str) {
        self.tracker.set_own_call(call);
    }

    /// The operator's callsign, if any.
    pub fn own_call(&self) -> Option<&str> {
        self.tracker.own_call()
    }

    /// The country table: in a contest with CQ zones it tells whose a zone is that both stations of a contact may have sent (SPEC §18, T67.18).
    /// Without one the card reads the exchanges all the same.
    pub fn set_zones(&mut self, zones: Option<&Arc<CtyTable>>) {
        self.tracker.set_zones(zones);
    }

    /// When the decoder stamps a letter (by default as the neural decoder does), `None` for RTTY: the silence between two words is measured by it, which
    /// tells two transmissions apart that follow each other quickly (SPEC §18 "Znak przeczytany dwa razy", T67.46d).
    pub fn set_stamp(&mut self, stamp: Option<Stamp>) {
        self.tracker.set_stamp(stamp);
    }

    /// The role of `call` at stream time `now_s`: [`Role::Own`] for the operator's callsign, [`Role::Run`] for the station that
    /// runs, [`Role::Unknown`] for anything else (the role of a caller is in [`ExchangeView::role`](crate::exchtracker::ExchangeView::role)).
    pub fn role_of(&self, call: &str, now_s: f64) -> Role {
        self.tracker.role_of(call, now_s)
    }

    /// The two fixed areas of the card: the run station with its newest exchange, and the caller (the newest exchange of any other
    /// station, or of one whose role is not known: `?`). With `zones` the zones are checked as in [`QsoModel::view`].
    ///
    /// Only the latest [`AREA_SCAN`] exchanges are looked at (a long contest does not cost a copy of every exchange on each repaint,
    /// RC-6), and only those that ended after the station was last forgotten (a retune, a new file, 120 s of silence of the run
    /// station: RC-3). The run area names the run station of now (the operator while he runs, RC-7) and shows its newest
    /// exchange, never another station's. When the run station's newest exchange is addressed to a callsign that has no newer
    /// exchange of its own, the caller area names that callsign with dashes instead of the caller of the QSO before (RU-2);
    /// an over of the operator that names a callsign does the same (RU-3). An exchange whose sender is not known and that
    /// stood after a callsign, with no run station heard, is the run station's: the area shows it as `?` (RU-4).
    pub fn areas(&self, zones: Option<&CtyTable>) -> Areas {
        let run_call = self.tracker.area_run_call().map(str::to_string);
        let forgot = self.tracker.forgot_at();
        let mut all = self.tracker.recent(AREA_SCAN);
        all.retain(|v| forgot.is_none_or(|f| v.t_last > f));
        all.sort_by(|a, b| a.t_last.total_cmp(&b.t_last));
        let is_run = |v: &ExchangeView| {
            v.role == Role::Run
                && run_call.as_deref().is_some_and(|r| {
                    v.sender_text()
                        .is_some_and(|c| crate::sender::same_station(r, &c))
                })
        };
        // the run station's newest exchange; and, with nobody known to run, the newest exchange of a sender that is not known that
        // stood after a callsign (the run station answering that callsign)
        let run_x = all.iter().rev().find(|v| is_run(v)).cloned();
        let answer = |v: &ExchangeView| {
            run_call.is_none()
                && v.role == Role::Unknown
                && v.report.is_some()
                && v.call.is_some()
                && !v.call_is_sender
        };
        // (the `?` run station is forgotten after the same silence as a named one, RC6-10)
        let now = self.tracker.now_s();
        let unknown_x = all
            .iter()
            .rev()
            .find(|v| answer(v) && now - v.t_last <= crate::sender::CQ_CALL_MEMORY_S)
            .cloned();
        // (T38.11) nobody is known to run, and an exchange addressed to the operator has no sender known: the station that ran sent
        // it (the CQ station did not give its callsign). The run area shows it as `?`, the operator as the addressee; it is no caller.
        let to_operator = |v: &ExchangeView| {
            run_call.is_none()
                && v.report.is_some()
                && !v.call_is_sender
                && v.lead.as_deref().is_some_and(|c| {
                    self.own_call()
                        .is_some_and(|o| crate::sender::is_operator_call(o, c))
                })
        };
        // the operator's exchange is remembered as long as the unknown sender's (W1): a newer exchange of an unknown sender that
        // stood after a callsign takes the run area over from it
        let operator_x = all
            .iter()
            .rev()
            .find(|v| to_operator(v) && now - v.t_last <= crate::sender::CQ_CALL_MEMORY_S)
            .filter(|v| unknown_x.as_ref().is_none_or(|u| u.t_last <= v.t_last))
            .cloned();
        // the operator works the station that runs: his callsign begins the contact as that of any other caller does (T67.46a)
        let own_contact = self.tracker.own_contact().filter(|c| {
            let runs = self.own_call().zip(run_call.as_deref());
            runs.is_some_and(|(o, r)| !crate::sender::is_operator_call(o, r))
                && forgot.is_none_or(|f| c.last_s > f)
        });
        let own_x = |v: &ExchangeView| own_contact.is_some_and(|c| c.has(v));
        let caller_x = all
            .iter()
            .rev()
            .filter(|v| !own_x(v))
            .find(|v| {
                v.role != Role::Run
                    && (v.report.is_some() || v.call.is_some())
                    && !answer(v)
                    && !to_operator(v)
            })
            // the caller of the contact before calls CQ itself now: it is the run station, not its own caller, and no older caller answers it either
            .filter(|v| {
                let sender = v.sender_text();
                let runs = run_call.as_deref().zip(sender.as_deref());
                !runs.is_some_and(|(r, c)| base(r) == base(c))
            })
            // the run station has sent the exchange of the next contact: the caller of the one before is no part of it (a `CQ` alone leaves both)
            .filter(|v| {
                let next = self.last_start_s().zip(run_x.as_ref());
                !next.is_some_and(|(at, r)| v.t_last < at && at <= r.t_last)
            })
            .cloned();
        let check = |v: ExchangeView| match zones {
            Some(t) => self.tracker.check_view(v, t),
            None => v,
        };
        // an exchange the operator or the run station addressed to a callsign: that callsign is the caller to come
        let addressed = |v: &ExchangeView| {
            v.lead.clone().filter(|c| {
                // the operator is no caller to come: his own callsign in front of the run station's report is S&P
                !run_call
                    .as_deref()
                    .is_some_and(|r| crate::sender::same_station(r, c))
                    && !self
                        .own_call()
                        .is_some_and(|o| crate::sender::is_operator_call(o, c))
            })
        };
        let newest_t = |v: &Option<ExchangeView>| v.as_ref().map_or(f64::MIN, |x| x.t_last);
        let mut run = Area {
            call: run_call.clone(),
            to: None,
            exchange: run_x.clone().map(check),
        };
        let mut caller = match &caller_x {
            Some(v) => Area {
                call: v.sender_text().or_else(|| Some("?".to_string())),
                to: v.call.clone().filter(|_| !v.call_is_sender),
                exchange: Some(check(v.clone())),
            },
            None => Area::default(),
        };
        // the placeholder of a station the operator addressed (his own over, no report): the callsign with dashes
        let placeholder = self.tracker.view().filter(|v| {
            v.report.is_none()
                && v.call.is_some()
                && !v.call_is_sender
                && forgot.is_none_or(|f| v.t_last > f)
        });
        // run exchange newer than the caller's, addressed to another callsign: the caller to come
        let newer_run = run_x
            .as_ref()
            .filter(|v| v.t_last > newest_t(&caller_x))
            .and_then(addressed);
        if let Some(v) = &operator_x {
            run = Area {
                call: Some("?".to_string()),
                to: v.lead.clone(),
                exchange: Some(check(v.clone())),
            };
        }
        // an unknown sender after a callsign, with nobody running: the run station's exchange `?`, the callsign the caller to come
        if run_x.is_none() && operator_x.is_none() {
            if let Some(v) = &unknown_x {
                // the `?` run station keeps its exchange until the next exchange of a run station or a CQ replaces it, also after
                // the caller answered (RU5-4); the callsign it addressed is the caller to come only while no newer caller stands
                run = Area {
                    call: run_call.clone().or_else(|| Some("?".to_string())),
                    to: None,
                    exchange: Some(check(v.clone())),
                };
                if v.t_last >= newest_t(&caller_x) {
                    if let Some(c) = addressed(v) {
                        caller = Area {
                            call: Some(c),
                            to: None,
                            exchange: None,
                        };
                    }
                }
            }
        }
        let to_come = newer_run.or_else(|| {
            placeholder
                .as_ref()
                .filter(|p| p.t_last >= newest_t(&caller_x))
                .and_then(addressed)
        });
        if let Some(c) = to_come {
            let same_as_caller = caller_x
                .as_ref()
                .and_then(|v| v.sender_text())
                .is_some_and(|s| crate::sender::same_station(&s, &c));
            if !same_as_caller {
                caller = Area {
                    call: Some(c),
                    to: None,
                    exchange: None,
                };
            }
        }
        // the operator's callsign stands where the caller before him or a `?` would: before the first caller the row stays empty, and his own exchange is not
        // collected
        let own_now = own_contact.filter(|c| {
            let to_other = |v: &ExchangeView| {
                let to_own = v.lead.as_deref().zip(self.own_call());
                !to_own.is_some_and(|(l, o)| crate::sender::is_operator_call(o, l))
            };
            let next = self.last_start_s().zip(run_x.as_ref());
            c.last_s > newest_t(&caller_x)
                && !next.is_some_and(|(at, r)| c.last_s < at && at <= r.t_last && to_other(r))
                && !run_x
                    .as_ref()
                    .is_some_and(|r| r.t_last > c.last_s && r.lead.is_some() && to_other(r))
        });
        if own_now.is_some() && all.iter().any(|v| v.role != Role::Run) {
            caller = Area {
                call: self.own_call().map(str::to_string),
                to: None,
                exchange: None,
            };
            // what the station sent to the caller before him goes with that caller (T67.46d)
            let before = |v: &ExchangeView| own_now.is_some_and(|c| c.is_after(v));
            run.exchange = run.exchange.filter(|v| !before(v));
        }
        // the operator swapped the roles of this exchange (T38.19): the two areas trade places, each with its words
        if self.roles_swapped() {
            return Areas {
                run: caller,
                caller: run,
            };
        }
        Areas { run, caller }
    }

    /// One decoded character of `channel`.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        self.tracker.push(channel, ch);
    }

    /// Stream time advanced.
    pub fn tick(&mut self, now_s: f64) {
        self.tracker.tick(now_s);
    }

    /// The key silence of `channel` (T38.6): see [`ExchangeTracker::set_key_silence`].
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.tracker.set_key_silence(channel, silence_s);
    }

    /// A channel closed; when it was the last one, what the rule remembers of the station on it is forgotten.
    pub fn end_channel(&mut self, channel: u32) {
        self.tracker.end_channel(channel);
    }

    /// Forgets the CQ station, the addressee and the sender the text named (a new file, a retune).
    pub fn forget_station(&mut self) {
        self.tracker.forget_station();
        // the swap is taken away, but the list keeps the roles of its finished exchanges (CR38c-4)
        self.swapped = None;
    }

    /// The dial of the radio brought another station to the tone ([`ExchangeTracker::next_station`]).
    fn next_station(&mut self) {
        self.tracker.next_station();
        self.swapped = None;
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at `at_s` ([`crate::turns`]).
    fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.tracker.note_turn(delta_hz, at_s);
    }

    /// A channel closed, but its station is not forgotten: the word being typed is finished and the rest stays.
    pub fn flush_channel(&mut self, channel: u32) {
        self.tracker.flush_channel(channel);
    }

    /// The callsign tracker found a callsign (or more evidence for one).
    pub fn set_call(&mut self, call: &str) {
        self.tracker.set_call(Some(call.to_string()));
    }

    /// The exchange now (`None` before the first report); with `zones` its zone is checked against the country list at once.
    pub fn view(&self, zones: Option<&CtyTable>) -> Option<ExchangeView> {
        match zones {
            Some(t) => self.tracker.view_checked(t),
            None => self.tracker.view(),
        }
    }

    /// Whether the exchange the engine's zone warning is about (the callsign `call` sent a wrong zone in the transmission that ran from
    /// `t_start` to `t_end`) is one the card is sure about: its sender stands with strong evidence ([`Evidence::is_strong`]). The
    /// warning sign of the text follows this, as the card's does; an exchange that is not found is
    /// not sure. Only the exchanges of that transmission count (RC6-9): one the station sent before it does not answer for it.
    pub fn zone_sign_is_strong(&self, call: &str, t_start: f64, t_end: f64) -> bool {
        self.tracker
            .recent(AREA_SCAN)
            .iter()
            .filter(|v| {
                v.sender_text()
                    .is_some_and(|c| crate::sender::same_station(&c, call))
                    && v.t_last >= t_start - ZONE_SIGN_SLACK_S
                    && v.t_last <= t_end + ZONE_SIGN_SLACK_S
            })
            .max_by(|a, b| a.t_last.total_cmp(&b.t_last))
            .is_some_and(|v| v.evidence.is_strong())
    }

    /// The newest `n` exchanges of the list under the card, oldest first; checked like [`QsoModel::view`].
    pub fn previous(&self, n: usize, zones: Option<&CtyTable>) -> Vec<ExchangeView> {
        // an exchange finished inside a swap of the operator keeps the swapped roles (UX38c-1): before the zone check, so that the
        // check and the warning are those of the station that is listed as the caller (CR38c-3)
        let list = self
            .tracker
            .previous_last(n)
            .into_iter()
            .map(|v| self.swapped_view(v));
        let mut list: Vec<ExchangeView> = match zones {
            Some(t) => list.map(|v| self.tracker.check_view(v, t)).collect(),
            None => list.collect(),
        };
        // the current one that no area has (its sender calls CQ itself now) is nowhere else
        if let Some(v) = self.view(zones) {
            if !self.areas(zones).have(&v) {
                put_newest(&mut list, v, n);
            }
        }
        list
    }

    /// `v` with the roles of a swap of the operator applied (UX38c-1): the caller is the run station of the swap, the zone of the
    /// exchange is not checked against the old caller (the checks run after this).
    fn swapped_view(&self, mut v: ExchangeView) -> ExchangeView {
        if let Some(run) = self.swap_of(v.t_start).and_then(|m| m.run.clone()) {
            v.call = Some(run);
            v.read = None;
            v.role = Role::Run;
            v.call_is_sender = true;
            v.zone_ok = None;
            v.zone_note = None;
        }
        v
    }
}

/// The QSO models of the cards: the one model of today, and, behind a switch that is OFF by default, one model per channel
///. With the switch off nothing here differs from a lone [`QsoModel`]: every call
/// goes to `main`, which also answers every query through `Deref`. With it on, the words of each channel also feed a model of
/// that channel, so words of different channels never meet on one card; `main` keeps receiving everything (it is what the switch
/// off shows). Nothing here decodes, detects channels or adds a rule of its own: every channel's model is a plain [`QsoModel`].
///
/// Every model reads its text again when the second opinion has judged it ([`Reread`], T67.16). The automaton reads the raw text only.
#[derive(Clone, Debug, Default)]
pub struct QsoBank {
    main: Reread<QsoModel>,
    per_channel: bool,
    /// The models of the channels are fed (CW in every mode) whether or not they are drawn: switching the cards per channel on in
    /// the middle of a contest shows the run stations already heard (RU5-6), and in the mode with one signal the label at its tone
    /// names the station of that channel ([`QsoBank::channel_areas`]).
    collect: bool,
    channels: std::collections::BTreeMap<u32, Reread<QsoModel>>,
    freqs: std::collections::BTreeMap<u32, f64>,
    /// The channels that closed and when (stream time): their cards stay for [`CLOSED_KEEP_S`] seconds, dimmed, and a callsign
    /// no longer goes to them (RC-4).
    closed: std::collections::BTreeMap<u32, f64>,
    /// The stream time of the last letter of each channel that the cards read (spaces are not letters; a letter that waits for the second
    /// opinion counts only if the final text has it), for the age of a closed card (T44.44).
    last_letter: std::collections::BTreeMap<u32, f64>,
    /// A channel that took over the card of one that closed (its station came back on a new channel id): old id to new id, so that a
    /// selection or a callsign that still names the old id finds the card.
    aliases: std::collections::BTreeMap<u32, u32>,
    /// The channels with a lower id belong to a signal the operator tuned away from ([`QsoBank::leave_signal`]): no channel takes their
    /// cards over, and they are not in the list of the cards.
    left_before: u32,
    /// The channels with a lower id were heard at a place the radio left ([`QsoBank::leave_place`]): they name nobody at any tone.
    gone_before: u32,
    /// How far the one signal was fine-tuned since the operator chose it, Hz ([`QsoBank::tune_signal`], [`QsoBank::turn_dial`]).
    tuned_hz: f64,
    /// The dial of the radio took the station of the one signal away from the tone ([`QsoBank::turn_dial`]): the next channel is of another one.
    taken_away: bool,
    /// Whether the one card is of the station that is listened to, after a tuning in the window ([`QsoBank::tune_to`]).
    one_tone: onetone::OneTone,
    /// The callsign at the one tone, without doubt, now or the last one ([`QsoBank::set_tone_calls`]).
    tone_call: Option<ToldCall>,
    /// The same for each channel.
    tone_calls: std::collections::BTreeMap<u32, ToldCall>,
    /// The tones that can be heard, from the last tuning of the radio ([`QsoBank::shift_freqs`]).
    heard: Option<std::ops::RangeInclusive<f64>>,
    /// The latest stream time the bank knows.
    now_s: f64,
    /// The engine that is shown (T38.20 B2); the old card is always fed.
    engine: CardEngine,
    /// The operator's mode for the automaton (`set_mode`); the old card has none and ignores it.
    mode: Mode,
    /// The automaton's main card, fed with the same characters and events as the old one, while the engine is not `Legacy`.
    auto: Option<QsoFsm>,
    /// The automaton's cards of the channels, mirroring `channels` (the same keys, the same moves when a channel takes a card).
    auto_channels: std::collections::BTreeMap<u32, QsoFsm>,
    /// What the text comes from (T52.3), for the automaton's cards; the old card ignores it.
    source: TextSource,
    /// The cards closed because the contact is in the log (FUNC2.4), one entry per card. Only what is shown changes: the trackers know nothing of it.
    logged: Vec<LoggedMark>,
    /// The list of callsigns, for a callsign that nobody knows (T67.20). Only what is shown changes, too.
    list: fromlist::CallList,
}

/// A card closed because its contact was logged.
#[derive(Clone, Debug)]
struct LoggedMark {
    /// The channel of the card, `None` for the main one.
    channel: Option<u32>,
    /// The identifier of the contact.
    id: String,
    /// The callsign in the log, and whose place on the card it had: that of the run station (0) or of the caller (1); `None`: the callsign was corrected.
    call: String,
    place: Option<usize>,
    /// When the card was closed: an exchange that began later opens it again.
    at: f64,
    /// The caller it showed then: another callsign there opens it again too. The old card knows it itself, for the second opinion can have another letter in
    /// the callsign ([`QsoBank::logged_caller`]).
    caller: Option<String>,
    /// The contact is not in the log now, or is one with another station: the card is shown. The mark stays for a correction that takes it back.
    off: bool,
}

/// A contact that closed a card, and what the second opinion has in the place of its station ([`QsoBank::logged_readings`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoggedReading<'a> {
    /// The identifier of the contact.
    pub id: &'a str,
    /// The callsign in the log.
    pub call: &'a str,
    /// The stream time when it was logged.
    pub at: f64,
    /// The other callsign that the station has by the text as it is read now; `None`: it has the logged one, or none.
    pub read: Option<&'a str>,
}

/// The newest exchange of a station that ended this long (stream seconds) after the transmission the zone check ended (or before it
/// began) is still the one the warning is about (the card's words end a little after the engine's transmission).
const ZONE_SIGN_SLACK_S: f64 = 3.0;
/// A zone warning of the engine is held this long (stream seconds) after its transmission before the text draws its sign, so that the
/// card has finished the words of that transmission and has its evidence.
pub const ZONE_SIGN_HOLD_S: f64 = 3.0;

/// Zone warnings waiting for the card's evidence: the sign in the text is drawn only when the card is sure (RU5-3). Both editions
/// hold the warnings of the engine here and draw what [`ZoneSignHold::release`] returns.
#[derive(Clone, Debug)]
pub struct ZoneSignHold<T> {
    held: Vec<HeldSign<T>>,
}

/// A warning that waits: when it is due, its channel, transmission, callsign and what the edition draws.
#[derive(Clone, Debug)]
struct HeldSign<T> {
    due_s: f64,
    channel: u32,
    t_start: f64,
    t_end: f64,
    call: String,
    payload: T,
}

impl<T> Default for ZoneSignHold<T> {
    fn default() -> Self {
        ZoneSignHold { held: Vec::new() }
    }
}

impl<T> ZoneSignHold<T> {
    /// An empty hold.
    pub fn new() -> Self {
        Self::default()
    }

    /// A warning about `call` in the transmission of `channel` that ran from `t_start` to `t_end`; `payload` is what the edition draws.
    pub fn hold(&mut self, channel: u32, t_start: f64, t_end: f64, call: &str, payload: T) {
        self.held.push(HeldSign {
            due_s: t_end + ZONE_SIGN_HOLD_S,
            channel,
            t_start,
            t_end,
            call: call.to_string(),
            payload,
        });
    }

    /// How many warnings wait.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    /// True when none waits.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The warnings whose time has come at stream time `now_s` (all of them with `all`, at the end of a stream): those the card is sure
    /// about are returned, the others are dropped (the card says them quietly).
    pub fn release(&mut self, now_s: f64, all: bool, bank: &QsoBank) -> Vec<T> {
        let mut out = Vec::new();
        let mut keep = Vec::new();
        for h in self.held.drain(..) {
            if all || h.due_s <= now_s {
                if bank.zone_sign_is_strong(h.channel, &h.call, h.t_start, h.t_end) {
                    out.push(h.payload);
                }
            } else {
                keep.push(h);
            }
        }
        self.held = keep;
        out
    }

    /// Forgets what waits (the text was cleared).
    pub fn clear(&mut self) {
        self.held.clear();
    }
}

/// A closed channel keeps its card this long (stream seconds) in the list of channel cards.
pub const CLOSED_KEEP_S: f64 = 60.0;
/// A channel that opens within this many Hz of a channel that closed less than [`CLOSED_KEEP_S`] seconds ago is the same station
/// (the track was dropped after 15 s of silence): it takes over the card.
pub const REOPEN_HZ: f64 = 20.0;
/// A tuning of the one signal by this many Hz is the same tone: a click is rounded to 5 Hz.
const SAME_TONE_HZ: f64 = 5.0;

impl std::ops::Deref for QsoBank {
    type Target = QsoModel;
    fn deref(&self) -> &QsoModel {
        &self.main
    }
}

impl QsoBank {
    /// A bank for `format` and the operator `own_call`, one model, the switch off.
    pub fn new(format: ExchangeFormat, own_call: &str) -> Self {
        QsoBank {
            main: Reread::new(QsoModel::new(format, own_call)),
            ..QsoBank::default()
        }
    }

    /// A bank with nothing heard, for the same format and operator (Clear, a new file); the switch keeps its position.
    pub fn fresh(&self) -> Self {
        QsoBank {
            main: Reread::new(self.main.fresh()),
            per_channel: self.per_channel,
            collect: self.collect,
            channels: std::collections::BTreeMap::new(),
            freqs: self.freqs.clone(),
            closed: std::collections::BTreeMap::new(),
            last_letter: std::collections::BTreeMap::new(),
            aliases: std::collections::BTreeMap::new(),
            left_before: 0,
            gone_before: 0,
            tuned_hz: 0.0,
            taken_away: self.taken_away,
            one_tone: self.one_tone.fresh(),
            tone_call: self.tone_call.clone(),
            tone_calls: self.tone_calls.clone(),
            heard: self.heard.clone(),
            now_s: self.now_s,
            engine: self.engine,
            mode: self.mode,
            auto: self.auto.as_ref().map(QsoFsm::fresh),
            auto_channels: std::collections::BTreeMap::new(),
            source: self.source,
            logged: Vec::new(),
            list: self.list.fresh(),
        }
    }

    /// Closes the card of `channel` (`None`: the main card), because the contact `id` it shows is in the log, with the callsign `call`; its station stands at
    /// `place` on the card: that of the run station (0) or of the caller (1). The exchange goes to the list under the card; the card shows a station again with
    /// the first exchange that begins after now.
    pub fn close_logged(&mut self, channel: Option<u32>, id: &str, call: &str, place: usize) {
        let channel = channel.map(|c| self.resolve(c));
        // a contact saved again closes what it closed before, not an exchange that began since
        let again = |m: &&mut LoggedMark| m.channel == channel && m.id == id;
        if let Some(m) = self.logged.iter_mut().find(again) {
            m.off = false;
            // the callsign was corrected in the log: what the card had in its place before says nothing against the new one
            m.place = (base(&m.call) == base(call)).then_some(place);
            m.call = call.into();
            return;
        }
        self.logged.retain(|m| m.channel != channel);
        self.logged.push(LoggedMark {
            channel,
            id: id.into(),
            call: call.into(),
            place: Some(place),
            at: self.now_s,
            caller: self.areas_raw(channel, None).caller.call,
            off: false,
        });
        let card = match channel {
            Some(c) => self.channels.get_mut(&c),
            None => Some(&mut self.main),
        };
        if let Some(card) = card {
            card.tell(CardTold::Logged);
        }
    }

    /// The run station and the caller on the card of `m` when it was closed, as the card knows them now. The automaton reads no second opinion.
    fn logged_calls(&self, m: &LoggedMark) -> Option<&[Option<String>; 2]> {
        let card = match m.channel {
            _ if self.engine == CardEngine::Automaton => None,
            Some(c) => self.channels.get(&c),
            None => Some(&self.main),
        };
        card.map(|card| &card.logged_calls)
    }

    /// The caller on the card of `m` when it was closed.
    fn logged_caller<'a>(&'a self, m: &'a LoggedMark) -> Option<&'a str> {
        self.logged_calls(m)
            .map_or(m.caller.as_deref(), |calls| calls[1].as_deref())
    }

    /// The contacts that closed the cards as they are now, each with the callsign that the second opinion has in the place of the logged one (T67.22): it comes
    /// after the transmission, and the contact can be in the log by then.
    pub fn logged_readings(&self) -> impl Iterator<Item = LoggedReading<'_>> {
        self.logged.iter().filter(|m| !m.off).map(|m| {
            let calls = self.logged_calls(m);
            let of = |i: usize| calls.and_then(|c| c.get(i)).and_then(Option::as_deref);
            let has = |i: usize| of(i).is_some_and(|c| base(c) == base(&m.call));
            let read = m.place.and_then(of).filter(|c| !c.contains('?'));
            LoggedReading {
                id: &m.id,
                call: &m.call,
                at: m.at,
                read: read.filter(|_| !has(0) && !has(1)),
            }
        })
    }

    /// The contact `id` has the callsign `call` in the log now, or is not there any more (`None`): the cards closed for it are shown again, unless it is still
    /// one with the same station.
    pub fn reopen_logged(&mut self, id: &str, call: Option<&str>) {
        for m in self.logged.iter_mut().filter(|m| m.id == id) {
            let same = call.is_some_and(|c| base(c) == base(&m.call));
            m.off |= !same;
        }
    }

    /// Every card is shown again: cards are not closed for the log any more.
    pub fn reopen_all_logged(&mut self) {
        self.logged.clear();
    }

    /// The mark of the card of `channel`, when it was closed.
    fn logged_mark(&self, channel: Option<u32>) -> Option<&LoggedMark> {
        self.logged.iter().find(|m| m.channel == channel && !m.off)
    }

    /// `areas` as the card of `channel` shows them: what was there when it was closed is left out.
    fn without_logged(&self, channel: Option<u32>, mut areas: Areas) -> Areas {
        let Some(m) = self.logged_mark(channel) else {
            return areas;
        };
        for a in [&mut areas.run, &mut areas.caller] {
            a.exchange.take_if(|v| v.t_start <= m.at);
        }
        let run = areas.run.exchange.is_some();
        // a caller named by the run station has no exchange yet
        let caller = areas.caller.exchange.is_some()
            || areas.caller.call.is_some() && areas.caller.call.as_deref() != self.logged_caller(m);
        if !caller {
            areas.caller = Area::default();
        }
        if !run && !caller {
            areas.run = Area::default();
        }
        areas
    }

    /// The list under the card of `channel`: `list`, with the exchange the card showed when it was closed as the newest one.
    fn with_logged(
        &self,
        channel: Option<u32>,
        mut list: Vec<ExchangeView>,
        current: Option<ExchangeView>,
        n: usize,
    ) -> Vec<ExchangeView> {
        let at = self.logged_mark(channel).map(|m| m.at);
        if let Some(v) = current.filter(|v| at.is_some_and(|t| v.t_start <= t)) {
            let same = |x: &ExchangeView| x.call == v.call && x.t_start >= v.t_start;
            if !list.iter().any(same) {
                list.push(v);
            }
        }
        let skip = list.len().saturating_sub(n);
        list.split_off(skip)
    }

    /// The areas of a card as the shown engine has them, closed or not.
    fn areas_raw(&self, channel: Option<u32>, zones: Option<&CtyTable>) -> Areas {
        self.areas_of(channel, zones, |m| m)
    }

    /// [`QsoBank::areas_raw`] of the model that `which` takes from the old card.
    fn areas_of(
        &self,
        channel: Option<u32>,
        zones: Option<&CtyTable>,
        which: impl Fn(&Reread<QsoModel>) -> &QsoModel,
    ) -> Areas {
        let automaton = self.engine == CardEngine::Automaton;
        let (auto, old) = match channel {
            Some(c) => (self.auto_channels.get(&c), self.channels.get(&c)),
            None => (self.auto.as_ref(), Some(&self.main)),
        };
        match (auto, old) {
            (Some(a), _) if automaton => a.areas_old(),
            (_, Some(m)) => which(m).areas(zones),
            _ => Areas::default(),
        }
    }

    /// The engine the bank shows (T38.20 B2). See [`CardEngine`].
    pub fn engine(&self) -> CardEngine {
        self.engine
    }

    /// Chooses the engine. The automaton starts with the format, the operator and the mode of the bank, and sees what is heard from
    /// now on (the old card is always fed; a switch of the engine does not replay the words). `Legacy` drops the automaton.
    pub fn set_engine(&mut self, engine: CardEngine) {
        self.engine = engine;
        if engine == CardEngine::Legacy {
            self.auto = None;
            self.auto_channels.clear();
            return;
        }
        if self.auto.is_none() {
            let mut a = QsoFsm::new(
                self.main.format().clone(),
                self.main.own_call().unwrap_or(""),
            );
            a.set_mode(self.mode);
            a.set_source(self.source);
            self.auto = Some(a);
        }
    }

    /// The operator's mode (plan B 2.6), for the automaton: the old card has no mode and ignores it, so its measures do not change.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if let Some(a) = self.auto.as_mut() {
            a.set_mode(mode);
        }
        for a in self.auto_channels.values_mut() {
            a.set_mode(mode);
        }
    }

    /// What the text comes from (T52.3): the automaton's cards read RTTY text with the RTTY rules (`TextSource::Rtty`). The old card
    /// ignores it, so its measures do not change. The default is CW.
    pub fn set_source(&mut self, source: TextSource) {
        self.source = source;
        if let Some(a) = self.auto.as_mut() {
            a.set_source(source);
        }
        for a in self.auto_channels.values_mut() {
            a.set_source(source);
        }
    }

    /// What the text of the bank comes from.
    pub fn source(&self) -> TextSource {
        self.source
    }

    /// The operator's mode the bank holds.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The automaton's main card (`None` on the `Legacy` engine). Read-only; the look of the invariant checks reads it.
    pub fn automaton(&self) -> Option<&QsoFsm> {
        self.auto.as_ref()
    }

    /// The automaton's cards of the channels, in channel order (they exist while the cards per channel are fed).
    pub fn automaton_channels(&self) -> impl Iterator<Item = (u32, &QsoFsm)> {
        self.auto_channels.iter().map(|(c, a)| (*c, a))
    }

    /// The main card of the automaton as the program and the page read it (`CardState`, plan B 2.7); `None` on the `Legacy` engine.
    pub fn shadow_state(&self) -> Option<CardState> {
        self.auto.as_ref().map(QsoFsm::state)
    }

    /// The areas of the automaton's main card in the old card's shape (the displayed order); `None` on the `Legacy` engine.
    pub fn shadow_areas(&self) -> Option<Areas> {
        self.auto.as_ref().map(QsoFsm::areas_old)
    }

    /// Switches the cards per channel on or off: what is drawn. Off forgets the models of the channels unless they are collected
    /// ([`QsoBank::set_collect_channels`]); the main model is untouched either way.
    pub fn set_per_channel(&mut self, on: bool) {
        if self.per_channel && !on && !self.collect {
            self.channels.clear();
            self.auto_channels.clear();
        }
        self.per_channel = on;
    }

    /// Feeds the models of the channels (CW, not RTTY) whatever is drawn; off forgets them unless the cards per channel are on.
    pub fn set_collect_channels(&mut self, on: bool) {
        if self.collect && !on && !self.per_channel {
            self.channels.clear();
            self.auto_channels.clear();
            self.closed.clear();
            self.last_letter.clear();
            self.aliases.clear();
        }
        self.collect = on;
    }

    /// Whether the models of the channels are fed.
    pub fn collects_channels(&self) -> bool {
        self.collect
    }

    /// Whether every channel has a card of its own.
    pub fn per_channel(&self) -> bool {
        self.per_channel
    }

    /// The frequency of a channel (Hz), for the label of its card and for the callsign candidates (those carry a range of
    /// frequencies, not a channel).
    pub fn set_channel_freq(&mut self, channel: u32, hz: f64) {
        self.freqs.insert(channel, hz);
        self.list.opened(channel);
        self.one_tone.follow(channel, hz);
    }

    /// The tones of the channels (Hz) in the mode with many signals, also of those that closed not long ago, for [`crate::dxwatch::DxWatch::set_tones`].
    /// None in a mode with one signal ([`QsoBank::set_tone_calls`]).
    pub fn tones(&self) -> impl Iterator<Item = (u32, f64)> + '_ {
        let many = !self.list.is_one();
        self.freqs
            .iter()
            .filter(move |_| many)
            .map(|(c, hz)| (*c, *hz))
    }

    /// The operator tuned the one signal to the tone `hz`, from where the receiver follows a station no farther than `follows_hz` (and 100 Hz). The one card is
    /// hidden while the station whose letters it had last is farther than that; the first letter of another channel begins it anew. A way back before that
    /// shows it again.
    pub fn tune_to(&mut self, hz: f64, follows_hz: f64) {
        self.one_tone.choose(hz, follows_hz);
    }

    /// The engine opened `channel` at `hz`. `true`: the dial of the radio brought another station to the one tone that is listened to
    /// ([`QsoBank::turn_dial`]). The one card is empty then, on both engines, and the caller puts aside what else it knows of the station before
    /// ([`crate::radar::RadarBoard::next_station`]). A channel at the tone of the last one is the same station, and one the engine changed to by itself is a
    /// neighbour in the same QSO: the cards go on. After a tuning in the window `hz` says better than the chosen tone where the receiver is
    /// ([`QsoBank::tune_to`]).
    pub fn open_channel(&mut self, channel: u32, hz: f64) -> bool {
        let before = self.freqs.range(..channel).next_back().map(|x| *x.1);
        let told = self.tone_call.take();
        self.tone_call = told.map(|t| t.clone().next_channel(&t, self.now_s));
        self.set_channel_freq(channel, hz);
        let other = std::mem::take(&mut self.taken_away)
            && before.is_none_or(|b| (b - hz).abs() > REOPEN_HZ);
        if other {
            self.list.leave(self.now_s, channel);
            self.retune();
            self.main.tell(CardTold::NextStation);
            self.one_tone.pass();
        }
        self.one_tone.opened(hz);
        other
    }

    /// Starts over with another format (all models).
    pub fn set_format(&mut self, format: ExchangeFormat) {
        self.main.set_format(&format);
        for m in self.channels.values_mut() {
            m.set_format(&format);
        }
        if let Some(a) = self.auto.as_mut() {
            a.set_format(format.clone());
        }
        for a in self.auto_channels.values_mut() {
            a.set_format(format.clone());
        }
    }

    /// The country table ([`QsoModel::set_zones`], all models). The automaton does without it.
    pub fn set_zones(&mut self, zones: Option<&Arc<CtyTable>>) {
        for m in self.channels.values_mut().chain([&mut self.main]) {
            m.set_zones(zones);
        }
    }

    /// When the decoder stamps a letter ([`QsoModel::set_stamp`], all models). The automaton does without it.
    pub fn set_stamp(&mut self, stamp: Option<Stamp>) {
        for m in self.channels.values_mut().chain([&mut self.main]) {
            m.set_stamp(stamp);
        }
    }

    /// The operator's callsign (all models).
    pub fn set_own_call(&mut self, call: &str) {
        self.main.set_own_call(call);
        for m in self.channels.values_mut() {
            m.set_own_call(call);
        }
        if let Some(a) = self.auto.as_mut() {
            a.set_own_call(call);
        }
        for a in self.auto_channels.values_mut() {
            a.set_own_call(call);
        }
    }

    /// One decoded character of `channel`.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        self.hear(channel, ch, false);
    }

    /// [`QsoBank::push`] for a character that `waits` for the second opinion: the cards show it until [`QsoBank::final_text`] brings the judged text.
    pub fn hear(&mut self, channel: u32, ch: &DecodedChar, waits: bool) {
        if ch.is_word_cut() {
            // nothing was heard: whoever has an open word of the channel forgets it
            self.main.take(Step::Char(channel, ch.clone()), waits);
            if let Some(m) = self.channels.get_mut(&channel) {
                m.take(Step::Char(channel, ch.clone()), waits);
            }
            let auto = self.auto.iter_mut();
            for a in auto.chain(self.auto_channels.get_mut(&channel)) {
                a.push(channel, ch);
            }
            return;
        }
        self.list.heard(channel, ch.time_s);
        if !waits && ch.token != cw_core::token::SPACE {
            self.read_letter(channel, ch.time_s);
        }
        let hz = self.freqs.get(&channel).copied();
        if ch.token != cw_core::token::SPACE && self.one_tone.letter(channel, hz) {
            self.main.tell(CardTold::NextStation);
        }
        self.main.take(Step::Char(channel, ch.clone()), waits);
        if let Some(a) = self.auto.as_mut() {
            a.push(channel, ch);
        }
        if self.per_channel || self.collect {
            if !self.channels.contains_key(&channel) {
                // a station that came back on its frequency after its track was dropped keeps its card (RC-4)
                if let Some(old) = self.closed_near(channel) {
                    if let Some(m) = self.channels.remove(&old) {
                        self.channels.insert(channel, m);
                    }
                    if let Some(a) = self.auto_channels.remove(&old) {
                        self.auto_channels.insert(channel, a);
                    }
                    self.closed.remove(&old);
                    // the channel counts its own letters
                    self.last_letter.remove(&old);
                    if let Some(told) = self.tone_calls.remove(&old) {
                        let now = self.tone_calls.remove(&channel);
                        let now = now.map_or_else(|| told.clone(), |now| now.after(&told));
                        let now = now.next_channel(&told, self.now_s);
                        self.tone_calls.insert(channel, now);
                    }
                    self.freqs.remove(&old);
                    self.aliases.insert(old, channel);
                    self.list.take_over(old, channel);
                    // the mark goes with its card
                    for m in self.logged.iter_mut().filter(|m| m.channel == Some(old)) {
                        m.channel = Some(channel);
                    }
                }
            }
            let main = &self.main;
            self.channels
                .entry(channel)
                .or_insert_with(|| Reread::new(main.fresh()))
                .take(Step::Char(channel, ch.clone()), waits);
            if let Some(a) = self.auto.as_ref() {
                self.auto_channels
                    .entry(channel)
                    .or_insert_with(|| a.fresh())
                    .push(channel, ch);
            }
            self.closed.remove(&channel);
        }
    }

    /// The second opinion has judged the text of `channel` up to `t`: `chars` is its final text since the last time, `calls` the callsigns read from it. From
    /// the next [`QsoBank::tick`] on the cards show what they would show had they read that from the beginning.
    pub fn final_text(
        &mut self,
        channel: u32,
        t: f64,
        chars: &[DecodedChar],
        calls: &[CallCandidate],
    ) {
        self.main.judged(channel, t, chars, calls);
        let id = self.resolve(channel);
        for ch in chars {
            if ch.token != cw_core::token::SPACE && !ch.is_word_cut() {
                self.read_letter(id, ch.time_s);
            }
        }
        for c in calls {
            if self.list.has_place(c) {
                self.list.add(id, c);
            }
        }
        if let Some(m) = self.channels.get_mut(&id) {
            m.judged(channel, t, chars, calls);
        }
    }

    /// The cards of `channel` read a letter of the second `t_s`; an older one, which comes late, changes nothing.
    fn read_letter(&mut self, channel: u32, t_s: f64) {
        let last = self.last_letter.entry(channel).or_insert(t_s);
        *last = last.max(t_s);
    }

    /// The closed channel whose card `channel` takes over with its first character (RC-4): the nearest one within [`REOPEN_HZ`], none of a
    /// signal the operator tuned away from.
    fn closed_near(&self, channel: u32) -> Option<u32> {
        self.closed_within_reach(channel)
            .filter(|(c, _)| !self.is_left(*c))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(c, _)| c)
    }

    /// The closed channels with a card within [`REOPEN_HZ`] of `channel`, each with its distance (Hz), the oldest first.
    fn closed_within_reach(&self, channel: u32) -> impl Iterator<Item = (u32, f64)> + '_ {
        let hz = self.freqs.get(&channel).copied().unwrap_or(f64::NAN);
        self.closed
            .keys()
            .filter(move |c| **c != channel && self.channels.contains_key(c))
            .filter_map(move |c| Some((*c, (self.freqs.get(c).copied()? - hz).abs())))
            .filter(|(_, d)| *d <= REOPEN_HZ)
    }

    /// The channel belongs to a signal the operator tuned away from ([`QsoBank::leave_signal`]).
    fn is_left(&self, channel: u32) -> bool {
        channel < self.left_before
    }

    /// The key silence of `channel` in every model of the bank that has words of it (T38.6, [`QsoModel::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        let told = CardTold::KeySilence(channel, silence_s);
        if let Some(m) = self.channels.get_mut(&channel) {
            m.tell(told.clone());
        }
        self.main.tell(told);
        if let Some(a) = self.auto.as_mut() {
            a.set_key_silence(channel, silence_s);
        }
        for a in self.auto_channels.values_mut() {
            a.set_key_silence(channel, silence_s);
        }
    }

    /// Stream time advanced.
    pub fn tick(&mut self, now_s: f64) {
        self.now_s = self.now_s.max(now_s);
        self.main.take(Step::Time(now_s), false);
        for m in self.channels.values_mut() {
            m.take(Step::Time(now_s), false);
        }
        if let Some(a) = self.auto.as_mut() {
            a.tick(now_s);
        }
        for a in self.auto_channels.values_mut() {
            a.tick(now_s);
        }
        // the cards of channels that closed long ago go (RC-4: the list does not keep every channel of the contest)
        let now = self.now_s;
        let gone: Vec<u32> = self
            .closed
            .iter()
            .filter(|(_, t)| now - **t > CLOSED_KEEP_S)
            .map(|(c, _)| *c)
            .collect();
        for c in gone {
            self.forget_channel(c);
        }
    }

    /// Forgets a closed channel and its card.
    fn forget_channel(&mut self, c: u32) {
        self.closed.remove(&c);
        self.last_letter.remove(&c);
        self.channels.remove(&c);
        self.auto_channels.remove(&c);
        self.tone_calls.remove(&c);
        self.freqs.remove(&c);
        self.logged.retain(|m| m.channel.is_none_or(|x| x != c));
        self.aliases.retain(|old, new| *old != c && *new != c);
    }

    /// How long ago (stream seconds) the last letter of a closed channel was heard, `None` while it is open or unknown: the card
    /// of a closed channel is drawn dimmed with this age. The closing, which comes later, counts only when no letter of the channel
    /// is known; the card still leaves the list [`CLOSED_KEEP_S`] after the closing.
    pub fn closed_for(&self, channel: u32) -> Option<f64> {
        let closed = self.closed.get(&channel)?;
        let heard = self
            .last_letter
            .get(&channel)
            .map_or(*closed, |t| t.min(*closed));
        Some((self.now_s - heard).max(0.0))
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        self.main.close(channel);
        if let Some(m) = self.channels.get_mut(&channel) {
            m.close(channel);
        }
        self.main.tell(CardTold::End(channel));
        if let Some(a) = self.auto.as_mut() {
            a.end_channel(channel);
        }
        let Some(m) = self.channels.get_mut(&channel) else {
            // nobody was heard on it
            self.freqs.remove(&channel);
            return;
        };
        // the card of the channel keeps its station until it goes (the same station may come back on a new channel)
        m.tell(CardTold::Flush(channel));
        if let Some(a) = self.auto_channels.get_mut(&channel) {
            a.flush_channel(channel);
        }
        self.closed.insert(channel, self.now_s);
    }

    /// The frequency changed (a retune, plan B 2.4, decision 2026-12-04 3): the automaton's cards are empty. The old card is not
    /// touched here: its stations are forgotten by [`QsoBank::end_channel`] of the last channel, and it keeps the run station it had
    /// (the end of a signal keeps the card).
    pub fn retune(&mut self) {
        if let Some(a) = self.auto.as_mut() {
            a.retune();
        }
        for a in self.auto_channels.values_mut() {
            a.retune();
        }
    }

    /// The operator tuned the one signal by `moved_hz`, `stepped_hz` of it with steps of the keys or of the wheel. The steps are fine tuning: it is
    /// the same station, and the next channel takes its card over (RC-4) while they stay within [`REOPEN_HZ`] together. A click or a typed value
    /// chooses another signal ([`QsoBank::leave_signal`]).
    pub fn tune_signal(&mut self, moved_hz: f64, stepped_hz: f64) {
        self.tuned_hz += moved_hz;
        self.taken_away = false;
        let chosen_hz = moved_hz - stepped_hz;
        if !(chosen_hz.abs() <= SAME_TONE_HZ && self.tuned_hz.abs() <= REOPEN_HZ) {
            self.leave_signal();
        }
    }

    /// The id after the newest channel.
    fn next_id(&self) -> u32 {
        let newest = self.freqs.keys().next_back();
        newest.map_or(0, |c| c.saturating_add(1))
    }

    /// One signal was picked from many. Its label was heard at that very tone, and the fine tuning counts from it. The one card had the last exchange of any
    /// signal: it is hidden, and begins anew with the first letter of the next channel.
    pub fn pick_signal(&mut self) {
        self.one_tone.pick(self.next_id());
        (self.tuned_hz, self.taken_away) = (0.0, false);
        self.list.leave_all(self.now_s);
    }

    /// The operator left the one signal for another one. The radio may have moved in the meantime, so even a tone a few Hz away can be another
    /// station: no channel takes the older cards over. What they heard at the tone is only a doubtful callsign of its label
    /// ([`QsoBank::channel_label`]) until it is read again or they are forgotten.
    pub fn leave_signal(&mut self) {
        self.tuned_hz = 0.0;
        if let Some(newest) = self.freqs.keys().next_back() {
            self.left_before = self.left_before.max(newest.saturating_add(1));
        }
        self.list.leave_all(self.now_s);
    }

    /// The radio went somewhere else: at the same tone there is another station now. What was heard before names nobody there, not even with the
    /// question mark that [`QsoBank::leave_signal`] leaves.
    pub fn leave_place(&mut self) {
        self.leave_signal();
        self.gone_before = self.left_before;
    }

    /// After [`QsoBank::leave_place`], when it is known that the stations from before are not there: the one card is hidden from the next channel on, until
    /// a letter comes.
    pub fn leave_card(&mut self) {
        self.one_tone.leave();
    }

    /// The dial of the radio was turned by hand and the band moved by `delta_hz` (the event `DialTurned` of the engine). The callsigns go with it
    /// ([`QsoBank::shift_freqs`]). How far it moved is known, so they are not in doubt, and a station that comes back to the tone is taken over as ever
    /// (RC-4). `tone_hz` is the one tone that is listened to, `None` with many signals: it stayed, and so did a channel that heard nobody on it.
    pub fn turn_dial(
        &mut self,
        delta_hz: f64,
        tone_hz: Option<f64>,
        band: std::ops::RangeInclusive<f64>,
    ) {
        if !delta_hz.is_finite() {
            return;
        }
        let newest = self.freqs.iter().next_back().map(|(c, hz)| (*c, *hz));
        self.shift_freqs(delta_hz, band);
        let (Some(tone_hz), Some((newest, hz))) = (tone_hz, newest) else {
            return;
        };
        let heard = self.channels.contains_key(&newest);
        if !heard {
            self.freqs.insert(newest, hz);
        }
        self.taken_away = heard && (hz + delta_hz - tone_hz).abs() > REOPEN_HZ;
        // the station that was fine-tuned went the same way; further than that it is another one, and the count begins anew
        self.tuned_hz -= delta_hz;
        if self.tuned_hz.abs() > REOPEN_HZ {
            self.tuned_hz = 0.0;
        }
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at the stream time `at_s`: what is read of the sound around a fast turn stays out of
    /// the cards ([`crate::turns`]). Call it with [`QsoBank::turn_dial`].
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        for m in self.channels.values_mut().chain([&mut self.main]) {
            m.tell(CardTold::Turned(delta_hz, at_s));
        }
        let auto = self.auto.iter_mut();
        for a in auto.chain(self.auto_channels.values_mut()) {
            a.note_turn(delta_hz, at_s);
        }
    }

    /// The radio hears the band the other way round (CW and CW-R): the callsign of the tone `f` is at `c_hz` − `f` now.
    pub fn mirror_freqs(&mut self, c_hz: f64) {
        if c_hz.is_finite() {
            self.freqs.values_mut().for_each(|hz| *hz = c_hz - *hz);
            self.one_tone.moved(|hz| c_hz - hz);
        }
    }

    /// Forgets the tones of the channels: a new session of the engine begins, the channels of the one before are gone, and the numbers of the new ones
    /// may be lower. A bank after a Clear ([`QsoBank::fresh`]) knows them on.
    pub fn forget_tones(&mut self) {
        self.freqs.clear();
        self.list.forget_numbers();
        self.taken_away = false;
        self.one_tone.forget();
    }

    /// The whole spectrum moved by `delta_hz` (the radio was tuned, `Engine::shift_tracks`): the tones of the cards move with it, so that the card
    /// of a closed channel does not lie at the tone where another station is now. One whose tone is outside `band` cannot be heard and is not in the
    /// list of the cards, but the callsign is known as long as ever ([`CLOSED_KEEP_S`]), for the radio can come back.
    pub fn shift_freqs(&mut self, delta_hz: f64, band: std::ops::RangeInclusive<f64>) {
        if !delta_hz.is_finite() || delta_hz == 0.0 {
            return;
        }
        for hz in self.freqs.values_mut() {
            *hz += delta_hz;
        }
        self.one_tone.moved(|hz| hz + delta_hz);
        self.heard = Some(band);
    }

    /// Whether the card of closed channel `c` has no place in the list of the cards: the operator tuned away from its signal, or its tone cannot be
    /// heard.
    fn is_out(&self, c: u32) -> bool {
        let hz = self.freqs.get(&c).copied().unwrap_or(0.0);
        self.is_left(c) || self.heard.as_ref().is_some_and(|band| !band.contains(&hz))
    }

    /// Takes back the bank from before a Clear (undo). The tones of the channels and the fine tuning are those of now, and a signal the operator
    /// tuned away from since then stays left ([`QsoBank::leave_signal`], [`QsoBank::leave_place`]). `old` heard nothing since: the caller gives it the final
    /// text that came for it ([`crate::reread::Cleared`]) and ends the channels that closed ([`QsoBank::end_channel`]).
    pub fn take_back(&mut self, old: QsoBank) {
        let since = std::mem::replace(self, old);
        self.freqs.extend(since.freqs);
        self.left_before = self.left_before.max(since.left_before);
        self.gone_before = self.gone_before.max(since.gone_before);
        self.tuned_hz = since.tuned_hz;
        self.taken_away = since.taken_away;
        if since.one_tone.has_passed() {
            self.main.tell(CardTold::NextStation);
        }
        self.one_tone = since.one_tone;
        self.tone_call = since.tone_call;
        for (c, told) in since.tone_calls {
            let told = match self.tone_calls.remove(&c) {
                Some(before) => told.after(&before),
                None => told,
            };
            self.tone_calls.insert(c, told);
        }
        self.heard = since.heard;
        self.list.take_back(since.list);
        let turns = since.main.tracker.turns();
        for m in self.channels.values_mut().chain([&mut self.main]) {
            m.tell(CardTold::Turns(turns.clone()));
        }
        for a in self.auto.iter_mut().chain(self.auto_channels.values_mut()) {
            a.set_turns(turns.clone());
        }
    }

    /// Forgets the CQ station, the addressee and the sender the text named (all models).
    pub fn forget_station(&mut self) {
        for m in self.channels.values_mut().chain([&mut self.main]) {
            m.tell(CardTold::Forget);
        }
        // the frequency changed: the automaton's card is empty (plan B 2.4, decision 2026-12-04 3)
        if let Some(a) = self.auto.as_mut() {
            a.retune();
        }
        for a in self.auto_channels.values_mut() {
            a.retune();
        }
    }

    /// Whether the exchange of a zone warning of `channel` is one the card is sure about ([`QsoModel::zone_sign_is_strong`]): with the
    /// cards per channel drawn it asks the card of that channel (the one that shows the warning), otherwise the one card (RC6-4).
    pub fn zone_sign_is_strong(&self, channel: u32, call: &str, t_start: f64, t_end: f64) -> bool {
        let model = if self.per_channel {
            self.channels.get(&self.resolve(channel))
        } else {
            None
        };
        model
            .unwrap_or(&self.main)
            .zone_sign_is_strong(call, t_start, t_end)
    }

    /// The id a card of a channel has now: a channel that took over the card of one that closed answers for it (a selection or a callsign
    /// that still names the old id finds the card).
    pub fn resolve(&self, channel: u32) -> u32 {
        let mut c = channel;
        for _ in 0..8 {
            match self.aliases.get(&c) {
                Some(n) if *n != c => c = *n,
                _ => break,
            }
        }
        c
    }

    /// The older ids whose card the channel `channel` took over (a station that came back on a new channel id): a selection that
    /// still names one of them is this channel's.
    pub fn was(&self, channel: u32) -> Vec<u32> {
        self.aliases
            .keys()
            .copied()
            .filter(|old| self.resolve(*old) == channel)
            .collect()
    }

    /// The callsign tracker found a callsign whose newest word came from `channel` (the field `channel` of the candidate, RC-4): the
    /// main model gets it as ever; with the cards per channel it goes to the card of that channel (open or closed and not yet
    /// gone), and to none when the channel has no card (a callsign of another channel never reaches a card). The frequency plays
    /// no part: a channel's tracked frequency drifts, and a closed channel's frequency is free again.
    ///
    /// One that `waits` for the second opinion holds until [`QsoBank::final_text`] brings the callsigns of the judged text.
    pub fn candidate(&mut self, call: &CallCandidate, waits: bool) {
        let step = Step::Call(Box::new(call.clone()));
        self.main.take(step.clone(), waits);
        if let Some(a) = self.auto.as_mut() {
            a.set_call_candidate(&call.text);
        }
        let id = self.resolve(call.channel);
        if !waits {
            self.list.add(id, call);
        }
        if !self.per_channel && !self.collect {
            return;
        }
        if let Some(m) = self.channels.get_mut(&id) {
            m.take(step, waits);
        }
        if let Some(a) = self.auto_channels.get_mut(&id) {
            a.set_call_candidate(&call.text);
        }
    }

    /// [`QsoBank::candidate`] for a callsign of which nothing else is known.
    pub fn set_call_for(&mut self, call: &str, channel: u32) {
        self.candidate(&CallCandidate::named(call, channel), false);
    }

    /// The main card and the cards of the channels by what they themselves read, without the callsigns they took from the labels
    /// ([`QsoBank::set_tone_calls`]): the labels take their certainty from these ([`crate::exch_card::card_certainty`]), so a name does not confirm itself.
    pub fn cards_as_heard(&self, zones: Option<&CtyTable>) -> Vec<Areas> {
        let cards = self.cards_of(zones, |m| m).into_iter();
        cards.map(|(_, areas)| areas).collect()
    }

    /// The callsigns that the cards have or had not long ago by what the final text alone says ([`Reread::settled`]), each with the last time; a card has read
    /// that up to the first text that waits. One that is closed for the log has only those that it shows.
    fn settled_calls(&self) -> Vec<(String, f64)> {
        let cards = self.cards_of(None, Reread::settled).into_iter();
        let calls = cards.flat_map(|(channel, areas)| {
            let card = channel.map_or(Some(&self.main), |c| self.channels.get(&c));
            let card = card.filter(|_| self.engine != CardEngine::Automaton);
            let upto = card.and_then(Reread::settled_s).unwrap_or(self.now_s);
            let now = [areas.run.call, areas.caller.call].into_iter().flatten();
            let open = card.filter(|_| self.logged_mark(channel).is_none());
            let before = open.map(|card| card.settled().settled_calls.iter().cloned());
            now.map(move |call| (call, upto))
                .chain(before.into_iter().flatten())
        });
        calls.collect()
    }

    /// The main card (`None`) and those of the channels, by the models that `which` takes from the old cards.
    fn cards_of(
        &self,
        zones: Option<&CtyTable>,
        which: impl Fn(&Reread<QsoModel>) -> &QsoModel,
    ) -> Vec<(Option<u32>, Areas)> {
        let main = (!self.is_between()).then_some(None);
        let shown = |c: &&u32| !(self.closed.contains_key(c) && self.is_out(**c));
        let channels = self.channels.keys().filter(|_| self.per_channel);
        main.into_iter()
            .chain(channels.filter(shown).map(|c| Some(*c)))
            .map(|c| (c, self.without_logged(c, self.areas_of(c, zones, &which))))
            .collect()
    }

    /// The old card of `channel` (`None`: the one card) while it is the one that is shown, and the callsign told of its tone.
    fn card(&self, channel: Option<u32>) -> Option<(&Reread<QsoModel>, Option<&ToldCall>)> {
        match channel {
            _ if self.engine == CardEngine::Automaton => None,
            Some(c) => Some((self.channels.get(&c)?, self.tone_calls.get(&c))),
            None => Some((&self.main, self.tone_call.as_ref())),
        }
    }

    /// The values that the final text put on the card of `channel` (`None`: the one card), which shows `areas`: of the run station, and of the caller (T67.16).
    pub fn put_on(&self, channel: Option<u32>, areas: &Areas) -> [AreaPut; 2] {
        let Some((card, told)) = self.card(channel) else {
            return Default::default();
        };
        // while the roles are swapped the run station stands in the area of the caller
        let swapped = card.roles_swapped();
        let mut run = card.put_on(&areas.run, !swapped);
        // a station that only the Radar names
        let told = told.filter(|t| areas.run.call.as_ref() == Some(&t.call.text));
        let told = told.filter(|_| self.read_on(channel, areas)[0].is_none());
        let since = |p: &&Put| card.last_start_s().is_none_or(|t| t <= p.upto_s);
        let put = told.and_then(|t| t.put.as_ref()).filter(since);
        if put.is_some() && run[0].is_none() && card.areas(None).run.call != areas.run.call {
            run[0] = put.cloned();
        }
        [run, card.put_on(&areas.caller, swapped)]
    }

    /// Which of the values on the card of `channel` (`None`: the one card), which shows `areas`, only the first reading has: a text of it waits for the second
    /// opinion, and the final text that came so far does not have them (T67.16).
    pub fn unjudged(&self, channel: Option<u32>, areas: &Areas) -> Unjudged {
        let card = self.card(channel);
        let waits = card.and_then(|(card, told)| Some((card.settled_s()?, card, told)));
        let Some((upto, card, told)) = waits else {
            return Unjudged::default();
        };
        let settled = card.judged_only();
        let judged = settled.areas(None);
        let read = [&judged.run, &judged.caller];
        let told = told
            .filter(|t| t.from_s <= upto || t.put.is_some())
            .map(|t| t.call.text.as_str());
        // the list has only what is judged; another callsign that the card itself was read with may be of the first reading only
        let own = |c: &str| card.tracker.ran_as(c) && !settled.tracker.ran_as(c);
        let from_list = |c: &str| !own(c) || self.list.has(channel, c);
        let [run, caller] = self.read_on(channel, areas).map(|read| read.is_some());
        let run_call = areas.run.call.as_deref();
        let caller_call = areas.caller.call.as_deref();
        let run = run && run_call.is_none_or(from_list);
        let caller = caller && caller_call.is_none_or(from_list);
        [(&areas.run, run), (&areas.caller, caller)].map(|(area, listed)| {
            let (values, t_first) = (area.values(), area.t_first());
            std::array::from_fn(|what| {
                let judged = |v: &str| {
                    let has = |s: &&Area| {
                        s.values()[what] == Some(v)
                            && (what == 0 || same_start(s.t_first(), t_first))
                    };
                    read.iter().any(has) || what == 0 && (listed || told == Some(v))
                };
                values[what].is_some_and(|v| !judged(v))
            })
        })
    }

    /// Whether the operator swapped the roles on the card of channel `c`.
    fn roles_swapped_on(&self, c: u32) -> bool {
        match self.auto_channels.get(&c) {
            Some(a) if self.engine == CardEngine::Automaton => a.swap_state_old().swapped,
            _ => self.channels.get(&c).is_some_and(|m| m.roles_swapped()),
        }
    }

    /// The cards of the channels, in the order of their frequency (the lower channel first on equal frequencies). Empty while the
    /// switch is off.
    pub fn channel_cards(&self, zones: Option<&CtyTable>) -> Vec<ChannelCard> {
        self.cards_of_channels(zones, true)
    }

    /// [`QsoBank::channel_cards`]; without the callsigns of the list ([`QsoBank::take_from_list`]) for who only looks for a channel.
    fn cards_of_channels(&self, zones: Option<&CtyTable>, listed: bool) -> Vec<ChannelCard> {
        if !self.per_channel {
            return Vec::new();
        }
        let mut v: Vec<ChannelCard> = self
            .channels
            .keys()
            .filter(|c| !(self.closed.contains_key(c) && self.is_out(**c)))
            .map(|c| {
                let mut areas = self.without_logged(Some(*c), self.areas_raw(Some(*c), zones));
                let swapped = self.roles_swapped_on(*c);
                let named = !swapped && self.name_run(&mut areas, self.tone_calls.get(c));
                if listed {
                    self.take_from_list(Some(*c), &mut areas, (swapped, named), zones);
                }
                let t_last = [&areas.run, &areas.caller]
                    .iter()
                    .filter_map(|a| a.exchange.as_ref().map(|v| v.t_last))
                    .reduce(f64::max);
                ChannelCard {
                    channel: *c,
                    hz: self.freqs.get(c).copied().unwrap_or(0.0),
                    areas,
                    t_last,
                    closed_for: self.closed_for(*c),
                }
            })
            .collect();
        v.sort_by(|a, b| a.hz.total_cmp(&b.hz).then(a.channel.cmp(&b.channel)));
        v
    }

    /// The stations of an open `channel` for the label at its tone in the mode with one signal: what was heard on that channel, or, until its
    /// first character, on the one that closed at its frequency (RC-4; not after the operator tuned the one signal, [`QsoBank::leave_signal`]).
    /// `None`: nothing was. The one card ([`QsoBank::areas`]) cannot name them: it keeps the last QSO of any channel, so after a click on one
    /// of many stations it still shows another one.
    ///
    /// A swap of the roles on the one card holds here as well, while the callsigns on it are those heard on this channel. A card that is closed because
    /// its contact is in the log ([`QsoBank::close_logged`]) changes nothing here: the station is still at its tone.
    pub fn channel_areas(&self, channel: u32, zones: Option<&CtyTable>) -> Option<Areas> {
        let c = Some(channel)
            .filter(|c| self.channels.contains_key(c))
            .or_else(|| self.closed_near(channel))?;
        let own = self.areas_raw(Some(c), zones);
        if self.per_channel || !self.main_swap_raw().swapped {
            return Some(own);
        }
        let known = |a: &Areas| -> Vec<String> {
            [&a.run, &a.caller]
                .into_iter()
                .filter_map(|a| a.call.clone().filter(|c| !c.contains('?')))
                .collect()
        };
        let card = self.areas_raw(None, zones);
        let (heard, named) = (known(&own), known(&card));
        let here = !named.is_empty() && named.iter().all(|c| heard.contains(c));
        Some(if here { card } else { own })
    }

    /// The callsign label of the card of `channel`, whose areas are `areas` (T39.2): [`Areas::label`], but where nobody is known to run
    /// - the DX station the operator set, when it was heard on that channel. `dx` is that station and its channel
    ///   ([`crate::dxwatch::DxWatch::station`]): a DX station that works split seldom calls CQ, and the card alone cannot name it (`SP9QSO 5NN`,
    ///   `TU ZL7DX UP`);
    /// - else the station that signed a transmission there ([`ExchangeTracker::signed`]: `TU SP5QTH TEST`), with a `?` until it signs another one;
    /// - else the caller of the card, but no callsign that was only called ([`ExchangeTracker::only_called`]);
    /// - else a callsign that was sent alone before the transmission of the report (`DL5QSL`, a pause, `R 5NN 14`): the station that calls, at its
    ///   own tone. A station that calls names its tone only until another one calls there ([`ExchangeTracker::taken_since`]).
    ///
    /// The DX station has one tone, the one it was heard at. On another channel its callsign comes from the callers that thank it (`5NN TU ZL7DX`,
    /// twice in a row it even runs there by the rule of the card): it is not the label of their tone, unless the channel heard its `CQ`.
    ///
    /// A card that is closed because its contact is in the log ([`QsoBank::close_logged`]) has the label from before: the station is still at its tone.
    ///
    /// A callsign without its start (`1QRZ`) is no label, as in the Radar.
    pub fn card_label(
        &self,
        channel: u32,
        areas: &Areas,
        dx: Option<(&str, u32)>,
    ) -> Option<String> {
        let whole = |l: &String| !l.split(' ').any(crate::radar::cut_call);
        let label = self.card_label_as_read(channel, areas, dx)?;
        Some(self.label_as_shown(channel, label)).filter(whole)
    }

    /// [`QsoBank::card_label`] as it was read.
    fn card_label_as_read(
        &self,
        channel: u32,
        areas: &Areas,
        dx: Option<(&str, u32)>,
    ) -> Option<String> {
        // (nor does the callsign the card itself took from the label, [`QsoBank::set_tone_calls`], or from the list)
        let as_heard = self.per_channel || self.logged_mark(Some(channel)).is_some();
        let logged = as_heard.then(|| self.areas_raw(Some(channel), None));
        let areas = logged.as_ref().unwrap_or(areas);
        let heard = self.channels.get(&channel).map(|m| &m.tracker);
        let here = |on: u32| self.resolve(on) == self.resolve(channel);
        let elsewhere = |call: &str| {
            dx.is_some_and(|(c, on)| crate::sender::same_station(c, call) && !here(on))
        };
        let run = areas.run.call.as_deref().filter(|c| !c.contains('?'));
        let thanked = run.is_some_and(elsewhere) && heard.is_some_and(ExchangeTracker::run_by_tu);
        if run.is_some() && !thanked {
            return areas.label();
        }
        let caller = |h: &ExchangeTracker| {
            let since = areas.caller.exchange.as_ref().map(|x| x.t_last);
            areas.label().filter(|c| {
                !thanked && !h.only_called(c) && !since.is_some_and(|t| h.taken_since(c, t))
            })
        };
        let signed = |h: &ExchangeTracker| {
            let doubt = if h.signed_once() { "?" } else { "" };
            let call = h.signed().filter(|c| !elsewhere(c))?;
            Some(format!("{call}{doubt}"))
        };
        dx.filter(|(_, on)| here(*on))
            .map(|(call, _)| call.to_string())
            .or_else(|| signed(heard?))
            .or_else(|| caller(heard?).filter(|c| !elsewhere(c)))
            .or_else(|| {
                let call = heard?.sent_alone().filter(|c| !elsewhere(c));
                call.map(str::to_string)
            })
    }

    /// The callsign label of an open `channel` in the mode with one signal (T39.36): what was heard on it or on the channel it takes over
    /// ([`QsoBank::channel_areas`]). Without that, the callsign heard within [`REOPEN_HZ`] of its tone before the operator tuned away, with a `?`:
    /// the radio may have moved since. One heard before the radio is known to have gone elsewhere ([`QsoBank::leave_place`]) is none.
    /// `None`: the label is the frequency. `dx`: see [`QsoBank::card_label`].
    pub fn channel_label(
        &self,
        channel: u32,
        zones: Option<&CtyTable>,
        dx: Option<(&str, u32)>,
    ) -> Option<String> {
        self.channel_areas(channel, zones)
            .and_then(|areas| {
                let c = Some(channel).filter(|c| self.channels.contains_key(c));
                self.card_label(c.or_else(|| self.closed_near(channel))?, &areas, dx)
            })
            .or_else(|| {
                // the nearest tone that has a callsign, on a tie the newest
                self.closed_within_reach(channel)
                    .filter(|(c, _)| self.is_left(*c) && *c >= self.gone_before)
                    .filter_map(|(c, d)| {
                        let areas = self.areas_raw(Some(c), zones);
                        Some((d, self.card_label(c, &areas, dx)?))
                    })
                    .reduce(|best, x| if x.0 <= best.0 { x } else { best })
                    .map(|(_, label)| format!("{}?", label.trim_end_matches('?')))
            })
    }

    /// The channel whose card is shown: the one `chosen` (the operator's pick, `None` = follow the last speaker) when it still has a
    /// card, else the one that spoke last (the newest exchange; on a tie the lowest frequency). `None` without cards.
    pub fn selected_channel(&self, cards: &[ChannelCard], chosen: Option<u32>) -> Option<u32> {
        if let Some(c) = chosen
            .map(|c| self.resolve(c))
            .filter(|c| cards.iter().any(|x| x.channel == *c))
        {
            return Some(c);
        }
        let mut best: Option<&ChannelCard> = None;
        for c in cards {
            let newer = match (best, c.t_last) {
                (None, _) => true,
                (Some(b), Some(t)) => b.t_last.is_none_or(|bt| t > bt),
                (Some(_), None) => false,
            };
            if newer {
                best = Some(c);
            }
        }
        best.map(|c| c.channel)
    }

    /// The main card and the card of every channel the bank keeps (drawn or not), read-only: see [`CardProbe`]. The channel cards
    /// come in channel order, after the main card.
    pub fn card_probes(&self) -> Vec<CardProbe> {
        std::iter::once(CardProbe {
            channel: None,
            qso_starts: self.main.qso_starts(),
            swapped: self.main.roles_swapped(),
        })
        .chain(self.channels.iter().map(|(c, m)| CardProbe {
            channel: Some(*c),
            qso_starts: m.qso_starts(),
            swapped: m.roles_swapped(),
        }))
        .collect()
    }

    /// Whether the card of `channel` was closed and shows no exchange since.
    fn closed_now(&self, channel: Option<u32>) -> bool {
        self.logged_mark(channel).is_some()
            && self.without_logged(channel, self.areas_raw(channel, None)) == Areas::default()
    }

    /// The identifier of the logged contact that closed the main card, while the card shows no exchange since.
    pub fn closed_by_log(&self) -> Option<&str> {
        let id = self.logged_mark(None).map(|m| m.id.as_str());
        id.filter(|_| self.closed_now(None))
    }

    /// The swap state of the main card, whichever engine is shown (the automaton's on `Automaton`, the old card's otherwise).
    fn main_swap(&self) -> SwapState {
        if self.closed_now(None) || self.is_between() {
            return SwapState::default();
        }
        self.main_swap_raw()
    }

    /// The same as if the card were not closed for the log.
    fn main_swap_raw(&self) -> SwapState {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.swap_state_old(),
            _ => self.main.swap_state(),
        }
    }

    /// Whether the roles of the main card are swapped (UX38-6), the card [`QsoBank::areas`] shows. Read here, not through `Deref`, so
    /// that the engine answers (CRB2-2, CRB2-3). Without the cards per channel this is [`QsoBank::swap_state`]; with them it is the
    /// main card, as `areas` is (`swap_state(None)` would pick a channel's card).
    pub fn roles_swapped(&self) -> bool {
        self.main_swap().swapped
    }

    /// Whether the main card has an exchange a swap can change (UX38-10), the same answer as [`QsoBank::roles_swapped`].
    pub fn can_swap(&self) -> bool {
        self.main_swap().swappable
    }

    /// The role of `call` at stream time `now_s` on the main card (the automaton's on `Automaton`, the old card's otherwise, CRB2-3).
    pub fn role_of(&self, call: &str, now_s: f64) -> Role {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.card_role(call, now_s),
            _ => self.main.role_of(call, now_s),
        }
    }

    /// How many QSOs the main card has started, on the engine that is shown (CRB2-3).
    pub fn qso_starts(&self) -> u64 {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.qso_starts(),
            _ => self.main.qso_starts(),
        }
    }

    /// The swap state of the card that is drawn (UX38-6, UX38-10), the same card [`QsoBank::swap_roles`] swaps: the main model, or
    /// with the cards per channel the card `chosen` selects (`None` = the one that spoke last). Nothing to swap: the default.
    pub fn swap_state(&self, chosen: Option<u32>) -> SwapState {
        let automaton = self.engine == CardEngine::Automaton;
        if !self.per_channel {
            return self.main_swap();
        }
        let cards = self.cards_of_channels(None, false);
        let c = self.selected_channel(&cards, chosen);
        if c.is_some_and(|c| self.closed_now(Some(c))) {
            return SwapState::default();
        }
        match c.and_then(|c| self.auto_channels.get(&c)) {
            Some(a) if automaton => a.swap_state_old(),
            _ => c
                .and_then(|c| self.channels.get(&c))
                .map(|m| m.swap_state())
                .unwrap_or_default(),
        }
    }

    /// Swaps the roles of the exchange of the card that is drawn (T38.19): the main model, or with the cards per channel the card
    /// of the channel the card shows (`chosen` is the operator's pick, `None` = the one that spoke last, as [`selected_channel`]).
    ///
    /// [`selected_channel`]: QsoBank::selected_channel
    pub fn swap_roles(&mut self, chosen: Option<u32>) {
        // a closed card has nothing to swap
        if !self.logged.is_empty() && !self.swap_state(chosen).swappable {
            return;
        }
        if !self.per_channel {
            // nor has one that is hidden, for its station is left
            if self.is_between() {
                return;
            }
            self.main.swap_roles();
            if let Some(a) = self.auto.as_mut() {
                a.swap();
            }
            return;
        }
        let cards = self.cards_of_channels(None, false);
        if let Some(c) = self.selected_channel(&cards, chosen) {
            if let Some(m) = self.channels.get_mut(&c) {
                m.swap_roles();
            }
            if let Some(a) = self.auto_channels.get_mut(&c) {
                a.swap();
            }
        }
    }

    /// Whether the dial of the radio took the one station away from the tone and the next channel is not open yet, or the operator tuned away from it in the
    /// window and no letter came yet: the label of the trace is gone, and the card shows nobody with it. The card is only hidden: the same station may come back ([`QsoBank::open_channel`]).
    fn is_between(&self) -> bool {
        let newest = self.freqs.keys().next_back();
        let away = self.taken_away && newest.is_some_and(|c| self.closed.contains_key(c));
        away || self.one_tone.is_left()
    }

    /// The two areas of the card that is shown: the old card's, or on the `Automaton` engine the automaton's (the same shape). The zone
    /// check is the old card's and is not applied to the automaton's areas (its zone notes come in B5).
    pub fn areas(&self, zones: Option<&CtyTable>) -> Areas {
        if self.is_between() {
            return Areas::default();
        }
        let mut areas = self.without_logged(None, self.areas_raw(None, zones));
        let swapped = self.main_swap_raw().swapped;
        let named = !swapped && self.name_run(&mut areas, self.tone_call.as_ref());
        self.take_from_list(None, &mut areas, (swapped, named), zones);
        areas
    }

    /// Names a run station that is `?` on a card by the callsign `told` at its tone, where it is that station's. Returns whether it did.
    fn name_run(&self, areas: &mut Areas, told: Option<&ToldCall>) -> bool {
        let unnamed = areas.run.call.as_deref() == Some("?");
        // one in doubt only counts as heard since then ([`ToldCall::from_s`])
        let told = told.filter(|t| !t.call.uncertain || t.on_a_card);
        let (true, Some(told), Some(x)) = (unnamed, told, &areas.run.exchange) else {
            return false;
        };
        let call = told.call.text.as_str();
        let own = self.main.own_call();
        let other = areas.caller.call.as_deref();
        let ours = own.is_some_and(|o| crate::sender::is_operator_call(o, call))
            || other.is_some_and(|c| crate::sender::same_station(c, call));
        // one that did not sign may be the next caller, unless it was known when the exchange was sent
        let of_run = told.call.signed || told.from_s <= x.t_last;
        // the channel has ended: the name stays with the exchanges heard on it
        let then = told.to_s.is_none_or(|t| x.t_last <= t);
        let is_it = of_run && then && !ours;
        if is_it {
            areas.run.call = Some(call.to_string());
        }
        is_it
    }

    /// The callsigns the Radar has for the open channels ([`crate::radar::RadarBoard::tone_calls`]), those of the labels at the traces: a card shows
    /// them for a station that calls CQ and is `?` there. A channel that is not among them has none now; the exchanges
    /// heard before keep the name they had. `one`: the mode has one signal, and the one card is of its newest channel; else that card names nobody so.
    pub fn set_tone_calls(&mut self, calls: Vec<(u32, AtTone)>, one: bool) {
        self.list.set_one(one);
        let now_s = self.now_s;
        let mut newest = calls.last().filter(|_| one).map(|(_, at)| at.clone());
        let mut calls: std::collections::BTreeMap<u32, AtTone> = calls
            .into_iter()
            .map(|(c, at)| (self.resolve(c), at))
            .collect();
        // the channels that closed since the last time
        let gone = self
            .tone_calls
            .iter()
            .filter(|(c, _)| !calls.contains_key(c));
        let mut ends: std::collections::BTreeMap<u32, AtTone> = gone
            .filter_map(|(c, told)| Some((*c, told.at_the_end()?)))
            .collect();
        let one_told = self.tone_call.as_ref().filter(|_| newest.is_none());
        let mut one_ends = one_told.and_then(ToldCall::at_the_end);
        // as sure as the label: that of the Radar's row, or that of a card, by what the card itself read
        let of_channels = calls.values_mut().chain(ends.values_mut());
        let mut all: Vec<&mut AtTone> = of_channels
            .chain(&mut newest)
            .chain(&mut one_ends)
            .collect();
        if all
            .iter()
            .any(|a| a.call().is_some_and(|call| call.uncertain))
        {
            let cards = self.cards_as_heard(None).into_iter();
            let now = cards.flat_map(|a| [a.run.call, a.caller.call]).flatten();
            let (now, settled): (Vec<String>, _) = (now.collect(), self.settled_calls());
            all.iter_mut().for_each(|at| at.on_cards(&now, &settled));
        }
        if one_ends.is_some() {
            ToldCall::hear(&mut self.tone_call, one_ends, now_s);
        }
        ToldCall::hear(&mut self.tone_call, newest, now_s);
        for (c, told) in std::mem::take(&mut self.tone_calls) {
            let mut told = Some(told);
            if let Some(at) = ends.remove(&c) {
                ToldCall::hear(&mut told, Some(at), now_s);
            }
            ToldCall::hear(&mut told, calls.remove(&c), now_s);
            let card = self.channels.contains_key(&c);
            let told = told.filter(|t| t.to_s.is_none() || card);
            self.tone_calls.extend(told.map(|t| (c, t)));
        }
        for (c, at) in calls {
            let mut told = None;
            ToldCall::hear(&mut told, Some(at), now_s);
            self.tone_calls.extend(told.map(|t| (c, t)));
        }
    }

    /// Forgets the callsigns told by [`QsoBank::set_tone_calls`]: the stream time begins again (a playback).
    pub fn forget_tone_calls(&mut self) {
        self.tone_call = None;
        self.tone_calls.clear();
        self.list.restart();
    }

    /// [`QsoBank::view`] by what the card has read.
    fn view_as_read(&self, zones: Option<&CtyTable>) -> Option<ExchangeView> {
        if self.is_between() {
            return None;
        }
        let at = self.logged_mark(None).map(|m| m.at);
        self.view_raw(zones)
            .filter(|v| at.is_none_or(|t| v.t_start > t))
    }

    fn view_raw(&self, zones: Option<&CtyTable>) -> Option<ExchangeView> {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.view_old(),
            _ => self.main.view(zones),
        }
    }

    /// [`QsoBank::previous`] by what the card has read.
    fn previous_as_read(&self, n: usize, zones: Option<&CtyTable>) -> Vec<ExchangeView> {
        let list = match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.previous_old(n),
            _ => self.main.previous(n, zones),
        };
        if self.is_between() {
            // the card is hidden: what was copied last stands here
            let mut list = list;
            if let Some(v) = self.view_raw(zones) {
                put_newest(&mut list, v, n);
            }
            return list;
        }
        if self.logged_mark(None).is_none() {
            return list;
        }
        self.with_logged(None, list, self.view_raw(zones), n)
    }

    /// [`QsoBank::channel_previous`] by what the card has read.
    fn channel_previous_as_read(
        &self,
        channel: u32,
        n: usize,
        zones: Option<&CtyTable>,
    ) -> Vec<ExchangeView> {
        let c = self.resolve(channel);
        let (list, current) = match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(_)) => self
                .auto_channels
                .get(&c)
                .map(|a| (a.previous_old(n), a.view_old())),
            _ => self
                .channels
                .get(&c)
                .map(|m| (m.previous(n, zones), m.view(zones))),
        }
        .unwrap_or_default();
        if self.logged_mark(Some(c)).is_none() {
            return list;
        }
        self.with_logged(Some(c), list, current, n)
    }
}

/// The card of one channel in the list of the cards per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelCard {
    /// The decoder channel.
    pub channel: u32,
    /// Its frequency (Hz).
    pub hz: f64,
    /// The two areas of its card.
    pub areas: Areas,
    /// Stream time of its newest exchange, `None` before one was heard.
    pub t_last: Option<f64>,
    /// How long ago (stream seconds) the channel closed, `None` while it is open: the card of a closed channel is drawn dimmed with
    /// its age (RU-5).
    pub closed_for: Option<f64>,
}

/// What one line of the list of channels says besides the frequency: both stations with what they sent (RU-18: the run station's
/// exchange is what an S&P operator needs, the caller's what a runner needs).
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelRow {
    /// The run station: `DL1ABC 15` (callsign and field, the report when the format has no field), a dash when nobody runs.
    pub run: String,
    /// The caller: the same.
    pub caller: String,
    /// A zone of either station does not fit its sender.
    pub warn: bool,
    /// The run station's zone does not fit (the sign stands after the run station's field, RU5-9).
    pub run_warn: bool,
    /// The caller's zone does not fit (the sign stands after the caller's field).
    pub caller_warn: bool,
}

impl ChannelCard {
    /// The text of the line of this card for the exchange `format` (a cut number is written as in the card).
    pub fn row(&self, format: &ExchangeFormat) -> ChannelRow {
        let part = |a: &Area| {
            let mut s = a.call.clone().unwrap_or_else(|| "–".to_string());
            if let Some(v) = &a.exchange {
                let what = match &v.field {
                    Some(f) => {
                        let mut w = crate::exchtracker::display_field(f, format);
                        // the second field of a two-field exchange follows the first (T52.9)
                        if let Some(f2) = &v.field2 {
                            w.push(' ');
                            w.push_str(f2);
                        }
                        Some(w)
                    }
                    None => v.report.clone(),
                };
                if let Some(w) = what {
                    s.push(' ');
                    s.push_str(&w);
                }
            }
            s
        };
        let bad = |a: &Area| {
            a.exchange
                .as_ref()
                .is_some_and(|v| v.zone_ok == Some(false))
        };
        ChannelRow {
            run: part(&self.areas.run),
            caller: part(&self.areas.caller),
            warn: bad(&self.areas.run) || bad(&self.areas.caller),
            run_warn: bad(&self.areas.run),
            caller_warn: bad(&self.areas.caller),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    fn feed(m: &mut QsoModel, t0: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, t) in toks.into_iter().enumerate() {
            m.push(0, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
        }
        m.tick(t0 + 10.0);
    }

    #[test]
    fn a_bank_keeps_the_stamp_of_the_letters_for_every_contact() {
        let mut bank = QsoBank::new(ExchangeFormat::RstSerial, "SP9ABC");
        assert_eq!(bank.main.tracker.stamp(), Some(Stamp::AfterEnd));
        bank.set_stamp(Some(Stamp::Start));
        assert_eq!(bank.main.tracker.stamp(), Some(Stamp::Start));
        // the model of the next contact is made from this one
        assert_eq!(bank.main.fresh().tracker.stamp(), Some(Stamp::Start));
        bank.set_stamp(None);
        assert_eq!(bank.main.tracker.stamp(), None);
    }

    #[test]
    fn the_model_collects_the_exchange_and_fresh_forgets_it_but_not_the_operator() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "sp9xyz");
        assert_eq!(m.own_call(), Some("SP9XYZ"));
        assert!(m.view(None).is_none());
        feed(&mut m, 1.0, "S52AB 5NN 15 15 ");
        m.set_call("S52AB");
        let v = m.view(None).unwrap();
        assert_eq!(v.report.as_deref(), Some("5NN"));
        assert_eq!(v.field.as_deref(), Some("15"));
        let f = m.fresh();
        assert!(f.view(None).is_none() && f.previous(5, None).is_empty());
        assert_eq!(f.own_call(), Some("SP9XYZ"));
        assert_eq!(f.format(), &ExchangeFormat::RstZone);
    }

    #[test]
    fn roles_run_caller_own_and_unknown_come_with_their_evidence() {
        use crate::roles::Evidence;
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        m.set_call("DL1ABC");
        feed(&mut m, 6.0, "S52AB ");
        feed(&mut m, 8.0, "S52AB 5NN 15 ");
        m.set_call("S52AB");
        let v = m.view(None).unwrap();
        assert_eq!((v.role, v.evidence), (Role::Run, Evidence::RunCq), "{v:?}");
        assert_eq!(m.role_of("SP9XYZ", 9.0), Role::Own);
        assert_eq!(m.role_of("DL1ABC", 9.0), Role::Run);
        assert_eq!(m.role_of("S52AB", 9.0), Role::Unknown);
        // no sender: unknown and `?`
        let mut n = QsoModel::new(ExchangeFormat::RstZone, "");
        feed(&mut n, 1.0, "5NN 15 15 ");
        let v = n.view(None).unwrap();
        assert_eq!((v.role, v.evidence), (Role::Unknown, Evidence::None));
        assert!(!v.call_is_sender);
    }

    /// D-5, UX38c-1: the swap holds through the QSO on the card: a `TU` does not end it; the first transmission of the next QSO
    /// (here the exchange after the `TU`) does, and the swap works again on the next QSO.
    #[test]
    fn the_swap_holds_through_the_tu_and_the_first_transmission_of_the_next_qso_ends_it() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DL1ABC 5NN 15 ");
        assert!(m.can_swap(), "a current exchange: the swap can be made");
        m.swap_roles();
        assert!(m.roles_swapped());
        feed(&mut m, 20.0, "DL1ABC 5NN 15 ");
        assert!(
            m.roles_swapped(),
            "the same QSO: the next transmission keeps the roles"
        );
        feed(&mut m, 30.0, "S52AB 5NN 14 ");
        assert!(
            m.roles_swapped(),
            "the second station of the QSO keeps the roles too"
        );
        feed(&mut m, 40.0, "TU ");
        assert!(
            m.roles_swapped(),
            "a TU does not end the swap: the QSO is still on the card"
        );
        feed(&mut m, 50.0, "OK1ABC 5NN 14 ");
        assert!(
            !m.roles_swapped(),
            "the first exchange of the next QSO: the rules again"
        );
        m.swap_roles();
        assert!(m.roles_swapped(), "the next QSO can be swapped");
        feed(&mut m, 60.0, "CQ TEST DL2XYZ TEST ");
        assert!(
            !m.roles_swapped(),
            "a new CQ starts the next QSO and ends the swap"
        );
    }

    /// UX38c-1: a new `CQ` is the first transmission of the next QSO: the swap ends with it, even before any exchange.
    #[test]
    fn a_new_cq_ends_the_swap_at_once() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DL1ABC 5NN 15 TU ");
        m.swap_roles();
        assert!(
            m.roles_swapped(),
            "X after the TU works on the QSO on the card"
        );
        feed(&mut m, 20.0, "CQ TEST DL2XYZ TEST ");
        assert!(
            !m.roles_swapped(),
            "the CQ of the next QSO: the rules again"
        );
    }

    /// UX38c-1: an exchange finished inside a swap keeps the swapped roles in the list under the card ("Poprzednie"): its caller is
    /// the run station. The list after the next QSO starts is not swapped.
    #[test]
    fn the_list_under_the_card_keeps_the_swapped_roles_of_its_exchanges() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "OK1ABC 5NN 14 ");
        m.swap_roles();
        feed(&mut m, 20.0, "S52AB 5NN 15 ");
        let before = m.previous(5, None);
        assert!(
            before.iter().any(|v| v.call.as_deref() == Some("DL1ABC")),
            "the exchange finished in the swap is listed with the run station as its caller: {before:?}"
        );
        feed(&mut m, 40.0, "CQ TEST DL2XYZ TEST ");
        feed(&mut m, 50.0, "DL2XYZ 5NN 12 ");
        let after = m.previous(5, None);
        assert!(
            after
                .iter()
                .filter(|v| v.t_start > 30.0)
                .all(|v| v.call.as_deref() != Some("DL1ABC")),
            "an exchange of the next QSO is not swapped: {after:?}"
        );
    }

    /// CR38b-4 (D-5, UX38c-1): a swap made after a TU does not pass into the next QSO: the first exchange after the TU ends it.
    #[test]
    fn a_swap_made_after_a_tu_in_its_exchange_ends_with_that_exchange() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DL1ABC 5NN 14 TU ");
        assert!(m.can_swap(), "the exchange of the QSO is still on the card");
        m.swap_roles();
        assert!(m.roles_swapped(), "the swap works in its exchange");
        feed(&mut m, 20.0, "S52AB 5NN 14 ");
        assert!(
            !m.roles_swapped(),
            "a swap made after a TU does not pass into the next QSO: the next exchange starts from the rules"
        );
    }

    /// UX38c-1 (CR38c-6): a swap made after a TU, then the exchange of another station (the first transmission of the next QSO), is
    /// not carried over: the rules answer for that station.
    #[test]
    fn a_swap_after_a_tu_is_not_kept_for_the_exchange_of_another_station() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DE OK1ABC 5NN 14 TU ");
        m.swap_roles();
        assert!(
            m.roles_swapped(),
            "the swap works on the exchange of the QSO that ended"
        );
        feed(&mut m, 20.0, "DE S52AB 5NN 14 ");
        assert!(
            !m.roles_swapped(),
            "the exchange of another station after the TU is the next QSO"
        );
    }

    /// UX38-6, UX38-10: the swap state of the card says whether the roles are swapped and whether a swap can do anything: only with a
    /// current exchange; the second swap takes it back, and the next QSO starts unswapped (D-5).
    #[test]
    fn the_swap_state_tells_the_card_whether_a_swap_is_on_and_whether_it_can_be_made() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        assert_eq!(
            m.swap_state(),
            SwapState::default(),
            "nothing heard: no swap"
        );
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        assert!(
            !m.swap_state().swappable,
            "a CQ without an exchange is not swappable"
        );
        feed(&mut m, 6.0, "S52AB 5NN 15 ");
        assert!(m.swap_state().swappable, "a current exchange is swappable");
        m.swap_roles();
        assert_eq!(
            m.swap_state(),
            SwapState {
                swapped: true,
                swappable: true
            }
        );
        m.swap_roles();
        assert_eq!(
            m.swap_state(),
            SwapState {
                swapped: false,
                swappable: true
            }
        );
        m.swap_roles();
        m.forget_station();
        assert!(
            !m.swap_state().swapped,
            "forgetting the station takes the swap back"
        );

        // the bank: the card drawn decides, with the cards per channel the channel's own state
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        assert_eq!(b.swap_state(None), SwapState::default());
        b.set_per_channel(true);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST ");
        feed_bank(&mut b, 0, 6.0, "S52AB 5NN 15 ");
        let drawn = b.swap_state(None);
        assert!(drawn.swappable && !drawn.swapped);
        b.swap_roles(None);
        assert!(
            b.swap_state(None).swapped,
            "the swap went to the drawn card"
        );
        assert_eq!(b.swap_state(Some(0)), b.swap_state(None));
        assert_eq!(
            b.swap_state(Some(9)),
            b.swap_state(None),
            "a channel without a card shows the drawn card, as swap_roles does"
        );
    }

    /// Feeds `text` to the bank on `channel` the way [`feed`] feeds one model.
    fn feed_bank(b: &mut QsoBank, channel: u32, t0: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, t) in toks.into_iter().enumerate() {
            b.push(channel, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
        }
        b.tick(t0 + 10.0);
    }

    /// T67.46d: with the caller before the operator goes what the station sent to that caller; it stands on the list of the contacts before.
    #[test]
    fn the_operators_contact_begins_without_the_number_of_the_one_before() {
        let mut m = QsoModel::new(ExchangeFormat::RstSerial, "SP9ABC");
        for (t, text) in [
            (1.0, "CQ TEST DL1ABC DL1ABC TEST "),
            (12.0, "OK1XYZ "),
            (23.0, "OK1XYZ 5NN 427 "),
            (34.0, "5NN 073 "),
            (45.0, "TU DL1ABC TEST "),
        ] {
            feed(&mut m, t, text);
        }
        let run = |m: &QsoModel| {
            let a = m.areas(None);
            let field = a.run.exchange.and_then(|x| x.field);
            (a.run.call, field, a.caller.call)
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(run(&m), (some("DL1ABC"), some("427"), some("OK1XYZ")));
        feed(&mut m, 60.0, "SP9ABC ");
        assert_eq!(run(&m), (some("DL1ABC"), None, some("SP9ABC")));
        let before = m.previous(5, None);
        assert!(before.iter().any(|v| v.field.as_deref() == Some("427")));
        // his own number stays, also when his callsign comes once more
        feed(&mut m, 71.0, "5NN 428 ");
        feed(&mut m, 82.0, "SP9ABC ");
        assert_eq!(run(&m), (some("DL1ABC"), some("428"), some("SP9ABC")));
    }

    /// T67.46a: the operator answers a CQ. The row of the caller is his from his callsign on, whether his own signal is heard or not, and his exchange is not
    /// that of an unknown station.
    #[test]
    fn the_callsign_of_the_operator_begins_a_contact_in_the_row_of_the_caller() {
        for (hears_me, channel, report, gap) in [
            (true, false, "R 5NN 27 "),
            (true, true, "R 5NN 27 "),
            (true, true, "5NN 27 "),
            (false, false, ""),
            (false, true, ""),
        ]
        .into_iter()
        .flat_map(|(me, channel, report)| [0.8, 3.5].map(|gap| (me, channel, report, gap)))
        {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
            b.set_per_channel(channel);
            let mut t = 1.0;
            let mut say = |b: &mut QsoBank, text: &str| {
                for tok in encode(text.trim_end()).unwrap().into_iter().chain([SPACE]) {
                    b.push(0, &DecodedChar::new(tok, t, 0.9));
                    t += 0.05;
                }
                b.tick(t);
                t += gap;
                let a = match channel {
                    false => b.areas(None),
                    true => b.channel_cards(None).remove(0).areas,
                };
                let field = |a: &Area| a.exchange.as_ref().and_then(|x| x.field.clone());
                let (run, caller) = (field(&a.run), field(&a.caller));
                let texts = [a.run.call, run, a.caller.call, caller, a.caller.to];
                texts.map(Option::unwrap_or_default).join(" ")
            };
            for text in ["CQ TEST DL1ABC DL1ABC TEST ", "OK1XYZ ", "OK1XYZ 5NN 427 "] {
                say(&mut b, text);
            }
            assert_eq!(say(&mut b, "5NN 73 "), "DL1ABC 427 OK1XYZ 73 ");
            assert_eq!(say(&mut b, "TU DL1ABC TEST "), "DL1ABC 427 OK1XYZ 73 ");
            let what = format!("{hears_me} {channel} {report} {gap}");
            if hears_me {
                // (T67.46d: the number that OK1XYZ got goes with OK1XYZ)
                assert_eq!(say(&mut b, "SP9XYZ "), "DL1ABC  SP9XYZ  ", "{what}");
            }
            assert_eq!(
                say(&mut b, "SP9XYZ 5NN 428 "),
                "DL1ABC 428 SP9XYZ  ",
                "{what}"
            );
            if hears_me {
                assert_eq!(say(&mut b, report), "DL1ABC 428 SP9XYZ  ", "{what}");
            }
            assert_eq!(say(&mut b, "TU DL1ABC TEST "), "DL1ABC 428 SP9XYZ  ");
            // the next caller, as ever
            say(&mut b, "K1ABC ");
            assert_eq!(say(&mut b, "K1ABC 5NN 429 "), "DL1ABC 429 K1ABC  ");
            assert_eq!(say(&mut b, "5NN 300 "), "DL1ABC 429 K1ABC 300 ");
        }
        // the first contact: nobody stood there, and his exchange is no `?`
        let mut m = QsoModel::new(ExchangeFormat::RstSerial, "SP9XYZ/P");
        let mut t = 1.0;
        for (text, caller) in [
            ("CQ TEST DL1ABC DL1ABC TEST ", None),
            ("SP9XYZ ", None),
            ("SP9XYZ 5NN 428 ", None),
            ("5NN 27 ", Some("SP9XYZ/P")),
            ("TU DL1ABC TEST ", Some("SP9XYZ/P")),
        ] {
            for tok in encode(text.trim_end()).unwrap().into_iter().chain([SPACE]) {
                m.push(0, &DecodedChar::new(tok, t, 0.9));
                t += 0.05;
            }
            m.tick(t);
            t += 0.8;
            let a = m.areas(None).caller;
            assert_eq!(
                (a.call.as_deref(), a.exchange, a.to),
                (caller, None, None),
                "{text}"
            );
        }
        // the channel closes: the card stays as it is until another station is on it
        m.end_channel(0);
        assert_eq!(m.areas(None).caller.call.as_deref(), Some("SP9XYZ/P"));
        assert!(m.areas(None).caller.exchange.is_none());
        feed(&mut m, 60.0, "CQ TEST S52AB TEST ");
        feed(&mut m, 75.0, "5NN 15 ");
        assert_ne!(m.areas(None).caller.call.as_deref(), Some("SP9XYZ/P"));
        // the operator runs: his callsign is that of the run station, and a similar one is another station
        for (first, then, run, caller) in [
            (
                "CQ TEST SP9XYZ SP9XYZ TEST ",
                "TU SP9XYZ TEST ",
                "SP9XYZ",
                None,
            ),
            ("CQ TEST DL1ABC DL1ABC TEST ", "SP9XYA ", "DL1ABC", None),
        ] {
            let mut m = QsoModel::new(ExchangeFormat::RstSerial, "SP9XYZ");
            feed(&mut m, 1.0, first);
            feed(&mut m, 5.0, then);
            let a = m.areas(None);
            assert_eq!((a.run.call.as_deref(), a.caller.call), (Some(run), caller));
        }
    }

    #[test]
    fn the_hidden_flag_names_the_engine_and_anything_else_is_the_old_card() {
        assert_eq!(CardEngine::from_flag("b"), CardEngine::Automaton);
        assert_eq!(CardEngine::from_flag(" Automaton "), CardEngine::Automaton);
        assert_eq!(CardEngine::from_flag("s"), CardEngine::Shadow);
        assert_eq!(CardEngine::from_flag("shadow"), CardEngine::Shadow);
        for other in ["", "a", "legacy", "x"] {
            assert_eq!(CardEngine::from_flag(other), CardEngine::Legacy, "{other}");
        }
        assert_eq!(CardEngine::default(), CardEngine::Legacy);
    }

    #[test]
    fn the_shadow_shows_the_old_card_and_the_automaton_runs_beside_it() {
        // T38.20 B2: the old card is shown on `Shadow` and `Legacy` alike; the automaton is shown on `Automaton` and read beside
        // on `Shadow`; both are fed the same words
        let mut legacy = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        let mut shadow = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        shadow.set_engine(CardEngine::Shadow);
        let mut auto = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        auto.set_engine(CardEngine::Automaton);
        for b in [&mut legacy, &mut shadow, &mut auto] {
            feed_bank(b, 0, 1.0, "CQ DL1ABC ");
            feed_bank(b, 0, 3.0, "DL1ABC 5NN 14 ");
        }
        assert_eq!(legacy.areas(None), shadow.areas(None));
        assert_eq!(legacy.view(None), shadow.view(None));
        assert!(shadow.automaton().is_some());
        assert_eq!(shadow.shadow_areas(), Some(auto.areas(None)));
        assert_eq!(
            shadow.shadow_state().map(|s| s.qso_id),
            Some(auto.automaton().unwrap().qso_id())
        );
        assert_eq!(
            auto.areas(None).run.call.as_deref(),
            legacy.areas(None).run.call.as_deref()
        );
        assert_eq!(auto.view(None).is_some(), legacy.view(None).is_some());
        assert_eq!(legacy.engine(), CardEngine::Legacy);
        assert!(legacy.automaton().is_none());
        assert!(legacy.shadow_state().is_none());
    }

    fn tone(call: &str) -> Option<ToneCall> {
        Some(ToneCall {
            text: call.into(),
            signed: true,
            uncertain: false,
        })
    }

    /// The callsign at the one signal of the bank.
    fn tell(b: &mut QsoBank, call: Option<ToneCall>) {
        let calls = call.map(|c| (0, AtTone::Now(c)));
        b.set_tone_calls(calls.into_iter().collect(), true);
    }

    #[test]
    fn the_run_station_without_a_name_has_that_of_the_label_at_the_tone() {
        for engine in [CardEngine::Legacy, CardEngine::Automaton] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
            b.set_engine(engine);
            b.set_collect_channels(true);
            b.open_channel(0, 640.0);
            // an empty card stays empty
            tell(&mut b, tone("OH2QTH"));
            assert_eq!(b.areas(None), Areas::default(), "{engine:?}");
            // the station that called CQ, with its callsign not read, answers the operator
            feed_bank(&mut b, 0, 1.0, "CQ TEST ");
            feed_bank(&mut b, 0, 3.4, "SP9XYZ ");
            feed_bank(&mut b, 0, 5.0, "SP9XYZ 5NN 14 ");
            b.forget_tone_calls();
            let unknown = b.areas(None);
            assert_eq!(unknown.run.call.as_deref(), Some("?"), "{engine:?}");
            // the operator is not the run station
            tell(&mut b, tone("SP9XYZ"));
            assert_eq!(b.areas(None), unknown, "{engine:?}");
            tell(&mut b, tone("OH2QTH"));
            let named = b.areas(None);
            assert_eq!(named.run.call.as_deref(), Some("OH2QTH"), "{engine:?}");
            assert_eq!(named.run.exchange, unknown.run.exchange);
            assert_eq!(named.caller, unknown.caller);
            // the end of the channel does not take the name away, a new exchange has none
            tell(&mut b, None);
            assert_eq!(b.areas(None), named, "{engine:?}");
            let mut again = b.clone();
            again.forget_tone_calls();
            assert_eq!(again.areas(None), unknown, "{engine:?}");
            // the operator exchanged the roles: the card is his until the next QSO starts on it
            let mut swapped = b.clone();
            swapped.swap_roles(None);
            assert!(swapped.roles_swapped());
            let theirs = swapped.areas(None);
            assert_ne!(theirs.run.call.as_deref(), Some("OH2QTH"), "{engine:?}");
            // the card knows better who it is
            feed_bank(&mut b, 0, 9.0, "TU CQ TEST K1QRZ K1QRZ ");
            assert_eq!(b.areas(None).run.call.as_deref(), Some("K1QRZ"));
        }
        // a caller that nobody answered yet is read after the exchange of the run station: it is not that station; one that was there before is
        let mut c = QsoBank::new(ExchangeFormat::RstZone, "");
        c.set_collect_channels(true);
        c.open_channel(0, 640.0);
        feed_bank(&mut c, 0, 1.0, "DL1AA 5NN 15 ");
        c.set_call_for("DL1AA", 0);
        let read = |text: &str| {
            Some(ToneCall {
                text: text.into(),
                signed: false,
                uncertain: false,
            })
        };
        let mut later = c.clone();
        feed_bank(&mut later, 0, 6.0, "K1BB K1BB ");
        tell(&mut later, read("K1BB"));
        assert_eq!(later.areas(None).run.call.as_deref(), Some("?"));
        let mut before = c.fresh();
        tell(&mut before, read("OH2QTH"));
        before.open_channel(0, 640.0);
        feed_bank(&mut before, 0, 20.0, "DL1AA 5NN 15 ");
        before.set_call_for("DL1AA", 0);
        assert_eq!(before.areas(None).run.call.as_deref(), Some("OH2QTH"));
        // the callsign that was called is the caller, not the run station
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
        b.set_collect_channels(true);
        b.open_channel(0, 640.0);
        feed_bank(&mut b, 0, 1.0, "OK1ABC 5NN 15 ");
        b.set_call_for("OK1ABC", 0);
        for (call, run) in [("OK1ABC", "?"), ("OH2QTH", "OH2QTH")] {
            tell(&mut b, tone(call));
            let a = b.areas(None);
            assert_eq!(a.run.call.as_deref(), Some(run), "{a:?}");
            assert_eq!(a.caller.call.as_deref(), Some("OK1ABC"), "{a:?}");
        }
    }

    #[test]
    fn with_many_signals_each_card_has_the_callsign_at_its_own_tone() {
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
        b.set_per_channel(true);
        for (c, hz) in [(0, 640.0), (1, 900.0)] {
            b.open_channel(c, hz);
            feed_bank(&mut b, c, 1.0, "CQ TEST ");
            feed_bank(&mut b, c, 5.0, "SP9XYZ 5NN 14 ");
        }
        let runs = |b: &QsoBank| -> Vec<Option<String>> {
            b.channel_cards(None)
                .into_iter()
                .map(|c| c.areas.run.call)
                .collect()
        };
        let some = |c: [&str; 2]| c.map(|x| Some(x.to_string())).to_vec();
        assert_eq!(runs(&b), some(["?", "?"]));
        let (one_card, labels) = (b.areas(None), |b: &QsoBank| {
            let cards = b.channel_cards(None);
            cards
                .iter()
                .map(|c| b.card_label(c.channel, &c.areas, None))
                .collect::<Vec<_>>()
        });
        let before = labels(&b);
        // the Radar doubts it, and no card has it
        let doubted = ToneCall {
            uncertain: true,
            ..tone("OH2QTH").unwrap()
        };
        b.set_tone_calls(vec![(1, AtTone::Now(doubted.clone()))], false);
        assert_eq!(runs(&b), some(["?", "?"]));
        // the card of the channel that ended before has read it: the label is sure of it, and so is the card
        let mut sure = b.clone();
        sure.open_channel(7, 1200.0);
        feed_bank(&mut sure, 7, 8.0, "CQ TEST OH2QTH OH2QTH ");
        sure.set_tone_calls(vec![(1, AtTone::Now(doubted))], false);
        assert_eq!(runs(&sure)[1].as_deref(), Some("OH2QTH"));
        // what was cleared and taken back has its names again, also when nothing is told any more
        let mut undone = b.clone();
        undone.set_tone_calls(vec![(1, AtTone::Now(tone("OH2QTH").unwrap()))], false);
        let old = undone.clone();
        let mut undone = undone.fresh();
        undone.set_tone_calls(Vec::new(), false);
        undone.take_back(old);
        undone.set_tone_calls(Vec::new(), false);
        assert_eq!(runs(&undone), some(["?", "OH2QTH"]));
        b.set_tone_calls(vec![(1, AtTone::Now(tone("OH2QTH").unwrap()))], false);
        assert_eq!(runs(&b), some(["?", "OH2QTH"]));
        // a name from a label is no reading of the card: it does not make a label sure
        let heard = b.cards_as_heard(None);
        assert_eq!(heard.len(), 3);
        assert!(heard.iter().all(|a| a.run.call.as_deref() == Some("?")));
        assert_eq!(b.areas(None), one_card, "the one card is of any channel");
        assert_eq!(
            labels(&b),
            before,
            "the labels do not come from the cards that took theirs"
        );
        // the operator swapped the roles on that card
        let mut swapped = b.clone();
        swapped.swap_roles(Some(1));
        assert!(swapped.swap_state(Some(1)).swapped);
        assert!(!runs(&swapped).contains(&Some("OH2QTH".to_string())));
        // the channel ends, and the next one takes its card over with the name
        b.end_channel(1);
        b.set_tone_calls(Vec::new(), false);
        assert_eq!(runs(&b), some(["?", "OH2QTH"]));
        b.open_channel(2, 900.0);
        // the Radar knows the station before its first letter there, but not yet that it signed
        let again = ToneCall {
            signed: false,
            ..tone("OH2QTH").unwrap()
        };
        b.set_tone_calls(vec![(2, AtTone::Now(again))], false);
        feed_bank(&mut b, 2, 16.0, "TU ");
        assert_eq!(runs(&b), some(["?", "OH2QTH"]));
        b.forget_tone_calls();
        assert_eq!(runs(&b), some(["?", "?"]));
    }

    /// The bank hears a first reading, a word and a space after each.
    fn hear(b: &mut QsoBank, channel: u32, t0: f64, text: &str) -> Vec<DecodedChar> {
        let mut tokens = encode(text.trim_end()).unwrap();
        tokens.push(SPACE);
        let time = |(i, token)| DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
        let chars: Vec<DecodedChar> = tokens.into_iter().enumerate().map(time).collect();
        chars.iter().for_each(|ch| b.hear(channel, ch, true));
        chars
    }

    /// The Radar doubts the callsign at the tone of channel 1, which it knows since `from_s`.
    fn doubted(call: &str, from_s: f64) -> Vec<(u32, AtTone)> {
        let mut told = None;
        let doubted = ToneCall {
            uncertain: true,
            ..tone(call).unwrap()
        };
        ToldCall::tell(&mut told, Some(doubted), from_s);
        vec![(1, AtTone::SoFar { row: Some(4), told })]
    }

    #[test]
    fn with_a_second_opinion_a_card_makes_a_callsign_at_the_tone_sure_by_the_final_text() {
        let told = |call: &str| doubted(call, 2.0);
        let run = |b: &QsoBank| b.channel_cards(None)[0].areas.run.call.clone();
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        b.open_channel(7, 1200.0);
        for (t0, text) in [(1.0, "CQ TEST "), (5.0, "SP9XYZ 5NN 14 ")] {
            let text = hear(&mut b, 1, t0, text);
            b.final_text(1, t0 + 3.0, &text, &[]);
            b.tick(t0 + 3.5);
        }
        b.set_tone_calls(told("OH2QTH"), false);
        assert_eq!(run(&b).as_deref(), Some("?"));
        // another card has it, by the first reading only: sure for the moment, and no longer when the final text says something else
        let first = hear(&mut b, 7, 9.0, "CQ TEST OH2QTH OH2QTH ");
        b.tick(12.0);
        b.set_tone_calls(told("OH2QTH"), false);
        assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
        let mut other = b.clone();
        let own = |call: &str| {
            let tokens = encode(&format!("CQ TEST {call} {call}")).unwrap();
            let own = first.iter().zip(tokens);
            own.map(|(ch, token)| DecodedChar {
                token,
                ..ch.clone()
            })
            .collect::<Vec<_>>()
        };
        other.final_text(7, 12.0, &own("OH5QTH"), &[]);
        other.set_tone_calls(told("OH2QTH"), false);
        let mut closed = other.clone();
        other.tick(12.5);
        other.set_tone_calls(told("OH2QTH"), false);
        assert_eq!(run(&other).as_deref(), Some("?"));
        // the same when both channels end before the card has read it
        closed.end_channel(7);
        closed.end_channel(1);
        closed.set_tone_calls(Vec::new(), false);
        assert_eq!(run(&closed).as_deref(), Some("?"));
        // the final text has it too: it stays sure, also when that card goes on to others and the first reading of the tone has another one for a while
        b.final_text(7, 12.0, &own("OH2QTH"), &[]);
        b.tick(12.5);
        b.set_tone_calls(told("OH2QTH"), false);
        b.forget_channel(7);
        b.main = Reread::new(b.main.fresh());
        b.set_tone_calls(told("SP9QTH"), false);
        assert_eq!(run(&b).as_deref(), Some("?"));
        b.set_tone_calls(told("OH2QTH"), false);
        assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
        b.end_channel(1);
        b.set_tone_calls(Vec::new(), false);
        assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
    }

    #[test]
    fn a_card_makes_a_callsign_sure_that_was_there_before_the_text_that_waits() {
        for (from_s, sure) in [(2.0, true), (21.0, false)] {
            let run = |b: &QsoBank| b.channel_cards(None)[0].areas.run.call.clone();
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
            b.set_per_channel(true);
            b.open_channel(1, 640.0);
            b.open_channel(7, 1200.0);
            for (channel, t0, text) in [
                (1, 1.0, "CQ TEST "),
                (1, 5.0, "SP9XYZ 5NN 14 "),
                (7, 9.0, "CQ TEST OH2QTH OH2QTH "),
            ] {
                let text = hear(&mut b, channel, t0, text);
                b.final_text(channel, t0 + 3.0, &text, &[]);
                b.tick(t0 + 3.5);
            }
            // the other card has the callsign now, but only up to here by the final text
            hear(&mut b, 7, 20.0, "TU ");
            b.tick(21.5);
            b.set_tone_calls(doubted("OH2QTH", from_s), false);
            assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
            // it goes on to others
            b.forget_channel(7);
            b.main = Reread::new(b.main.fresh());
            b.set_tone_calls(doubted("OH2QTH", from_s), false);
            let want = if sure { "OH2QTH" } else { "?" };
            assert_eq!(run(&b).as_deref(), Some(want), "known since {from_s}");
        }
    }

    /// The final text of a transmission that [`hear`] gave as `raw`, with as many letters, judged half a second after its end; the clock goes on.
    fn judge(b: &mut QsoBank, channel: u32, raw: &[DecodedChar], text: &str) {
        let mut tokens = encode(text.trim_end()).unwrap();
        tokens.push(SPACE);
        assert_eq!(tokens.len(), raw.len(), "{text}");
        let of = |(token, ch): (u8, &DecodedChar)| DecodedChar::new(token, ch.time_s, 1.0);
        let chars: Vec<DecodedChar> = tokens.into_iter().zip(raw).map(of).collect();
        let end = raw[raw.len() - 1].time_s;
        b.final_text(channel, end + 0.5, &chars, &[]);
        b.tick(end + 1.0);
    }

    /// What was put on the card of channel 1: the value and what was shown before, of the four values of each area.
    fn puts(b: &QsoBank) -> Vec<(usize, usize, String, String)> {
        let areas = b.channel_cards(None).remove(0).areas;
        let marks = b.put_on(Some(1), &areas);
        assert_eq!(marks, b.put_on(None, &b.areas(None)), "the one card");
        let of = |(a, marks): (usize, AreaPut)| {
            let marks = marks.into_iter().enumerate();
            marks.filter_map(move |(i, p)| {
                let p = p?;
                Some((a, i, p.value, p.shown.unwrap_or_default()))
            })
        };
        marks.into_iter().enumerate().flat_map(of).collect()
    }

    #[test]
    fn the_card_knows_what_it_showed_in_the_place_of_a_value_of_the_final_text() {
        let mark = |area: usize, what: usize, value: &str, shown: &str| {
            (area, what, value.to_string(), shown.to_string())
        };
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9QSO");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        let waits = |b: &QsoBank| b.unjudged(Some(1), &b.channel_cards(None)[0].areas);
        let raw = hear(&mut b, 1, 1.0, "CQ TEST DL1ABK DL1ABK TEST");
        b.tick(4.0);
        assert_eq!(waits(&b), [[true, false, false, false], [false; 4]]);
        assert_eq!(b.unjudged(None, &b.areas(None)), waits(&b), "the one card");
        assert!(puts(&b).is_empty(), "the first reading");
        judge(&mut b, 1, &raw, "CQ TEST DL1ABC DL1ABC TEST");
        assert_eq!(waits(&b), Unjudged::default());
        assert_eq!(puts(&b), [mark(0, 0, "DL1ABC", "DL1ABK")]);
        // the run station answers a caller: its exchange has the number
        let raw = hear(&mut b, 1, 8.0, "P4XYM 5NN 15");
        b.tick(10.0);
        let new = [[false, true, true, false], [true, false, false, false]];
        assert_eq!(waits(&b), new, "the run station was judged before");
        judge(&mut b, 1, &raw, "G4XYZ 5NN 16");
        let run = mark(0, 0, "DL1ABC", "DL1ABK");
        let caller = mark(1, 0, "G4XYZ", "P4XYM");
        let want = [run.clone(), mark(0, 2, "16", "15"), caller.clone()];
        assert_eq!(puts(&b), want);
        // a letter that says nothing changes nothing, whether it is judged or not
        let raw = hear(&mut b, 1, 12.0, "E");
        assert_eq!(waits(&b), Unjudged::default());
        assert_eq!(puts(&b), want);
        judge(&mut b, 1, &raw, "T");
        assert_eq!(puts(&b), want);
        // the swap of the operator takes the marks along
        b.swap_roles(None);
        b.main.swap_roles();
        let marks = puts(&b);
        assert!(marks.contains(&mark(1, 0, "DL1ABC", "DL1ABK")), "{marks:?}");
        assert!(marks.contains(&mark(0, 0, "G4XYZ", "P4XYM")), "{marks:?}");
        b.swap_roles(None);
        b.main.swap_roles();
        // the next contact: the run station has no mark any more, the caller as long as it is on the card
        let raw = hear(&mut b, 1, 14.0, "TU DL1ABC TEST");
        judge(&mut b, 1, &raw, "TU DL1ABC TEST");
        hear(&mut b, 1, 20.0, "CQ TEST DL1ABC DL1ABC TEST");
        let left = puts(&b);
        assert!(left.iter().all(|m| *m != run), "{left:?}");
        let there = b.channel_cards(None)[0].areas.caller.call.is_some();
        assert_eq!(left.contains(&caller), there, "{left:?}");
        let raw = hear(&mut b, 1, 26.0, "OK1ABC 5NN 17");
        judge(&mut b, 1, &raw, "OK1ABC 5NN 17");
        assert!(puts(&b).is_empty(), "{:?}", puts(&b));
        // the swap of the operator does not bring it back
        b.swap_roles(None);
        b.main.swap_roles();
        assert!(puts(&b).is_empty(), "{:?}", puts(&b));
    }

    /// The swap of the operator ends with the next contact. When only one of the two readings has that contact, the stations change places on the card with the
    /// final text: that corrects no callsign.
    #[test]
    fn the_end_of_a_swap_is_no_correction() {
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9QSO");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        for (t0, text) in [
            (1.0, "CQ TEST DL1ABC DL1ABC TEST"),
            (8.0, "OK1XYZ 5NN 14"),
            (12.0, "5NN 15"),
        ] {
            let raw = hear(&mut b, 1, t0, text);
            judge(&mut b, 1, &raw, text);
        }
        b.swap_roles(None);
        b.main.swap_roles();
        let calls = |b: &QsoBank| {
            let Areas { run, caller } = b.areas(None);
            [
                run.call.unwrap_or_default(),
                caller.call.unwrap_or_default(),
            ]
        };
        assert_eq!(calls(&b), ["OK1XYZ", "DL1ABC"]);
        assert!(puts(&b).is_empty(), "{:?}", puts(&b));
        // the first reading has the next contact, the final text has it not: the swap goes on
        let mut goes_on = b.clone();
        let raw = hear(&mut goes_on, 1, 16.0, "CQ TEST DL1ABC TEST");
        goes_on.tick(18.0);
        assert!(!goes_on.main.roles_swapped());
        judge(&mut goes_on, 1, &raw, "TU EEEE DL1ABC EEEE");
        assert!(goes_on.main.roles_swapped());
        assert_eq!(calls(&goes_on), ["OK1XYZ", "DL1ABC"]);
        let of_a_call = |b: &QsoBank, area: usize| {
            let mut marks = puts(b).into_iter();
            marks.find(|m| (m.0, m.1) == (area, 0)).map(|m| (m.2, m.3))
        };
        assert_eq!(of_a_call(&goes_on, 1), None, "{:?}", puts(&goes_on));
        // the final text has it, the first reading had no report: the swap ends
        let raw = hear(&mut b, 1, 16.0, "TU");
        judge(&mut b, 1, &raw, "TU");
        let raw = hear(&mut b, 1, 20.0, "P4XYZ DNN 16");
        b.tick(21.5);
        assert!(b.main.roles_swapped());
        judge(&mut b, 1, &raw, "G4XYZ 5NN 16");
        assert!(!b.main.roles_swapped());
        assert_eq!(calls(&b), ["DL1ABC", "G4XYZ"]);
        assert_eq!(of_a_call(&b, 0), None, "{:?}", puts(&b));
        assert!(of_a_call(&b, 1).is_some(), "{:?}", puts(&b));
        // the final text names the two as the operator does: the swap is over, and both callsigns stay where they are
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9QSO");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        let raw = hear(&mut b, 1, 1.0, "CQ TEST DL1ABC TEST OK1XYZ 5NN 14");
        b.tick(5.0);
        b.swap_roles(None);
        b.main.swap_roles();
        assert_eq!(calls(&b), ["OK1XYZ", "DL1ABC"]);
        judge(&mut b, 1, &raw, "CQ TEST OK1XYZ TEST DL1ABC 5NN 14");
        assert!(!b.main.roles_swapped());
        assert_eq!(calls(&b), ["OK1XYZ", "DL1ABC"]);
        assert_eq!(of_a_call(&b, 0), None, "{:?}", puts(&b));
        assert_eq!(of_a_call(&b, 1), None, "{:?}", puts(&b));
    }

    /// Fast stations make no pauses: the same number in the next contact is another one, by the first reading and with the mark of its own.
    #[test]
    fn the_exchanges_of_two_contacts_without_a_pause_are_not_the_same() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9QSO");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        let waits = |b: &QsoBank| b.unjudged(Some(1), &b.channel_cards(None)[0].areas);
        let zone = |b: &QsoBank| {
            let puts = puts(b).into_iter();
            let of_run = puts.filter(|(area, what, ..)| (*area, *what) == (0, 2));
            of_run.map(|m| (m.2, m.3)).next()
        };
        let raw = hear(&mut b, 1, 1.0, "CQ TEST DL1ABC DL1ABC TEST");
        judge(&mut b, 1, &raw, "CQ TEST DL1ABC DL1ABC TEST");
        // the final text changes the zone of the first contact
        let raw = hear(&mut b, 1, 6.0, "OK1ABC 5NN 15");
        judge(&mut b, 1, &raw, "OK1ABC 5NN 14");
        assert_eq!(zone(&b), Some(("14".into(), "15".into())));
        let start = |b: &QsoBank| b.channel_cards(None)[0].areas.run.exchange.clone().unwrap();
        let first = start(&b);
        // the next contact, less than three seconds later, has the same zone, read right at once
        let raw = hear(&mut b, 1, 9.0, "TU DL1ABC TEST");
        b.tick(10.5);
        let next = hear(&mut b, 1, 12.0, "OK2XYZ 5NN 14");
        b.tick(13.5);
        let second = start(&b);
        assert!((first.t_start - second.t_start).abs() < 1e-9 && second.t_first > first.t_last);
        let new = [[false, true, true, false], [true, false, false, false]];
        assert_eq!(waits(&b), new);
        assert_eq!(zone(&b), None);
        judge(&mut b, 1, &raw, "TU DL1ABC TEST");
        judge(&mut b, 1, &next, "OK2XYZ 5NN 14");
        assert_eq!((waits(&b), zone(&b)), (Unjudged::default(), None));
    }

    /// One card for two channels: what the final text of one has said is no first reading, although the other one goes on sending.
    #[test]
    fn a_value_is_judged_with_its_own_channel() {
        for goes_on in [false, true] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9QSO");
            b.open_channel(1, 640.0);
            b.open_channel(2, 900.0);
            if goes_on {
                hear(&mut b, 2, 1.0, "E");
            }
            let raw = hear(&mut b, 1, 2.0, "CQ TEST DL1ABK DL1ABK TEST");
            b.tick(5.0);
            let waits = |b: &QsoBank| b.unjudged(None, &b.areas(None));
            assert_eq!(waits(&b), [[true, false, false, false], [false; 4]]);
            judge(&mut b, 1, &raw, "CQ TEST DL1ABC DL1ABC TEST");
            for i in 0..8 {
                let t = 6.0 + 2.0 * f64::from(i);
                if goes_on {
                    hear(&mut b, 2, t, "E");
                }
                b.tick(t + 1.0);
                assert_eq!(b.areas(None).run.call.as_deref(), Some("DL1ABC"));
                assert_eq!(waits(&b), Unjudged::default(), "{goes_on} {t}");
            }
        }
    }

    #[test]
    fn a_name_that_only_the_radar_has_says_what_the_card_showed_before() {
        // the Radar names the station at the tone of channel 1 since `from_s`
        let said = |call: &str, from_s: f64| {
            let mut told = None;
            ToldCall::tell(&mut told, tone(call), from_s);
            vec![(1, AtTone::SoFar { row: Some(1), told })]
        };
        // the station that calls CQ answers the operator, and its own callsign was not read
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
        b.set_per_channel(true);
        b.open_channel(1, 640.0);
        hear(&mut b, 1, 1.0, "CQ TEST");
        b.tick(2.0);
        b.set_tone_calls(said("OH2QTA", 1.5), false);
        hear(&mut b, 1, 5.0, "SP9XYZ 5NN 14");
        b.tick(6.5);
        b.set_tone_calls(said("OH2QTA", 1.5), false);
        let run = |b: &QsoBank| b.channel_cards(None)[0].areas.run.call.clone();
        let put = |b: &QsoBank| {
            let areas = b.channel_cards(None).remove(0).areas;
            let [run, _] = b.put_on(Some(1), &areas);
            run[0].clone().map(|p| (p.value, p.shown))
        };
        let waits = |b: &QsoBank| b.unjudged(Some(1), &b.channel_cards(None)[0].areas)[0][0];
        assert_eq!(run(&b).as_deref(), Some("OH2QTA"));
        assert_eq!((put(&b), waits(&b)), (None, true), "it came with its text");
        // its text was read again: another one stands there since then
        b.tick(8.5);
        b.set_tone_calls(said("OH2QTH", 1.5), false);
        assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
        let want = Some(("OH2QTH".to_string(), Some("OH2QTA".to_string())));
        assert_eq!((put(&b), waits(&b)), (want.clone(), false));
        b.tick(9.0);
        b.set_tone_calls(said("OH2QTH", 1.5), false);
        assert_eq!(put(&b), want, "until the next contact");
        // one that comes with a new text is of the first reading
        let mut new = b.clone();
        new.tick(10.0);
        new.set_tone_calls(said("OH2QTX", 9.5), false);
        hear(&mut new, 1, 10.5, "SP9XYZ 5NN 15");
        new.tick(12.0);
        new.set_tone_calls(said("OH2QTX", 9.5), false);
        assert_eq!((run(&new).as_deref(), put(&new)), (Some("OH2QTX"), None));
        assert!(waits(&new));
        // the next contact
        hear(&mut b, 1, 9.5, "TU CQ TEST");
        hear(&mut b, 1, 13.0, "SP9XYZ 5NN 16");
        b.tick(14.5);
        b.set_tone_calls(said("OH2QTH", 1.5), false);
        assert_eq!((run(&b).as_deref(), put(&b)), (Some("OH2QTH"), None));
    }

    #[test]
    fn a_row_of_the_radar_that_began_anew_takes_no_name_off_a_card() {
        let said = |row: u64, call: Option<&str>, at_s: f64| {
            let mut told = None;
            ToldCall::tell(&mut told, call.and_then(tone), at_s);
            vec![(
                1,
                AtTone::SoFar {
                    row: Some(row),
                    told,
                },
            )]
        };
        for one in [true, false] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "SP9XYZ");
            b.set_per_channel(!one);
            b.open_channel(1, 640.0);
            feed_bank(&mut b, 1, 1.0, "CQ TEST ");
            feed_bank(&mut b, 1, 5.0, "SP9XYZ 5NN 14 ");
            let run = |b: &QsoBank| match one {
                true => b.areas(None).run.call,
                false => b.channel_cards(None)[0].areas.run.call.clone(),
            };
            b.set_tone_calls(said(1, Some("OH2QTH"), 2.0), one);
            assert_eq!(run(&b).as_deref(), Some("OH2QTH"));
            // the text of the row is read again, and the callsign is not in it any more
            let mut gone = b.clone();
            gone.set_tone_calls(said(1, None, 0.0), one);
            assert_eq!(run(&gone).as_deref(), Some("?"));
            // another row (after a clear, a fine tuning, a long silence) does not know what was sent before, whether the first one was seen to go or not
            for seen in [true, false] {
                let mut b = b.clone();
                if seen {
                    b.set_tone_calls(Vec::new(), one);
                }
                b.set_tone_calls(said(2, None, 0.0), one);
                b.set_tone_calls(said(2, None, 0.0), one);
                assert_eq!(
                    run(&b).as_deref(),
                    Some("OH2QTH"),
                    "one: {one}, seen: {seen}"
                );
                // the exchange that it hears has its own name
                feed_bank(&mut b, 1, 9.0, "SP9XYZ 5NN 15 ");
                b.set_tone_calls(said(2, Some("OH5QTH"), 9.5), one);
                assert_eq!(run(&b).as_deref(), Some("OH5QTH"));
            }
        }
    }

    #[test]
    fn the_card_is_empty_from_the_moment_the_dial_takes_the_station_away() {
        // the UX review: the label at the trace was gone, and the card stood for two seconds more
        for engine in [CardEngine::Legacy, CardEngine::Automaton] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "");
            b.set_engine(engine);
            b.set_collect_channels(true);
            b.open_channel(0, 640.0);
            feed_bank(&mut b, 0, 1.0, "CQ TEST OH2QTH OH2QTH ");
            let shown = b.areas(None);
            assert!(shown.run.call.is_some(), "{engine:?}");
            b.turn_dial(-360.0, Some(640.0), 200.0..=3500.0);
            b.end_channel(0);
            assert_eq!(b.areas(None), Areas::default(), "{engine:?}");
            assert!(b.view(None).is_none(), "{engine:?}");
            // back before another channel was open: the same station, the same card
            b.turn_dial(360.0, Some(640.0), 200.0..=3500.0);
            b.open_channel(1, 640.0);
            assert_eq!(b.areas(None), shown, "{engine:?}");
        }
    }

    #[test]
    fn a_retune_empties_the_automaton_cards_and_the_old_card_keeps_its_station() {
        // CRB2-1: the frequency changed; the automaton's card is empty, the old card is untouched (plan B 2.4)
        let mut legacy = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        let mut auto = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        auto.set_engine(CardEngine::Automaton);
        for b in [&mut legacy, &mut auto] {
            feed_bank(b, 0, 1.0, "CQ DL1ABC ");
            feed_bank(b, 0, 3.0, "DL1ABC 5NN 14 ");
        }
        assert_eq!(auto.areas(None).run.call.as_deref(), Some("DL1ABC"));
        let legacy_before = legacy.areas(None);
        legacy.retune();
        auto.retune();
        assert_eq!(
            legacy.areas(None),
            legacy_before,
            "the old card is not touched"
        );
        assert!(
            auto.areas(None).run.call.is_none(),
            "the automaton's run area is empty"
        );
        assert!(auto.view(None).is_none(), "the automaton shows no exchange");
    }

    #[test]
    fn a_second_turn_of_the_dial_does_not_bring_back_what_an_earlier_station_sent() {
        // the UX review of the dial: the program was switched on in the middle of a QSO, so only the report is on the card
        let mut b = QsoBank::new(ExchangeFormat::RstSerial, "");
        b.set_collect_channels(true);
        let is_empty = |b: &QsoBank| b.areas(None) == QsoBank::default().areas(None);
        b.open_channel(0, 640.0);
        feed_bank(&mut b, 0, 1.0, "I2QSB 5NN 15 ");
        assert!(!is_empty(&b));
        b.turn_dial(-360.0, Some(640.0), 200.0..=3500.0);
        b.end_channel(0);
        assert!(b.open_channel(1, 640.0));
        assert!(is_empty(&b), "with the label, not with the next word");
        feed_bank(&mut b, 1, 12.0, "CQ WW K1QRZ K1QRZ ");
        let there = b.areas(None);
        assert_eq!(there.run.call.as_deref(), Some("K1QRZ"));
        assert!(there.run.exchange.is_none() && there.caller.call.is_none());
        b.turn_dial(360.0, Some(640.0), 200.0..=3500.0);
        assert_eq!(b.areas(None), there);
        b.end_channel(1);
        assert!(is_empty(&b), "with the label at the trace");
        assert!(b.open_channel(2, 640.0) && is_empty(&b));
    }

    #[test]
    fn what_is_read_while_the_dial_is_turned_fast_is_on_no_card() {
        for engine in [CardEngine::Legacy, CardEngine::Automaton] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, "");
            b.set_engine(engine);
            b.set_collect_channels(true);
            b.open_channel(0, 1000.0);
            // a channel that opens later knows of the turn as well
            b.note_turn(-50.0, 10.0);
            b.open_channel(1, 700.0);
            for ch in [0, 1] {
                feed_bank(&mut b, ch, 10.0, "TEST LZ3G LZ3G ");
            }
            assert!(b.areas(None).run.call.is_none(), "{engine:?}");
            // a Clear before the turn, undone after it
            let mut undone = QsoBank::new(ExchangeFormat::RstSerial, "");
            undone.set_engine(engine);
            undone.set_collect_channels(true);
            let old = undone.clone();
            undone.note_turn(-50.0, 10.0);
            undone.take_back(old);
            feed_bank(&mut undone, 0, 10.0, "TEST LZ3G LZ3G ");
            assert!(undone.areas(None).run.call.is_none(), "{engine:?}");
            for ch in [0, 1] {
                assert_eq!(b.channel_label(ch, None, None), None, "{engine:?}");
                feed_bank(&mut b, ch, 20.0, "TEST LZ3QRP LZ3QRP ");
            }
            assert_eq!(b.areas(None).run.call.as_deref(), Some("LZ3QRP"));
            // a slow turn takes nothing away
            let mut b = b.fresh();
            b.note_turn(-20.0, 30.0);
            feed_bank(&mut b, 0, 30.0, "TEST SP5QTH SP5QTH ");
            assert_eq!(b.areas(None).run.call.as_deref(), Some("SP5QTH"));
        }
    }

    #[test]
    fn the_roles_swap_and_the_starts_answer_for_the_engine_that_is_shown() {
        // CRB2-3: `roles_swapped`, `can_swap`, `role_of` and `qso_starts` are the bank's own answers, the engine's on `Automaton`
        let mut legacy = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        let mut auto = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        auto.set_engine(CardEngine::Automaton);
        for b in [&mut legacy, &mut auto] {
            feed_bank(b, 0, 1.0, "CQ DL1ABC ");
            feed_bank(b, 0, 3.0, "DL1ABC 5NN 14 ");
        }
        assert_eq!(auto.role_of("SP9XYZ", 4.0), Role::Own);
        assert_eq!(auto.role_of("DL1ABC", 4.0), Role::Run);
        assert_eq!(legacy.role_of("DL1ABC", 4.0), Role::Run);
        assert!(auto.can_swap() && legacy.can_swap());
        assert!(!auto.roles_swapped() && !legacy.roles_swapped());
        auto.swap_roles(None);
        legacy.swap_roles(None);
        assert!(auto.roles_swapped(), "the automaton's swap is read");
        assert!(legacy.roles_swapped(), "the old card's swap is read");
        assert_eq!(auto.roles_swapped(), auto.swap_state(None).swapped);
        assert_eq!(
            auto.qso_starts(),
            auto.automaton().expect("the automaton").qso_id()
        );
        assert_eq!(legacy.qso_starts(), legacy.main.qso_starts());
    }

    #[test]
    fn the_engine_can_change_while_running_and_a_fresh_automaton_starts_where_it_is_switched_on() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_engine(CardEngine::Shadow);
        feed_bank(&mut b, 0, 1.0, "CQ DL1ABC ");
        feed_bank(&mut b, 0, 3.0, "DL1ABC 5NN 14 ");
        // shadow to automaton keeps the automaton's own history
        b.set_engine(CardEngine::Automaton);
        assert_eq!(b.areas(None).run.call.as_deref(), Some("DL1ABC"));
        // automaton to the old card drops the automaton
        b.set_engine(CardEngine::Legacy);
        assert!(b.automaton().is_none());
        // back to the automaton: a new one, which takes the next CQ as its first station
        b.set_engine(CardEngine::Automaton);
        feed_bank(&mut b, 0, 20.0, "CQ SP1XYZ ");
        assert_eq!(b.areas(None).run.call.as_deref(), Some("SP1XYZ"));
    }

    #[test]
    fn the_mode_of_the_bank_reaches_the_automaton_and_changes_nothing_on_the_old_card() {
        let mut legacy = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        let mut auto = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        auto.set_engine(CardEngine::Automaton);
        auto.set_mode(Mode::Run);
        assert_eq!(auto.mode(), Mode::Run);
        assert_eq!(auto.automaton().unwrap().mode(), Mode::Run);
        for b in [&mut legacy, &mut auto] {
            feed_bank(b, 0, 1.0, "CQ DL1ABC ");
        }
        // the old card has no mode: a bank with the mode set shows what the bank without it shows
        assert_eq!(legacy.mode(), Mode::Listen);
        let mut run_legacy = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        run_legacy.set_mode(Mode::Run);
        feed_bank(&mut run_legacy, 0, 1.0, "CQ DL1ABC ");
        assert_eq!(legacy.areas(None), run_legacy.areas(None));
    }

    #[test]
    fn the_operator_swaps_the_roles_of_the_current_exchange_and_the_next_qso_starts_from_the_rules()
    {
        // T38.19, D-5: the swap trades the run station and the caller with their words; a second swap takes it back; the next QSO
        // (here after TU) is the rules' again (the same areas as a model that was never swapped)
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        m.set_call("DL1ABC");
        feed(&mut m, 6.0, "S52AB ");
        feed(&mut m, 8.0, "S52AB 5NN 15 ");
        m.set_call("S52AB");
        feed(&mut m, 12.0, "TU 5NN 14 ");
        let before = m.areas(None);
        assert_eq!(before.run.call.as_deref(), Some("DL1ABC"), "{before:?}");
        assert_eq!(before.caller.call.as_deref(), Some("S52AB"), "{before:?}");
        m.swap_roles();
        assert!(m.roles_swapped());
        let swapped = m.areas(None);
        assert_eq!(swapped.run.call, before.caller.call);
        assert_eq!(swapped.run.exchange, before.caller.exchange);
        assert_eq!(swapped.caller.call, before.run.call);
        assert_eq!(swapped.caller.exchange, before.run.exchange);
        m.swap_roles();
        assert!(!m.roles_swapped());
        assert_eq!(m.areas(None), before);
        m.swap_roles();
        // a new exchange (a CQ and a report after the window) starts from the rules again: the same history without the swap
        // gives the same areas once the new exchange is in
        let mut plain = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        let model = &mut plain;
        feed(model, 1.0, "CQ TEST DL1ABC TEST ");
        model.set_call("DL1ABC");
        feed(model, 6.0, "S52AB ");
        feed(model, 8.0, "S52AB 5NN 15 ");
        model.set_call("S52AB");
        feed(model, 12.0, "TU 5NN 14 ");
        for model in [&mut m, &mut plain] {
            feed(model, 40.0, "CQ TEST DL1ABC TEST ");
            model.set_call("DL1ABC");
            feed(model, 46.0, "S52AB 5NN 15 ");
            model.set_call("S52AB");
        }
        assert!(!m.roles_swapped());
        assert_eq!(m.areas(None), plain.areas(None));
    }

    #[test]
    fn the_same_format_keeps_the_swap_and_another_format_takes_it_back() {
        // T38.19: the cards hand the format to the model every frame; only a real change starts over
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "S52AB 5NN 15 ");
        m.set_call("S52AB");
        m.swap_roles();
        assert!(m.roles_swapped());
        m.set_format(ExchangeFormat::RstZone);
        assert!(m.roles_swapped(), "the same format keeps the swap");
        m.set_format(ExchangeFormat::RstSerial);
        assert!(!m.roles_swapped(), "another format starts over");
    }

    /// UX38c-1: a swap made for the CQ station's exchange holds for the side exchange too (the same QSO); the TU then leaves it, and
    /// the next CQ ends it.
    #[test]
    fn a_swap_of_the_cq_station_holds_for_another_station_answering_on_the_side() {
        // T38.19: the card holds the CQ station's exchange (S&P); the operator swaps it; OK1ABC then answers on the side (its
        // exchange starts there) and the TU does not end the swap: it ends with the first transmission of the next QSO (D-5, UX38c-1)
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 8.0, "OK1ABC ");
        feed(&mut m, 14.0, "OK1ABC 5NN 14 ");
        m.swap_roles();
        assert!(m.roles_swapped());
        feed(&mut m, 22.0, "R 5NN 15 TU ");
        assert!(
            m.roles_swapped(),
            "a TU alone does not end the swap (UX38c-1)"
        );
        feed(&mut m, 30.0, "CQ TEST DL2XYZ TEST ");
        assert!(
            !m.roles_swapped(),
            "the first transmission of the next QSO ends it"
        );
    }

    /// UX38c-1 (CR38c-6): a second swap takes the swap back, and its entry in the list with it.
    #[test]
    fn a_second_swap_takes_back_the_swap_and_its_entry_in_the_list() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DE OK1ABC 5NN 14 ");
        m.swap_roles();
        assert_eq!(m.swap_log.len(), 1);
        m.swap_roles();
        assert!(!m.roles_swapped());
        assert!(m.swap_log.is_empty(), "the undone swap leaves no entry");
        feed(&mut m, 20.0, "DE S52AB 5NN 15 ");
        assert!(
            m.previous(5, None)
                .iter()
                .all(|v| v.call.as_deref() != Some("DL1ABC")),
            "no listed exchange shows the run station after the undo"
        );
    }

    /// UX38c-1 (CR38c-6): two swaps of two QSOs are listed each with its own run station; the exchange of a QSO without a swap is not.
    #[test]
    fn two_swaps_of_two_qsos_are_listed_with_their_own_run_stations() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "DE OK1ABC 5NN 14 ");
        m.swap_roles();
        feed(&mut m, 12.0, "TU ");
        feed(&mut m, 16.0, "DE S52AB 5NN 14 ");
        assert!(
            !m.roles_swapped(),
            "the first exchange after the TU ends the swap"
        );
        feed(&mut m, 20.0, "CQ TEST DL2XYZ TEST ");
        feed(&mut m, 26.0, "DE W1AW 5NN 12 ");
        m.swap_roles();
        feed(&mut m, 32.0, "DE DL5ABC 5NN 11 ");
        let list = m.previous(5, None);
        for v in &list {
            eprintln!(
                "DBG {:?} {:?} {:?} {}",
                v.t_start, v.call, v.report, v.role as u8
            );
        }
        eprintln!(
            "DBG starts {:?} {:?} {:?} log {:?}",
            m.tracker.qso_next_at(0),
            m.tracker.qso_next_at(1),
            m.tracker.qso_next_at(2),
            m.swap_log
        );
        let calls: Vec<Option<&str>> = list.iter().map(|v| v.call.as_deref()).collect();
        assert!(
            calls.contains(&Some("DL1ABC")),
            "the first QSO's swapped exchange: {calls:?}"
        );
        assert!(
            calls.contains(&Some("DL2XYZ")),
            "the second QSO's swapped exchange: {calls:?}"
        );
        assert!(
            calls.contains(&Some("S52AB")),
            "the QSO without a swap keeps its caller: {calls:?}"
        );
        assert!(
            !calls.contains(&Some("W1AW")),
            "the swapped caller replaced W1AW: {calls:?}"
        );
    }

    /// UX38c-1 (CR38c-4, CR38c-6): forgetting the station takes the swap away, but the list keeps the roles of its finished exchanges;
    /// a new format starts the list over.
    #[test]
    fn forgetting_the_station_keeps_the_swapped_list_and_a_new_format_starts_over() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "OK1ABC 5NN 14 ");
        m.swap_roles();
        feed(&mut m, 20.0, "S52AB 5NN 15 ");
        m.forget_station();
        assert!(
            !m.roles_swapped(),
            "forgetting the station takes the swap away"
        );
        assert!(
            m.previous(5, None)
                .iter()
                .any(|v| v.call.as_deref() == Some("DL1ABC")),
            "the finished exchange keeps its swapped roles"
        );
        m.set_format(ExchangeFormat::RstSerial);
        assert!(m.swap_log.is_empty(), "a new format starts the list over");
        assert!(m.previous(5, None).is_empty());
    }

    /// CR38c-3 (UX38c-1): the zone check of a swapped exchange is the one of the station listed as the caller (the run station): the
    /// warning of the old caller does not come with it.
    #[test]
    fn the_zone_check_of_a_swapped_exchange_is_the_listed_callers() {
        use crate::cty::CtyTable;
        let table = CtyTable::load(&std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../databases/cty.dat"
        )))
        .unwrap();
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        feed(&mut m, 6.0, "OK1ABC 5NN 14 ");
        m.swap_roles();
        feed(&mut m, 20.0, "S52AB 5NN 15 ");
        let plain = m.previous(5, Some(&table));
        let swapped = plain
            .iter()
            .find(|v| v.call.as_deref() == Some("DL1ABC"))
            .expect("the swapped exchange is listed");
        assert_eq!(swapped.role, Role::Run);
        assert!(swapped.call_is_sender);
        // the checked list and the unchecked one agree on the callers
        let raw: Vec<Option<String>> = m.previous(5, None).into_iter().map(|v| v.call).collect();
        let checked: Vec<Option<String>> = plain.into_iter().map(|v| v.call).collect();
        assert_eq!(raw, checked);
    }

    /// UX38c-1 (CR38c-1): a `CQ` after `CQ` (no exchange between) is one QSO start, and 10 000 such words keep the lists bounded: the
    /// start times and the swaps of the card are kept only up to their limits.
    #[test]
    fn repeated_cq_words_and_many_swaps_keep_the_lists_bounded() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        let cqs = "CQ ".repeat(10_000);
        feed(&mut m, 1.0, &cqs);
        assert_eq!(
            m.tracker.qso_nexts(),
            1,
            "one QSO start while no exchange came between the CQs"
        );
        for i in 0..1000 {
            let t = 100.0 + f64::from(i) * 20.0;
            feed(&mut m, t, "DL1ABC 5NN 14 TU ");
            m.swap_roles();
            feed(&mut m, t + 6.0, "CQ TEST DL2XYZ TEST ");
            feed(&mut m, t + 10.0, "OK1ABC 5NN 15 ");
            let _ = m.roles_swapped();
        }
        assert!(
            m.tracker.qso_next_buffered() <= 512,
            "the start times are bounded: {}",
            m.tracker.qso_next_buffered()
        );
        assert!(
            m.swap_log.len() <= SWAPS_KEPT,
            "the swaps are bounded: {}",
            m.swap_log.len()
        );
        assert_eq!(m.swap_log.len(), SWAPS_KEPT.min(1000));
    }

    #[test]
    fn a_swap_without_an_exchange_does_nothing_and_forgetting_the_station_takes_it_back() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "");
        m.swap_roles();
        assert!(!m.roles_swapped());
        assert_eq!(m.areas(None), Areas::default());
        feed(&mut m, 1.0, "S52AB 5NN 15 ");
        m.set_call("S52AB");
        m.swap_roles();
        assert!(m.roles_swapped());
        m.forget_station();
        assert!(!m.roles_swapped());
    }

    #[test]
    fn with_the_cards_per_channel_the_swap_goes_to_the_card_that_is_drawn() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_per_channel(true);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST ");
        feed_bank(&mut b, 0, 6.0, "S52AB ");
        feed_bank(&mut b, 0, 8.0, "S52AB 5NN 15 ");
        feed_bank(&mut b, 0, 12.0, "TU 5NN 14 ");
        let main_before = b.areas(None);
        let card_before = b.channel_cards(None)[0].areas.clone();
        assert!(card_before.run.call.is_some(), "{card_before:?}");
        // the card that is drawn is channel 0 (the one that spoke last), with no pick
        b.swap_roles(None);
        let card = b.channel_cards(None)[0].areas.clone();
        assert_eq!(card.run.call, card_before.caller.call);
        assert_eq!(card.caller.call, card_before.run.call);
        assert_eq!(b.areas(None), main_before, "the main card is not swapped");
        // a pick without a card is the card that spoke last (the one drawn): the same card, swapped back
        b.swap_roles(Some(7));
        assert_eq!(b.channel_cards(None)[0].areas, card_before);
        // the main card is swapped when the cards per channel are off
        b.set_per_channel(false);
        b.swap_roles(None);
        assert_ne!(b.areas(None), main_before);
    }

    #[test]
    fn the_card_has_two_fixed_areas_the_run_station_and_the_caller() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        assert_eq!(m.areas(None), Areas::default());
        feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
        m.set_call("DL1ABC");
        // the run station is known before it sent an exchange
        let a = m.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("DL1ABC"));
        assert!(a.run.exchange.is_none() && a.caller.call.is_none());
        feed(&mut m, 6.0, "S52AB ");
        feed(&mut m, 8.0, "S52AB 5NN 15 ");
        m.set_call("S52AB");
        feed(&mut m, 12.0, "TU 5NN 14 ");
        let a = m.areas(None);
        assert_eq!(
            a.run.exchange.as_ref().and_then(|v| v.field.as_deref()),
            Some("15")
        );
        assert_eq!(a.caller.call.as_deref(), Some("S52AB"));
        assert_eq!(
            a.caller.exchange.as_ref().and_then(|v| v.field.as_deref()),
            Some("14")
        );
        // an exchange nobody can be named for, after a callsign, with nobody known to run (RU-4): the run station's, `?` in its
        // area; the callsign is the caller to come, with dashes
        let mut n = QsoModel::new(ExchangeFormat::RstZone, "");
        feed(&mut n, 1.0, "OK1ABC 5NN 15 ");
        n.set_call("OK1ABC");
        let a = n.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("?"));
        assert_eq!(
            a.run.exchange.as_ref().and_then(|v| v.field.as_deref()),
            Some("15")
        );
        assert_eq!(a.caller.call.as_deref(), Some("OK1ABC"));
        assert!(a.caller.exchange.is_none() && a.caller.to.is_none());
    }

    #[test]
    fn an_unread_cq_station_that_answers_the_operator_is_the_run_area_with_the_operator_as_addressee(
    ) {
        // T38.11: S&P, `CQ TEST` whose callsign was not read; the station that ran sends `SP9XYZ 5NN 14` to the operator. Its sender
        // is not known, so the run area shows `?` with the addressee (the operator), its report and field; the caller area stays empty.
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST ");
        feed(&mut m, 3.4, "SP9XYZ ");
        feed(&mut m, 5.0, "SP9XYZ 5NN 14 ");
        let a = m.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("?"), "{a:?}");
        assert_eq!(a.run.to.as_deref(), Some("SP9XYZ"), "{a:?}");
        let v = a
            .run
            .exchange
            .as_ref()
            .expect("the exchange of the run area");
        assert_eq!(
            (v.report.as_deref(), v.field.as_deref()),
            (Some("5NN"), Some("14"))
        );
        assert_eq!(a.caller, Area::default(), "{a:?}");
        // the same exchange with the operator's call as a portable suffix in the configuration: the same card
        let mut p = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ/P");
        feed(&mut p, 1.0, "CQ TEST ");
        feed(&mut p, 3.4, "SP9XYZ ");
        feed(&mut p, 5.0, "SP9XYZ 5NN 14 ");
        assert_eq!(p.areas(None), a);
        // a later caller who answers the operator is the caller area's (`?`); the run area keeps the station that ran
        feed(&mut m, 9.0, "OK1ABC 5NN 15 ");
        let a = m.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("?"), "{a:?}");
        assert_eq!(a.run.to.as_deref(), Some("SP9XYZ"), "{a:?}");
        assert_eq!(a.caller.call.as_deref(), Some("?"), "{a:?}");
    }

    #[test]
    fn the_operators_own_tu_over_is_not_on_the_card_and_does_not_change_the_exchange_to_him() {
        // T38.11: the station that ran sends `SP9XYZ 5NN 14` to the operator, then the operator sends
        // `TU 5NN 15` in the same over: his own over is not on the card, the field stays 14 with no alternative
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST ");
        feed(&mut m, 3.4, "SP9XYZ ");
        feed(&mut m, 5.0, "SP9XYZ 5NN 14 ");
        feed(&mut m, 7.0, "TU 5NN 15 ");
        let a = m.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("?"), "{a:?}");
        assert_eq!(a.run.to.as_deref(), Some("SP9XYZ"), "{a:?}");
        let v = a
            .run
            .exchange
            .as_ref()
            .expect("the exchange of the run area");
        assert_eq!(
            (v.report.as_deref(), v.field.as_deref()),
            (Some("5NN"), Some("14")),
            "{a:?}"
        );
        assert!(v.field_alts.is_empty(), "{a:?}");
        assert_eq!(a.caller, Area::default(), "{a:?}");
    }

    #[test]
    fn the_exchange_to_the_operator_is_forgotten_with_the_cq_memory_and_a_newer_unknown_sender_takes_its_place(
    ) {
        // T38.11 (W1): `operator_x` has the memory of an unknown sender (`CQ_CALL_MEMORY_S`) and does not block a newer one
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST ");
        feed(&mut m, 3.4, "SP9XYZ ");
        feed(&mut m, 5.0, "SP9XYZ 5NN 14 ");
        m.tick(400.0);
        let a = m.areas(None);
        assert_eq!(
            a.run,
            Area::default(),
            "the exchange to the operator is old: {a:?}"
        );
        // a newer exchange of a sender that is not known, after a callsign, is the run station's `?` now
        feed(&mut m, 401.0, "OK1ABC 5NN 15 ");
        m.set_call("OK1ABC");
        let a = m.areas(None);
        assert_eq!(a.run.call.as_deref(), Some("?"), "{a:?}");
        assert_eq!(
            a.run.exchange.as_ref().and_then(|v| v.field.as_deref()),
            Some("15"),
            "{a:?}"
        );
        // while it is fresh, a newer exchange of an unknown sender takes the run area from the exchange to the operator too
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        feed(&mut m, 1.0, "CQ TEST ");
        feed(&mut m, 3.4, "SP9XYZ ");
        feed(&mut m, 5.0, "SP9XYZ 5NN 14 ");
        feed(&mut m, 9.0, "OK1ABC 5NN 15 ");
        m.set_call("OK1ABC");
        let a = m.areas(None);
        assert_eq!(
            a.run.exchange.as_ref().and_then(|v| v.field.as_deref()),
            Some("15"),
            "{a:?}"
        );
    }

    #[test]
    fn the_operators_own_call_with_a_portable_suffix_is_no_caller_to_come() {
        // T38.6b: `SP9XYZ/P` is the operator (the suffix is left out). The run station's `SP9XYZ 5NN 15` names him: no caller
        // to come, as with `SP9XYZ` in the configuration. Control: a foreign callsign in front of the same report is one.
        let caller_after_run_station = |own: &str, addressed: &str| {
            let mut m = QsoModel::new(ExchangeFormat::RstZone, own);
            feed(&mut m, 1.0, "CQ TEST DL1ABC TEST ");
            m.set_call("DL1ABC");
            feed(&mut m, 8.0, &format!("{addressed} 5NN 15 "));
            m.areas(None).caller.call
        };
        assert_eq!(caller_after_run_station("SP9XYZ", "SP9XYZ"), None);
        assert_eq!(caller_after_run_station("SP9XYZ/P", "SP9XYZ"), None);
        assert_eq!(
            caller_after_run_station("SP9XYZ/P", "OK1ABC").as_deref(),
            Some("OK1ABC"),
            "control: a foreign callsign is the caller to come"
        );
    }

    #[test]
    fn the_zone_is_checked_by_the_model_with_the_country_list() {
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "");
        feed(&mut m, 1.0, "SP9ABC DE S52AB S52AB 5NN 14 14 K ");
        m.set_call("S52AB");
        // the model checks the zone itself, with the country list
        let table = CtyTable::load(&std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../databases/cty.dat"
        )))
        .unwrap();
        let v = m.view(Some(&table)).unwrap();
        assert_eq!(v.zone_ok, Some(false), "{v:?}");
        assert_eq!(m.previous(5, Some(&table)).len(), 0);
        m.set_format(ExchangeFormat::RstSerial);
        assert!(m.view(None).is_none(), "another format starts over");
        m.forget_station();
        m.end_channel(0);
    }

    #[test]
    fn the_countries_tell_every_card_whose_a_number_is_that_was_sent_twice() {
        // T67.18: both stations are in zone 14, so the second 14 may be the repeat of the first as well
        let table = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\n";
        let table = Arc::new(CtyTable::parse(table).unwrap());
        let (cq, text) = ("CQ TEST DL1ABC TEST ", "DK5AB DK5AB 5NN 14 5NN 14 TU ");
        let number = |a: Areas| {
            assert_eq!(a.caller.call.as_deref(), Some("DK5AB"));
            a.caller.exchange.and_then(|v| v.field)
        };
        let told = Some("14".to_string());
        // one card, and the one that takes its place after a Clear
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "");
        for (zones, want) in [(None, &None), (Some(&table), &told)] {
            m.set_zones(zones);
            m = m.fresh();
            feed(&mut m, 1.0, cq);
            feed(&mut m, 8.0, text);
            assert_eq!(&number(m.areas(None)), want);
        }
        // the cards of the channels: one that was there before, and one that opens later
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
        b.set_per_channel(true);
        feed_bank(&mut b, 0, 1.0, cq);
        b.set_zones(Some(&table));
        feed_bank(&mut b, 0, 8.0, text);
        feed_bank(&mut b, 1, 30.0, cq);
        feed_bank(&mut b, 1, 38.0, text);
        let cards = b.channel_cards(None);
        assert_eq!(cards.len(), 2);
        for card in cards {
            assert_eq!(number(card.areas), told);
        }
        // the final text of the second opinion is read with the countries, too
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
        let first = hear(&mut b, 1, 1.0, cq);
        b.set_zones(Some(&table));
        let second = hear(&mut b, 1, 8.0, "DK5AB DK5AB 5NN 14 5NN 15 TU ");
        assert_eq!(number(b.areas(None)).as_deref(), Some("15"));
        judge(&mut b, 1, &first, cq);
        judge(&mut b, 1, &second, text);
        assert_eq!(number(b.areas(None)), told);
    }

    #[test]
    fn with_the_switch_off_the_bank_is_the_lone_model_and_with_it_on_channels_never_mix() {
        let say = |b: &mut QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = encode(text.trim_end()).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                b.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let run = |per: bool| {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
            b.set_per_channel(per);
            b.set_channel_freq(0, 600.0);
            b.set_channel_freq(1, 900.0);
            say(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST");
            say(&mut b, 1, 2.0, "CQ TEST K3LR TEST");
            say(&mut b, 0, 8.0, "OK1ABC 5NN 14");
            say(&mut b, 1, 8.5, "SP9ABC 5NN 05");
            say(&mut b, 0, 14.0, "TU 5NN 15");
            say(&mut b, 1, 14.5, "TU 5NN 15");
            b.tick(30.0);
            b
        };
        // off: the bank answers as the lone model and lists no channel
        let (off, lone) = (run(false), {
            let mut m = QsoModel::new(ExchangeFormat::RstZone, "");
            for (ch, t0, text) in [
                (0, 1.0, "CQ TEST DL1ABC TEST"),
                (1, 2.0, "CQ TEST K3LR TEST"),
                (0, 8.0, "OK1ABC 5NN 14"),
                (1, 8.5, "SP9ABC 5NN 05"),
                (0, 14.0, "TU 5NN 15"),
                (1, 14.5, "TU 5NN 15"),
            ] {
                let mut toks = encode(text).unwrap();
                toks.push(SPACE);
                for (i, t) in toks.into_iter().enumerate() {
                    m.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
                }
            }
            m.tick(30.0);
            m
        });
        assert_eq!(off.areas(None), lone.areas(None));
        assert_eq!(off.view(None), lone.view(None));
        assert!(off.channel_cards(None).is_empty());
        // on: each channel has its own run station and its own caller
        let on = run(true);
        let cards = on.channel_cards(None);
        assert_eq!(cards.len(), 2);
        assert_eq!((cards[0].channel, cards[0].hz), (0, 600.0));
        assert_eq!(cards[0].areas.run.call.as_deref(), Some("DL1ABC"));
        assert_eq!(cards[1].areas.run.call.as_deref(), Some("K3LR"));
        for c in &cards {
            let run_field = c.areas.run.exchange.as_ref().and_then(|v| v.field.clone());
            assert!(run_field.is_some(), "{c:?}");
        }
        assert_eq!(
            cards[0]
                .areas
                .run
                .exchange
                .as_ref()
                .unwrap()
                .field
                .as_deref(),
            Some("14")
        );
        assert_eq!(
            cards[1]
                .areas
                .run
                .exchange
                .as_ref()
                .unwrap()
                .field
                .as_deref(),
            Some("05")
        );
        // a callsign goes to the card of its channel only, whatever the frequencies say (RC-4)
        let mut b = run(true);
        b.set_call_for("OK1ABC", 0);
        b.set_call_for("NOBODY", 77);
        // the callsign went to the card of channel 0 and to no other, the one of a channel without a card to none
        let cards = b.channel_cards(None);
        let callers: Vec<Option<String>> = cards
            .iter()
            .map(|c| {
                c.areas
                    .caller
                    .call
                    .clone()
                    .or_else(|| c.areas.caller.to.clone())
            })
            .collect();
        assert_eq!(callers[0].as_deref(), Some("OK1ABC"), "{callers:?}");
        assert_ne!(callers[1].as_deref(), Some("OK1ABC"), "{callers:?}");
        assert!(callers.iter().all(|c| c.as_deref() != Some("NOBODY")));
        b.set_per_channel(false);
        assert!(b.channel_cards(None).is_empty());
        // Clear keeps the switch
        assert!(run(true).fresh().per_channel());
    }

    #[test]
    fn a_closed_channel_goes_a_reopened_one_keeps_its_card_and_the_routing_follows_open_channels() {
        // RC-4: the track of a station is dropped after 15 s of silence and its next over has a new channel id
        let say = |b: &mut QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = encode(text).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                b.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_per_channel(true);
        b.set_channel_freq(0, 600.0);
        say(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST");
        b.set_call_for("DL1ABC", 0);
        b.tick(10.0);
        b.end_channel(0);
        assert!(b.closed_for(0).is_some());
        // the same station again, 3 Hz off, on a new channel
        b.set_channel_freq(1, 603.0);
        say(&mut b, 1, 30.0, "OK1ABC 5NN 14");
        // a callsign that still names the old channel finds the card that took over, and so does a selection
        b.set_call_for("OK1ABC", 0);
        assert_eq!(b.resolve(0), 1);
        b.tick(40.0);
        let cards = b.channel_cards(None);
        assert_eq!(cards.len(), 1, "the old card was taken over: {cards:?}");
        assert_eq!(cards[0].channel, 1);
        assert_eq!(b.selected_channel(&cards, Some(0)), Some(1));
        assert_eq!(
            cards[0].areas.run.call.as_deref(),
            Some("DL1ABC"),
            "the run station was kept"
        );
        assert_eq!(b.closed_for(1), None);
        // a channel nobody comes back to leaves the list after the keeping time
        b.end_channel(1);
        b.tick(41.0);
        assert_eq!(b.channel_cards(None).len(), 1, "dimmed, still there");
        // the age is that of the last letter, at 31.2 s (T44.44), not of the closing
        assert!(b.closed_for(1).is_some_and(|a| (a - 9.8).abs() < 1e-9));
        b.tick(41.0 + CLOSED_KEEP_S + 1.0);
        assert!(b.channel_cards(None).is_empty());
    }

    /// T44.44: the age of a closed card counts from its last letter, not from the closing; the card leaves the list when it did before.
    #[test]
    fn the_age_of_a_closed_card_counts_from_its_last_letter() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_per_channel(true);
        b.set_channel_freq(0, 600.0);
        let letters = encode("DL1ABC").unwrap();
        for (i, t) in letters.iter().enumerate() {
            let at = 10.0 - 0.1 * (letters.len() - 1 - i) as f64;
            b.push(0, &DecodedChar::new(*t, at, 0.9));
        }
        // a space is not a letter
        b.push(0, &DecodedChar::new(SPACE, 18.0, 0.9));
        b.tick(25.0);
        b.end_channel(0);
        b.tick(30.0);
        assert!((b.closed_for(0).unwrap() - 20.0).abs() < 1e-9);
        assert!((b.channel_cards(None)[0].closed_for.unwrap() - 20.0).abs() < 1e-9);
        // it leaves the list CLOSED_KEEP_S after the closing
        b.tick(25.0 + CLOSED_KEEP_S);
        assert_eq!(b.channel_cards(None).len(), 1);
        b.tick(25.0 + CLOSED_KEEP_S + 0.1);
        assert!(b.channel_cards(None).is_empty());

        // a channel that takes the card over counts its own letters
        b.set_channel_freq(1, 700.0);
        b.push(1, &DecodedChar::new(letters[0], 100.0, 0.9));
        b.tick(101.0);
        b.end_channel(1);
        b.set_channel_freq(2, 702.0);
        b.push(2, &DecodedChar::new(letters[0], 130.0, 0.9));
        b.tick(150.0);
        b.end_channel(2);
        b.tick(151.0);
        assert!((b.closed_for(2).unwrap() - 21.0).abs() < 1e-9);

        // a letter that waits for the second opinion counts only if the final text has it
        b.set_channel_freq(3, 900.0);
        b.push(3, &DecodedChar::new(letters[0], 200.0, 0.9));
        b.hear(3, &DecodedChar::new(letters[0], 208.0, 0.9), true);
        b.tick(210.0);
        b.end_channel(3);
        assert!((b.closed_for(3).unwrap() - 10.0).abs() < 1e-9);
        b.final_text(3, 210.0, &[DecodedChar::new(letters[0], 205.0, 0.9)], &[]);
        assert!((b.closed_for(3).unwrap() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_zone_sign_of_the_text_waits_for_the_evidence_of_the_card_and_only_a_strong_one_is_drawn() {
        // RU5-3: `DE <call>` names the sender (strong); the answer `TU 5NN 14` after a caller's exchange is the caller by the
        // addressee only (weak)
        let say = |m: &mut QsoModel, t0: f64, text: &str| {
            let mut toks = encode(text).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                m.push(0, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut m, 1.0, "SP9XYZ DE OK1ABC 5NN 15");
        m.tick(6.0);
        assert!(m.zone_sign_is_strong("OK1ABC", 1.0, 3.0), "named after DE");
        assert!(
            !m.zone_sign_is_strong("S52AB", 1.0, 3.0),
            "nobody of that name"
        );
        let mut bank = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        for (i, t) in {
            let mut toks = encode("SP9XYZ DE OK1ABC 5NN 15").unwrap();
            toks.push(SPACE);
            toks
        }
        .into_iter()
        .enumerate()
        {
            bank.push(0, &DecodedChar::new(t, 1.0 + 0.1 * i as f64, 0.9));
        }
        bank.tick(6.0);
        let mut hold: ZoneSignHold<&str> = ZoneSignHold::new();
        hold.hold(0, 1.0, 3.0, "OK1ABC", "strong");
        hold.hold(0, 1.0, 3.0, "S52AB", "unknown");
        assert_eq!(hold.len(), 2);
        assert!(
            hold.release(5.9, false, &bank).is_empty(),
            "not before the hold is over"
        );
        assert_eq!(hold.release(6.0, false, &bank), ["strong"]);
        assert!(hold.is_empty(), "the other was dropped");
        hold.hold(0, 7.0, 9.0, "OK1ABC", "late");
        assert_eq!(
            hold.release(0.0, true, &bank),
            [] as [&str; 0],
            "all: at the end of a stream; an exchange of long before the transmission is not the one"
        );
        hold.hold(0, 1.0, 3.0, "OK1ABC", "early");
        assert_eq!(hold.release(0.0, true, &bank), ["early"]);
        hold.hold(0, 1.0, 3.0, "OK1ABC", "cleared");
        hold.clear();
        assert!(hold.is_empty());
    }

    #[test]
    fn the_zone_sign_asks_the_card_of_the_channel_when_the_cards_are_per_channel() {
        // RC6-4: channel 0 has a named sender, channel 1 a run station and a caller at the same time; the words of both meet in the main
        // model and make the sender of channel 0 uncertain there
        let say = |b: &mut QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = encode(text).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                b.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 600.0);
        b.set_channel_freq(1, 900.0);
        say(&mut b, 1, 1.0, "CQ TEST DL1ABC TEST");
        b.set_call_for("DL1ABC", 1);
        say(&mut b, 0, 1.5, "K3LR DE OK1ABC 5NN 14");
        say(&mut b, 1, 2.0, "S52AB 5NN 15");
        b.tick(8.0);
        b.set_per_channel(true);
        assert!(
            b.zone_sign_is_strong(0, "OK1ABC", 1.5, 4.0),
            "channel 0's card: named after DE"
        );
        assert!(
            !b.zone_sign_is_strong(1, "OK1ABC", 1.5, 4.0),
            "channel 1's card has no OK1ABC"
        );
        assert!(
            b.zone_sign_is_strong(1, "DL1ABC", 1.0, 3.0),
            "the run station of channel 1 (heard in the last seconds)"
        );
        // an unknown channel asks the one card; with the switch off everything does
        assert_eq!(
            b.zone_sign_is_strong(7, "OK1ABC", 1.5, 4.0),
            b.main.zone_sign_is_strong("OK1ABC", 1.5, 4.0)
        );
        b.set_per_channel(false);
        assert_eq!(
            b.zone_sign_is_strong(1, "OK1ABC", 1.5, 4.0),
            b.main.zone_sign_is_strong("OK1ABC", 1.5, 4.0),
            "switch off: the one card"
        );
    }

    #[test]
    fn an_older_exchange_of_the_same_station_does_not_answer_for_a_later_warning() {
        // RC6-9: S52AB was named at 1 s; the warning is about a transmission at 100 s that the card attributes to nobody
        let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
        let mut toks = encode("SP9XYZ DE S52AB 5NN 15").unwrap();
        toks.push(SPACE);
        for (i, t) in toks.into_iter().enumerate() {
            m.push(0, &DecodedChar::new(t, 1.0 + 0.1 * i as f64, 0.9));
        }
        m.tick(6.0);
        assert!(m.zone_sign_is_strong("S52AB", 1.0, 3.0));
        assert!(!m.zone_sign_is_strong("S52AB", 99.0, 100.9));
        assert!(!m.zone_sign_is_strong("S52AB", 19.0, 20.9));
    }

    #[test]
    fn the_models_of_the_channels_are_fed_in_the_multi_mode_whether_or_not_they_are_drawn() {
        // RU5-6: the switch ticked in the middle of a contest shows the run stations heard before
        let say = |b: &mut QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = encode(text).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                b.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        assert!(b.collects_channels() && !b.per_channel());
        b.set_channel_freq(0, 600.0);
        say(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST");
        b.set_call_for("DL1ABC", 0);
        assert!(
            b.channel_cards(None).is_empty(),
            "nothing is drawn while the switch is off"
        );
        b.set_per_channel(true);
        let cards = b.channel_cards(None);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].areas.run.call.as_deref(), Some("DL1ABC"));
        // the switch off again keeps the models; leaving the multi mode forgets them
        b.set_per_channel(false);
        b.set_collect_channels(false);
        b.set_per_channel(true);
        assert!(b.channel_cards(None).is_empty());
    }

    /// The run station that the label of `channel` names.
    fn run_on(b: &QsoBank, channel: u32) -> Option<String> {
        b.channel_areas(channel, None)?.run.call
    }

    #[test]
    fn the_stations_of_a_channel_are_the_ones_heard_on_it_and_not_those_of_the_one_card() {
        // found in FUNC6.3: the one card keeps the last QSO of any channel, and the label at the tone of the clicked station was read from it
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 460.0);
        b.set_channel_freq(1, 820.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
        feed_bank(&mut b, 1, 5.0, "CQ TEST G4QRN TEST ");
        assert_eq!(b.areas(None).run.call.as_deref(), Some("G4QRN"));
        assert_eq!(run_on(&b, 0).as_deref(), Some("DL5QSL"));
        // the click closes both and opens one beside the first: its card answers from the start, and after the first words
        let closed_s = 15.0;
        b.tick(closed_s);
        b.end_channel(0);
        b.end_channel(1);
        b.set_channel_freq(2, 479.0);
        assert_eq!(run_on(&b, 2).as_deref(), Some("DL5QSL"));
        feed_bank(&mut b, 2, 16.0, "TEST ");
        assert_eq!(run_on(&b, 2).as_deref(), Some("DL5QSL"));
        // farther than the same station can be, or a channel without a frequency: nothing was heard there
        b.set_channel_freq(3, 841.0);
        assert!(b.channel_areas(3, None).is_none(), "21 Hz from G4QRN");
        assert!(b.channel_areas(4, None).is_none(), "no frequency");
        // the card of a closed channel goes after a minute
        b.set_channel_freq(3, 820.0);
        assert_eq!(run_on(&b, 3).as_deref(), Some("G4QRN"));
        b.tick(closed_s + CLOSED_KEEP_S + 1.0);
        assert!(b.channel_areas(3, None).is_none(), "a minute later");
        // the automaton answers when it is the engine that is shown
        let mut auto = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        auto.set_engine(CardEngine::Automaton);
        auto.set_collect_channels(true);
        feed_bank(&mut auto, 0, 1.0, "CQ TEST DL5QSL TEST ");
        assert_eq!(run_on(&auto, 0).as_deref(), Some("DL5QSL"));
    }

    #[test]
    fn no_channel_takes_an_older_card_over_after_the_one_signal_was_tuned() {
        // the review of T39.36: the knob of the radio brought another station near the old tone, and the click on its trace gave it the callsign
        // of the station before
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 900.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST G4QRN TEST ");
        b.end_channel(0);
        b.set_channel_freq(1, 600.0);
        feed_bank(&mut b, 1, 15.0, "CQ TEST DL5QSL TEST ");
        assert!(b.closed_for(0).is_some());
        b.leave_signal();
        let left = run_on(&b, 1);
        assert_eq!(left.as_deref(), Some("DL5QSL"), "until the channel closes");
        feed_bank(&mut b, 1, 27.0, "DE DL5QSL "); // its last characters come after the click
        b.end_channel(1);
        // the older cards are kept for the label only: they are not in the list of the cards of many signals
        b.set_per_channel(true);
        assert!(b.channel_cards(None).is_empty());
        b.set_per_channel(false);
        for (channel, hz, t0) in [(2, 610.0, 40.0), (3, 900.0, 60.0)] {
            b.set_channel_freq(channel, hz);
            assert!(b.channel_areas(channel, None).is_none(), "{hz} Hz");
            feed_bank(&mut b, channel, t0, "TEST ");
            assert_eq!(run_on(&b, channel), None, "{hz} Hz after a word");
        }
        // without a tuning the same signal on a new channel keeps its card
        feed_bank(&mut b, 3, 75.0, "CQ TEST OK1QRV TEST ");
        b.end_channel(3);
        b.set_channel_freq(4, 905.0);
        assert_eq!(run_on(&b, 4).as_deref(), Some("OK1QRV"));
        // a new start counts its channels from zero
        let mut b = b.fresh();
        b.set_channel_freq(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
        b.end_channel(0);
        b.set_channel_freq(1, 600.0);
        assert_eq!(run_on(&b, 1).as_deref(), Some("DL5QSL"));
    }

    #[test]
    fn steps_of_the_tuning_keep_the_callsign_and_the_choice_of_another_tone_does_not() {
        // the UX review of T39.36: in a long QSO one step of the keys took the callsign off the label until the station gave it again.
        // Each tuning: how far, how much of it by steps, and whether the callsign is still at the tone after it
        type Tuning = (f64, f64, bool);
        let step = |hz: f64, kept: bool| -> Tuning { (hz, hz, kept) };
        let click = |hz: f64, kept: bool| -> Tuning { (hz, 0.0, kept) };
        let cases: [(&str, Vec<Tuning>); 7] = [
            (
                "steps to 20 Hz, and one farther",
                vec![step(10.0, true), step(10.0, true), step(10.0, false)],
            ),
            (
                "steps to and fro",
                vec![step(10.0, true), step(-20.0, true), step(20.0, true)],
            ),
            ("five steps at once", vec![step(50.0, false)]),
            (
                "clicks on the same tone, rounded to 5 Hz",
                vec![click(5.0, true), click(-5.0, true)],
            ),
            ("a click on another tone", vec![click(10.0, false)]),
            ("a step and a click together", vec![(20.0, 10.0, false)]),
            ("no number", vec![(f64::NAN, f64::NAN, false)]),
        ];
        // the station sends between the tunings, or it does not
        for (case, sends) in cases.iter().flat_map(|c| [(c, true), (c, false)]) {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            let mut hz = 600.0;
            b.set_channel_freq(0, hz);
            feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
            for (channel, (moved, stepped, kept)) in (1..).zip(&case.1) {
                b.tune_signal(*moved, *stepped);
                b.end_channel(channel - 1);
                hz += if moved.is_finite() { *moved } else { 0.0 };
                b.set_channel_freq(channel, hz);
                let want = kept.then_some("DL5QSL");
                let at = format!("{}, tuning {channel}, sends: {sends}", case.0);
                assert_eq!(run_on(&b, channel).as_deref(), want, "{at}");
                if sends {
                    feed_bank(&mut b, channel, 10.0 + 5.0 * f64::from(channel), "TEST ");
                    assert_eq!(run_on(&b, channel).as_deref(), want, "{at}, after a word");
                }
            }
        }
    }

    #[test]
    fn the_steps_of_the_tuning_count_from_the_station_that_was_picked_and_from_a_clear() {
        for (name, tuned_before, picked, want) in [
            ("the same signal", 20.0, false, None),
            (
                "another signal, picked from many",
                20.0,
                true,
                Some("DL5QSL"),
            ),
            (
                "the same signal, not tuned before",
                0.0,
                false,
                Some("DL5QSL"),
            ),
        ] {
            for cleared in [false, true] {
                let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
                b.set_collect_channels(true);
                b.set_channel_freq(0, 600.0);
                feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
                // the tuning until now, then (after a Clear that is taken back) two steps
                b.tune_signal(tuned_before, tuned_before);
                let old = cleared.then(|| b.clone());
                if cleared {
                    b = b.fresh();
                }
                if picked {
                    b.pick_signal();
                }
                b.tune_signal(20.0, 20.0);
                b.end_channel(0);
                b.set_channel_freq(1, 620.0);
                if let Some(old) = old {
                    b.take_back(old);
                    b.end_channel(0);
                }
                let want = if cleared { Some("DL5QSL") } else { want };
                assert_eq!(run_on(&b, 1).as_deref(), want, "{name}, cleared: {cleared}");
                // one step more is too far in every case
                b.tune_signal(10.0, 10.0);
                b.end_channel(1);
                b.set_channel_freq(2, 630.0);
                assert_eq!(run_on(&b, 2), None, "{name}, cleared: {cleared}");
            }
        }
    }

    /// Feeds one transmission and gives its callsigns to the card, as the callsign tracker of the engine does.
    fn over_bank(b: &mut QsoBank, channel: u32, t0: f64, text: &str) {
        feed_bank(b, channel, t0, text);
        for w in text
            .split(' ')
            .filter(|w| w.len() > 4 && crate::profile::valid_call(w))
        {
            b.set_call_for(w, channel);
        }
    }

    #[test]
    fn the_label_never_names_the_station_an_unnamed_one_works() {
        // the UX review of T39.36: at the tone of SP5QTH, heard from the middle of a QSO, stood the callsign of the station it worked
        for (overs, want) in [
            (vec!["DL5QSL 5NN 14 "], None),
            (vec!["DL5QSL 5NN 14 ", "5NN 15 "], None),
            (vec!["DL5QSL 5NN 14 ", "TU SP5QTH ", "OK1QRV 5NN 14 "], None),
            (
                vec!["DL5QSL 5NN 14 ", "TU SP5QTH TEST ", "OK1QRV 5NN 14 "],
                Some("SP5QTH?"),
            ),
            (
                vec!["DL5QSL 5NN ", "TU ZL7DX UP ", "OK1QRV 5NN "],
                Some("ZL7DX?"),
            ),
            // the second time it signs, its callsign is sure
            (
                vec!["TU SP5QTH TEST ", "OK1QRV 5NN 14 ", "TU SP5QTH TEST "],
                Some("SP5QTH"),
            ),
            (vec!["DL5QSL 5NN 14 ", "CQ TEST SP5QTH "], Some("CQ SP5QTH")),
            (
                vec!["CQ TEST SP5QTH ", "DL5QSL 5NN 14 ", "5NN 15 "],
                Some("CQ SP5QTH"),
            ),
            // a station that calls another one is named at its own tone: by `DE`, or its callsign sent alone and the report later
            (vec!["SP5QTH DE DL5QSL 5NN 15 "], Some("DL5QSL")),
            (vec!["DL5QSL ", "DL5QSL ", "5NN 15 "], Some("DL5QSL")),
            (vec!["DL5?SL ", "5NN 15 "], None),
            (vec!["DL5QSL ", "DL5QSL 5NN 14 "], None),
            (vec!["DL5QSL 5NN 14 ", "DL5QSL ", "5NN 15 "], Some("DL5QSL")),
            // a caller and the run station that answers it on the same tone 0.3 s later read as a callsign sent twice
            (vec!["DL5QSL DL5QSL 5NN 14 "], None),
            (vec!["TEST TEST "], None),
        ] {
            for many in [false, true] {
                let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
                b.set_collect_channels(true);
                b.set_per_channel(many);
                b.set_channel_freq(0, 460.0);
                for (i, text) in overs.iter().enumerate() {
                    over_bank(&mut b, 0, 1.0 + 15.0 * i as f64, text);
                }
                let label = b.channel_label(0, None, None);
                assert_eq!(label.as_deref(), want, "{overs:?}");
                let areas = b.channel_areas(0, None).unwrap();
                assert_eq!(b.card_label(0, &areas, None), label, "{overs:?}");
            }
        }
    }

    #[test]
    fn a_slow_station_is_not_labelled_by_the_callsign_it_called() {
        // 12 WPM: from the stamp of `L` to that of `5` are 1.6 s, in one transmission
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 460.0);
        over_bank(&mut b, 0, 1.0, "DL5QSL ");
        over_bank(&mut b, 0, 3.1, "5NN 14 ");
        assert_eq!(b.channel_label(0, None, None), None);
    }

    #[test]
    fn the_label_does_not_turn_into_the_worked_station_after_two_minutes() {
        // the run station is forgotten then, its callsign known or not
        for (first, label) in [("TEST ", None), ("CQ TEST SP5QTH ", Some("CQ SP5QTH"))] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            b.set_channel_freq(0, 460.0);
            over_bank(&mut b, 0, 1.0, first);
            over_bank(&mut b, 0, 16.0, "DL5QSL 5NN 14 ");
            over_bank(&mut b, 0, 26.0, "5NN 15 ");
            for (t, want) in [(30.0, label), (150.0, None)] {
                b.tick(t);
                let now = b.channel_label(0, None, None);
                assert_eq!(now.as_deref(), want, "{first:?} {t} s");
            }
        }
    }

    #[test]
    fn a_callsign_sent_alone_is_the_label_for_two_minutes() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 460.0);
        over_bank(&mut b, 0, 1.0, "DL5QSL ");
        over_bank(&mut b, 0, 8.0, "5NN 15 ");
        for (t, want) in [(12.0, Some("DL5QSL")), (140.0, None)] {
            b.tick(t);
            let areas = b.channel_areas(0, None).unwrap();
            assert_eq!(areas.caller.call.as_deref(), want, "{t} s");
            let label = b.channel_label(0, None, None);
            assert_eq!(label.as_deref(), want, "{t} s");
        }
    }

    #[test]
    fn a_callsign_without_its_start_is_no_label() {
        for (call, want) in [("1QRZ ", None), ("K1QRZ ", Some("K1QRZ"))] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            b.set_channel_freq(0, 460.0);
            over_bank(&mut b, 0, 1.0, call);
            over_bank(&mut b, 0, 8.0, "5NN 15 ");
            b.tick(12.0);
            assert_eq!(b.channel_label(0, None, None).as_deref(), want, "{call}");
        }
    }

    #[test]
    fn a_caller_names_its_tone_until_another_station_calls_there() {
        // the UX review of T39.36: the label of a station that was worked stayed while the next one called at its tone, and its report
        let split = [(1.0, "OK1QRV "), (8.0, "5NN TU ZL7DX ")];
        let by_de = [(1.0, "CQ "), (8.0, "ZL7DX DE OK1QRV 5NN 15 ")];
        for (heard, next, during, after) in [
            // it takes a pause to know that the callsign is all that was sent
            (split, "I2QSB ", "OK1QRV", None),
            (by_de, "I2QSB ", "OK1QRV", None),
            (split, "OK1QRV ", "OK1QRV", Some("OK1QRV")),
            (by_de, "ZL7DX DE OK1QRV ", "OK1QRV", Some("OK1QRV")),
            (split, "ZL7DX OK1QRV ", "OK1QRV", Some("OK1QRV")),
            (split, "SP9XYZ ", "OK1QRV", Some("OK1QRV")),
            // the station that signs its transmissions is there, whoever calls it
            (
                [(1.0, "5NN 14 "), (8.0, "TU SP5QTH TEST ")],
                "I2QSB ",
                "SP5QTH?",
                Some("SP5QTH?"),
            ),
        ] {
            let mut b = QsoBank::new(ExchangeFormat::RstAny, "SP9XYZ");
            b.set_collect_channels(true);
            b.set_channel_freq(0, 1450.0);
            for (t, text) in heard {
                over_bank(&mut b, 0, t, text);
            }
            // the labels one second and two seconds after the end of a call that began at `t`
            let calls = |b: &mut QsoBank, mut t: f64, text: &str| {
                for token in encode(text.trim_end()).unwrap().into_iter().chain([SPACE]) {
                    b.push(0, &DecodedChar::new(token, t, 0.9));
                    t += 0.1;
                }
                [1.0, 2.0].map(|pause| {
                    b.tick(t + pause);
                    b.channel_label(0, None, None)
                })
            };
            let want = [Some(during), after].map(|l| l.map(str::to_string));
            assert_eq!(calls(&mut b, 20.0, next), want, "{heard:?} {next}");
            if after.is_none() {
                // the station that was worked does not come back with the next calls, each a little sooner than a transmission ends
                for (t, again) in [(22.8, "I2QSB "), (25.6, "F6QTH "), (28.4, "I2QSB ")] {
                    assert_eq!(calls(&mut b, t, again), [None, None], "{heard:?} {t}");
                }
                let answer = calls(&mut b, 33.0, "TU 5NN TU ZL7DX ");
                assert_eq!(answer[1].as_deref(), Some("I2QSB"), "{heard:?}");
            }
        }
    }

    #[test]
    fn a_callsign_that_was_signed_once_is_doubtful_also_after_a_step_of_the_tuning() {
        // the UX review of T39.36: the arrows took the `?` away, though the callsign had been read once
        for (text, want) in [
            ("TU SP5QTH TEST ", "SP5QTH?"),
            (
                "TU SP5QTH TEST OK1QRV OK1QRV 5NN 14 5NN 15 TU SP5QTH TEST ",
                "SP5QTH",
            ),
        ] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            b.set_channel_freq(0, 600.0);
            feed_bank(&mut b, 0, 1.0, text);
            let label = |b: &QsoBank, channel: u32| b.channel_label(channel, None, None);
            assert_eq!(label(&b, 0).as_deref(), Some(want));
            b.tune_signal(10.0, 10.0);
            b.end_channel(0);
            b.set_channel_freq(1, 610.0);
            assert_eq!(label(&b, 1).as_deref(), Some(want), "a step");
            over_bank(&mut b, 1, 40.0, "OK1QRV 5NN 14 ");
            assert_eq!(label(&b, 1).as_deref(), Some(want), "and the next word");
            // a click elsewhere and back: one `?`, whatever it was
            b.leave_signal();
            b.end_channel(1);
            b.set_channel_freq(2, 610.0);
            assert_eq!(label(&b, 2).as_deref(), Some("SP5QTH?"), "back");
        }
    }

    #[test]
    fn a_new_session_counts_its_channels_below_the_old_numbers() {
        // the review of T39.36: the new channels had lower numbers than an old one, and after a click they counted as left
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_channel_freq(9, 900.0);
        let mut b = b.fresh();
        b.set_collect_channels(true);
        b.forget_tones();
        b.leave_signal();
        b.set_channel_freq(4, 600.0);
        feed_bank(&mut b, 4, 10.0, "CQ TEST K1QRZ TEST ");
        // a step of the arrows: the same station, with no `?`
        b.tune_signal(10.0, 10.0);
        b.end_channel(4);
        b.set_channel_freq(5, 610.0);
        assert_eq!(b.channel_label(5, None, None).as_deref(), Some("CQ K1QRZ"));
    }

    #[test]
    fn a_station_is_labelled_by_its_callsign_and_cq_only_when_known() {
        let area = |call: Option<&str>| Area {
            call: call.map(str::to_string),
            ..Area::default()
        };
        let label = |run, caller| {
            Areas {
                run: area(run),
                caller: area(caller),
            }
            .label()
        };
        assert_eq!(
            label(Some("SP5XYZ"), Some("DL1A")).as_deref(),
            Some("CQ SP5XYZ")
        );
        assert_eq!(label(None, Some("DL1A")).as_deref(), Some("DL1A"));
        assert_eq!(
            label(Some("SP?XYZ"), None),
            None,
            "a callsign with ? is not known"
        );
        assert_eq!(label(Some("?"), Some("S5?")), None);
        assert_eq!(label(None, None), None);
        // and while the station that runs has no name, nobody has one
        for run in ["?", "SP?XYZ", ""] {
            assert_eq!(label(Some(run), Some("DL1A")), None, "{run:?}");
        }
        assert_eq!(
            label(Some("SP5XYZ"), Some("DL?A")).as_deref(),
            Some("CQ SP5XYZ")
        );
    }

    #[test]
    fn a_callsign_heard_before_the_operator_tuned_away_comes_back_with_a_question_mark() {
        // the UX review of T39.36: a click on another station and back showed the frequency until the next CQ, 10 to 30 s
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
        let label = |b: &QsoBank, channel: u32| b.channel_label(channel, None, None);
        assert_eq!(label(&b, 0).as_deref(), Some("CQ DL5QSL"));
        // the click on another station, 11 s
        let click = |b: &mut QsoBank, old: u32, hz: f64| {
            b.leave_signal();
            b.end_channel(old);
            b.set_channel_freq(old + 1, hz);
        };
        click(&mut b, 0, 1000.0);
        assert_eq!(label(&b, 1), None, "nothing was heard there");
        feed_bank(&mut b, 1, 15.0, "CQ TEST K1QRZ TEST ");
        assert_eq!(label(&b, 1).as_deref(), Some("CQ K1QRZ"));
        // and back, 25 s: at once, with a question mark, also after its next words, until a callsign is read
        click(&mut b, 1, 610.0);
        assert_eq!(label(&b, 2).as_deref(), Some("CQ DL5QSL?"), "10 Hz away");
        feed_bank(&mut b, 2, 26.0, "TEST ");
        assert_eq!(label(&b, 2).as_deref(), Some("CQ DL5QSL?"));
        feed_bank(&mut b, 2, 37.0, "CQ TEST DL5QSL TEST ");
        assert_eq!(label(&b, 2).as_deref(), Some("CQ DL5QSL"), "read again");
        // the knob was turned: another station near the old tone says its callsign
        click(&mut b, 2, 1015.0);
        assert_eq!(label(&b, 3).as_deref(), Some("CQ K1QRZ?"));
        feed_bank(&mut b, 3, 50.0, "CQ TEST OH2QTH TEST ");
        assert_eq!(label(&b, 3).as_deref(), Some("CQ OH2QTH"));
        // the nearest tone counts, and the newest callsign on the same tone; 21 Hz is another station
        click(&mut b, 3, 1010.0);
        assert_eq!(label(&b, 4).as_deref(), Some("CQ OH2QTH?"));
        click(&mut b, 4, 1015.0);
        click(&mut b, 5, 631.0);
        assert_eq!(label(&b, 6), None, "21 Hz from the last tone of DL5QSL");
        // a click that hears nothing does not make the memory longer: 60 s after the station was left, at 47 s, it is gone
        for (channel, hz) in [(6, 1000.0), (7, 610.0)] {
            click(&mut b, channel, hz);
        }
        assert_eq!(label(&b, 8).as_deref(), Some("CQ DL5QSL?"));
        b.tick(47.0 + CLOSED_KEEP_S);
        assert_eq!(label(&b, 8).as_deref(), Some("CQ DL5QSL?"));
        b.tick(49.0 + CLOSED_KEEP_S);
        assert_eq!(label(&b, 8), None);
    }

    #[test]
    fn nothing_heard_before_the_radio_went_elsewhere_names_a_tone_there() {
        // `Ctrl+Enter` (FUNC2.7) brings another station to the very tone of the one before
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
        let label = |b: &QsoBank, channel: u32| b.channel_label(channel, None, None);
        let mut cleared = b.fresh();
        for bank in [&mut b, &mut cleared] {
            bank.leave_place();
            // the last status from before the jump comes after it
            bank.set_channel_freq(0, 600.0);
            bank.end_channel(0);
            bank.set_channel_freq(1, 600.0);
        }
        assert_eq!(label(&b, 1), None);
        feed_bank(&mut b, 1, 15.0, "TEST ");
        assert_eq!(label(&b, 1), None, "after a word of the new station");
        feed_bank(&mut b, 1, 20.0, "CQ TEST K1QRZ TEST ");
        assert_eq!(label(&b, 1).as_deref(), Some("CQ K1QRZ"));
        // the memory of the new place works as ever: a click elsewhere and back
        for (channel, hz, want) in [(2, 1000.0, None), (3, 605.0, Some("CQ K1QRZ?"))] {
            b.leave_signal();
            b.end_channel(channel - 1);
            b.set_channel_freq(channel, hz);
            assert_eq!(label(&b, channel).as_deref(), want, "{hz} Hz");
        }
        // Clear, the jump, undo: the station of before it does not come back
        let mut old = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        old.set_collect_channels(true);
        old.set_channel_freq(0, 600.0);
        feed_bank(&mut old, 0, 1.0, "CQ TEST DL5QSL TEST ");
        cleared.take_back(old);
        cleared.end_channel(0);
        assert_eq!(label(&cleared, 1), None);
    }

    #[test]
    fn the_callsigns_go_with_the_band_when_the_dial_of_the_radio_is_turned() {
        // the UX review of T39.36: the program listens to the tone it did, and the callsign of the station before stood there for 30 s
        let label = |b: &QsoBank, channel: u32| b.channel_label(channel, None, None);
        let turn =
            |b: &mut QsoBank, hz: f64, tone: f64| b.turn_dial(hz, Some(tone), 200.0..=3500.0);
        // the engine closes the channel at the tone and opens the next one there
        let anew = |b: &mut QsoBank, old: u32| {
            b.end_channel(old);
            b.open_channel(old + 1, 600.0)
        };
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.open_channel(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL TEST ");
        // the engine follows the station a part of the way
        turn(&mut b, 12.0, 600.0);
        b.set_channel_freq(0, 611.0);
        turn(&mut b, 8.0, 600.0);
        assert_eq!(label(&b, 0).as_deref(), Some("CQ DL5QSL"));
        // further away: another station is at the tone, and it has no callsign until it says one
        turn(&mut b, 181.0, 600.0);
        assert!(anew(&mut b, 0), "another station");
        assert_eq!(label(&b, 1), None);
        feed_bank(&mut b, 1, 15.0, "CQ TEST K1QRZ TEST ");
        assert_eq!(label(&b, 1).as_deref(), Some("CQ K1QRZ"));
        // a look at an empty place next to it: that channel stays at the tone while the dial goes on, and leaves nothing behind
        turn(&mut b, 150.0, 600.0);
        assert!(anew(&mut b, 1));
        turn(&mut b, 50.0, 600.0);
        assert!(!anew(&mut b, 2), "nobody was at the tone");
        assert_eq!(label(&b, 3), None);
        // back at the same place of the band: the station that was heard there, with no `?`, for the radio says where it is
        turn(&mut b, -400.0, 600.0);
        assert!(!anew(&mut b, 3));
        assert_eq!(label(&b, 4).as_deref(), Some("CQ DL5QSL"));
        feed_bank(&mut b, 4, 25.0, "TEST ");
        assert_eq!(label(&b, 4).as_deref(), Some("CQ DL5QSL"));
        // the wheel took the tone 15 Hz up, the dial brings the station there: both together are no way at all
        b.tune_signal(15.0, 15.0);
        b.end_channel(4);
        b.open_channel(5, 615.0);
        turn(&mut b, 15.0, 615.0);
        assert_eq!(label(&b, 5).as_deref(), Some("CQ DL5QSL"));
        b.tune_signal(15.0, 15.0);
        b.end_channel(5);
        b.open_channel(6, 630.0);
        assert_eq!(label(&b, 6).as_deref(), Some("CQ DL5QSL"));
        // a way that is no number changes nothing
        turn(&mut b, f64::NAN, 630.0);
        assert_eq!(label(&b, 6).as_deref(), Some("CQ DL5QSL"));
        // with many signals each one goes with its station, and a channel nobody was heard on yet too
        b.pick_signal();
        b.set_channel_freq(7, 1400.0);
        b.turn_dial(-30.0, None, 200.0..=3500.0);
        assert!(!b.open_channel(8, 1370.0) && !b.open_channel(9, 585.0));
        assert_eq!(b.freqs.get(&7).map(|f| f.round()), Some(1370.0));
        assert_eq!(label(&b, 9).as_deref(), Some("CQ DL5QSL"));
    }

    #[test]
    fn the_card_is_empty_only_when_the_dial_brought_another_station_to_the_tone() {
        // the second review of the dial: the exchange was lost when a station was only brought to the tone
        let on_card = |b: &QsoBank| b.areas(None).run.call;
        // (the station is heard at, the dial, the engine opens the next channel at, another station)
        for (heard, turns, next, other) in [
            (680.0, vec![-40.0, -41.0], 600.0, false),
            (600.0, vec![-90.0], 640.0, true),
            (600.0, vec![-50.0, -60.0], 600.0, true),
            (600.0, vec![-50.0, 50.0], 640.0, false),
            // the engine changes to a neighbour by itself: a caller in the same QSO
            (600.0, vec![], 640.0, false),
            (665.0, vec![-65.0], 640.0, false),
        ] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_engine(CardEngine::Automaton);
            b.set_collect_channels(true);
            assert!(!b.open_channel(0, heard));
            feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
            assert_eq!(on_card(&b).as_deref(), Some("DL5QSL"));
            let mut cleared = b.fresh();
            let mut tuned = b.clone();
            for bank in [&mut b, &mut cleared, &mut tuned] {
                for hz in &turns {
                    bank.turn_dial(*hz, Some(600.0), 200.0..=3500.0);
                }
            }
            b.end_channel(0);
            let case = format!("{heard} {turns:?} {next}");
            assert_eq!(b.open_channel(1, next), other, "{case}");
            assert_eq!(on_card(&b).is_none(), other, "{case}");
            assert!(!b.open_channel(2, next + 100.0), "once");
            // a click after the turn chose the station itself: its caller has emptied the card
            tuned.tune_signal(30.0, 0.0);
            assert!(!tuned.open_channel(1, next + 30.0), "{case}");
            // undo of a Clear: the turn since then still holds
            let mut undone = cleared;
            undone.take_back(tuned);
            assert!(on_card(&undone).is_some());
        }
    }

    /// T67.33c: a tuning in the window to another station hides the card, and it begins anew with the first letter there. The card of a station that can still be
    /// the one that is heard stays: a click on it, a drift, a retune of a few tens of Hz, a way back before anything was read.
    #[test]
    fn the_card_is_of_the_station_that_was_tuned_to() {
        // (what the receiver follows, the tunings and turns of the dial, the card stays)
        type Move = (char, f64);
        let cases: [(f64, &[Move], bool); 12] = [
            (100.0, &[('t', 0.0)], true),
            (100.0, &[('t', 40.0)], true),
            (100.0, &[('t', -90.0)], true),
            (100.0, &[('t', 300.0)], false),
            (100.0, &[('t', 60.0), ('t', 60.0)], false),
            (100.0, &[('t', 300.0), ('t', -290.0)], true),
            (300.0, &[('t', 250.0)], true),
            (10.0, &[('t', 90.0)], true),
            // the station went along with the band, and the click followed it there
            (100.0, &[('d', 300.0), ('t', 300.0)], true),
            (100.0, &[('d', 300.0), ('t', 0.0)], false),
            // the engine follows the station that drifts, and the click is where it is now
            (100.0, &[('a', 200.0), ('t', 200.0)], true),
            (100.0, &[('a', 200.0), ('t', 0.0)], false),
        ];
        for engine in [CardEngine::Legacy, CardEngine::Shadow] {
            for (follows, moves, stays) in cases {
                let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
                b.set_engine(engine);
                b.set_collect_channels(true);
                b.open_channel(0, 600.0);
                feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
                feed_bank(&mut b, 0, 9.0, "S52AB 5NN 14 ");
                let run = |b: &QsoBank| b.areas(None).run.call;
                assert_eq!(run(&b).as_deref(), Some("DL5QSL"));
                let (mut tone, mut channel) = (600.0, 0);
                for (what, hz) in moves {
                    match what {
                        'd' => b.shift_freqs(*hz, 200.0..=3500.0),
                        'a' => b.set_channel_freq(channel, tone + hz),
                        _ => {
                            tone += hz;
                            b.tune_to(tone, follows);
                            b.tune_signal(*hz, 0.0);
                            // what the channel of the station still held
                            if channel == 0 {
                                b.push(0, &DecodedChar::new(5, 20.0, 1.0));
                            }
                            b.end_channel(channel);
                            channel += 1;
                            b.open_channel(channel, tone);
                        }
                    }
                }
                let case = format!("{follows} {moves:?}");
                assert_eq!(run(&b).is_some(), stays, "{case}");
                assert_eq!(b.view(None).is_some(), stays, "{case}");
                // what the hidden card had is on the list at once, and what the card shows is not
                let listed = b.previous(5, None);
                let copied = listed.iter().filter(|v| v.field.is_some()).count();
                assert_eq!(copied, usize::from(!stays), "{case} {engine:?}");
                // a space alone is no text; the first letter of the other station begins its card, and the exchange before is on the list
                b.push(channel, &DecodedChar::new(SPACE, 30.0, 1.0));
                assert_eq!(run(&b).is_some(), stays, "{case}");
                feed_bank(&mut b, channel, 31.0, "E ");
                if !stays {
                    assert!(run(&b).is_none() && b.view(None).is_none(), "{case}");
                    let listed = b.previous(5, None);
                    assert!(listed.iter().any(|v| v.field.is_some()), "{case}");
                }
                feed_bank(&mut b, channel, 45.0, "CQ TEST OK1QRV OK1QRV TEST ");
                assert_eq!(run(&b).as_deref(), Some("OK1QRV"), "{case}");
            }
        }
    }

    /// T67.33c: with many signals the one card has the last exchange of any of them, and after a click on one it was there as that station's.
    #[test]
    fn one_signal_picked_from_many_begins_its_card() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.pick_signal();
        b.open_channel(0, 600.0);
        b.open_channel(1, 900.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
        feed_bank(&mut b, 1, 9.0, "CQ TEST OK1QRV OK1QRV TEST ");
        feed_bank(&mut b, 1, 16.0, "S52AB 5NN 15 ");
        assert_eq!(b.areas(None).run.call.as_deref(), Some("OK1QRV"));
        // a click on the first one; both channels give what they still held, and close
        b.pick_signal();
        assert_eq!(b.areas(None), Areas::default());
        for c in [0, 1] {
            b.push(c, &DecodedChar::new(5, 20.0, 1.0));
            b.end_channel(c);
        }
        assert_eq!(b.areas(None), Areas::default());
        let listed = b.previous(5, None);
        assert!(listed.iter().any(|v| v.field.as_deref() == Some("15")));
        b.open_channel(2, 600.0);
        assert_eq!(b.areas(None), Areas::default());
        feed_bank(&mut b, 2, 25.0, "CQ TEST DL5QSL DL5QSL TEST ");
        assert_eq!(b.areas(None).run.call.as_deref(), Some("DL5QSL"));
    }

    /// The same when the last letter came from the very signal that is picked: the caller and the number on the card are those of the other one.
    #[test]
    fn the_signal_picked_from_many_does_not_get_the_caller_of_another_one() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.open_channel(0, 600.0);
        b.open_channel(1, 900.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
        feed_bank(&mut b, 0, 9.0, "S52AB 5NN 14 ");
        feed_bank(&mut b, 0, 15.0, "5NN 15 ");
        feed_bank(&mut b, 1, 20.0, "CQ TEST OK1QRV OK1QRV TEST ");
        // twice: back to many and a pick again, with nothing heard in between
        for _ in 0..2 {
            b.pick_signal();
        }
        b.end_channel(0);
        b.end_channel(1);
        b.open_channel(2, 900.0);
        assert_eq!(b.areas(None), Areas::default());
        feed_bank(&mut b, 2, 30.0, "CQ TEST OK1QRV OK1QRV TEST ");
        let areas = b.areas(None);
        assert_eq!(areas.run.call.as_deref(), Some("OK1QRV"));
        assert_eq!(areas.caller, Area::default());
    }

    /// Two exchanges without a longer pause between them begin in one paragraph: both are on the list of the hidden card.
    #[test]
    fn a_hidden_card_lists_both_exchanges_of_one_paragraph() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.open_channel(0, 600.0);
        // `feed_bank` would end every over with ten seconds of nothing
        let mut t = 1.0;
        for text in ["CQ TEST DL5QSL DL5QSL ", "S52AB 5NN 14 ", "5NN 15 "] {
            let mut tokens = encode(text.trim_end()).unwrap();
            tokens.push(SPACE);
            for token in tokens {
                b.push(0, &DecodedChar::new(token, t, 0.9));
                t += 0.1;
            }
            t += 1.8;
            b.tick(t);
        }
        b.tune_to(900.0, 100.0);
        assert_eq!(b.areas(None), Areas::default());
        let list = b.previous(5, None);
        let fields: Vec<_> = list.iter().filter_map(|v| v.field.as_deref()).collect();
        assert_eq!(fields, ["14", "15"], "{list:?}");
    }

    /// The same with the undo of a Clear: a station that was left since then stays left. And with the radio on another band: nobody from before is there.
    #[test]
    fn a_station_that_was_left_since_a_clear_does_not_come_back_with_the_undo() {
        for (left, letters) in [(false, false), (true, false), (true, true)] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            b.open_channel(0, 600.0);
            feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
            feed_bank(&mut b, 0, 9.0, "S52AB 5NN 14 ");
            let before = b.clone();
            b = b.fresh();
            if left {
                b.tune_to(1000.0, 100.0);
                b.end_channel(0);
                b.open_channel(1, 1000.0);
            }
            if letters {
                feed_bank(&mut b, 1, 30.0, "E ");
            }
            b.take_back(before);
            assert_eq!(b.areas(None).run.call.is_none(), left, "{letters}");
        }
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.open_channel(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
        b.leave_place();
        assert!(b.areas(None).run.call.is_some(), "it can be there still");
        b.leave_card();
        b.end_channel(0);
        assert!(b.areas(None).run.call.is_some(), "until there is another");
        b.open_channel(1, 600.0);
        assert!(b.areas(None).run.call.is_none());
    }

    /// T67.38c: with the number of the next contact in the row of the run station, the row of the caller held the callsign and the number of the one before.
    #[test]
    fn the_caller_of_the_contact_before_goes_when_the_next_one_begins() {
        for own in ["", "DL5QSL"] {
            let mut b = QsoBank::new(ExchangeFormat::RstSerial, own);
            let caller = |b: &QsoBank| b.areas(None).caller;
            feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
            feed_bank(&mut b, 0, 10.0, "S52AB 5NN 123 ");
            feed_bank(&mut b, 0, 17.0, "5NN 044 044 ");
            // he asks, and the number is sent again: the same contact
            feed_bank(&mut b, 0, 24.0, "NR AGN ");
            feed_bank(&mut b, 0, 30.0, "5NN 044 ");
            let of_first = caller(&b);
            assert_eq!(of_first.call.as_deref(), Some("S52AB"), "{own}");
            // thanks and a CQ leave the contact on the card for the log
            feed_bank(&mut b, 0, 36.0, "TU DL5QSL TEST ");
            assert_eq!(caller(&b).call, of_first.call, "{own}");
            // the next caller, whose callsign is one letter off
            feed_bank(&mut b, 0, 43.0, "S52AC ");
            assert_eq!(caller(&b).call, of_first.call, "{own}");
            feed_bank(&mut b, 0, 50.0, "S52AC 5NN 124 ");
            let to_come = caller(&b);
            assert_eq!(to_come.call.as_deref(), Some("S52AC"), "{own}");
            assert!(to_come.exchange.is_none(), "{own}");
        }
    }

    /// T67.33c: a card that is hidden, because the operator or the dial left its station, has no roles to swap; and a swap ends with the station.
    #[test]
    fn a_hidden_card_has_nothing_to_swap() {
        for (dial, swap_before) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            b.set_collect_channels(true);
            b.open_channel(0, 600.0);
            feed_bank(&mut b, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
            feed_bank(&mut b, 0, 9.0, "S52AB 5NN 14 ");
            assert!(b.can_swap());
            if swap_before {
                b.swap_roles(None);
            }
            let shown = b.areas(None);
            match dial {
                true => b.turn_dial(-300.0, Some(600.0), 200.0..=3500.0),
                false => b.tune_to(1000.0, 100.0),
            }
            b.end_channel(0);
            let case = format!("{dial} {swap_before}");
            assert!(!b.can_swap() && !b.roles_swapped(), "{case}");
            b.swap_roles(None);
            // the way back shows the card as it was
            let mut back = b.clone();
            match dial {
                true => back.turn_dial(300.0, Some(600.0), 200.0..=3500.0),
                false => back.tune_to(600.0, 100.0),
            }
            back.open_channel(1, 600.0);
            assert_eq!(back.areas(None), shown, "{case}");
            assert_eq!(back.roles_swapped(), swap_before, "{case}");
            // the next station begins without a swap
            let tone = if dial { 600.0 } else { 1000.0 };
            b.open_channel(1, tone);
            feed_bank(&mut b, 1, 30.0, "CQ TEST OK1QRV OK1QRV TEST ");
            assert!(!b.roles_swapped(), "{case}");
            assert_eq!(b.areas(None).run.call.as_deref(), Some("OK1QRV"));
        }
    }

    #[test]
    fn the_other_way_round_the_callsigns_are_mirrored() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        for (channel, hz, text) in [
            (0, 900.0, "CQ TEST DL5QSL TEST "),
            (1, 600.0, "CQ TEST K1QRZ TEST "),
        ] {
            b.set_channel_freq(channel, hz);
            feed_bank(&mut b, channel, 1.0, text);
        }
        b.end_channel(0);
        b.mirror_freqs(f64::NAN);
        b.mirror_freqs(1204.0);
        let label = |b: &QsoBank, channel: u32| b.channel_label(channel, None, None);
        assert_eq!(label(&b, 1).as_deref(), Some("CQ K1QRZ"));
        b.end_channel(1);
        for (channel, hz, want) in [
            (2, 304.0, Some("CQ DL5QSL")),
            (3, 900.0, None),
            (4, 604.0, Some("CQ K1QRZ")),
        ] {
            b.set_channel_freq(channel, hz);
            assert_eq!(label(&b, channel).as_deref(), want, "{hz} Hz");
        }
    }

    #[test]
    fn the_dx_station_is_named_where_it_was_heard_and_nobody_else_runs() {
        // the UX review of T66.7: in a pile-up joined late the DX station does not call CQ, and its tone had the callsign of the station it works
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 600.0);
        over_bank(&mut b, 0, 1.0, "SP9QSO 5NN ");
        over_bank(&mut b, 0, 15.0, "TU ZL7DX ");
        over_bank(&mut b, 0, 29.0, "DL5QSL 5NN ");
        let label = |b: &QsoBank, channel: u32, dx| b.channel_label(channel, None, dx);
        assert_eq!(label(&b, 0, None), None, "the card alone does not know it");
        assert_eq!(label(&b, 0, Some(("ZL7DX", 0))).as_deref(), Some("ZL7DX"));
        assert_eq!(label(&b, 0, Some(("ZL7DX", 7))), None, "heard elsewhere");
        // the station comes back on a new channel after a pause: the same station (RC-4)
        b.end_channel(0);
        b.set_channel_freq(1, 604.0);
        let dx = Some(("ZL7DX", 0));
        assert_eq!(label(&b, 1, dx).as_deref(), Some("ZL7DX"));
        over_bank(&mut b, 1, 50.0, "F6QTH 5NN ");
        assert_eq!(label(&b, 1, dx).as_deref(), Some("ZL7DX"));
        // a click away and back: with a question mark until it is heard again
        for (old, hz) in [(1, 1580.0), (2, 600.0)] {
            b.leave_signal();
            b.end_channel(old);
            b.set_channel_freq(old + 1, hz);
        }
        assert_eq!(label(&b, 3, dx).as_deref(), Some("ZL7DX?"));
        // another station calls CQ on that channel now
        over_bank(&mut b, 3, 70.0, "CQ TEST DL1ABC ");
        let dx = Some(("ZL7DX", 3));
        assert_eq!(label(&b, 3, dx).as_deref(), Some("CQ DL1ABC"));
    }

    #[test]
    fn the_tone_of_callers_that_thank_the_dx_station_has_not_its_callsign() {
        // seen on the page in a mix of a pile-up: `DX CQ ZL7DX` and the green sign at the tone where two callers had thanked it in turn
        // (a caller whose callsign was read names its tone)
        for (callers, caller, by_the_card) in [
            (
                vec!["DL5QSL ", "R 5NN TU ZL7DX ", "I2QSB ", "TU 5NN TU ZL7DX "],
                Some("I2QSB"),
                Some("CQ ZL7DX"),
            ),
            (vec!["TU ZL7DX ", "TU ZL7DX "], None, Some("CQ ZL7DX")),
            // the thanks of one caller are no callsign sent alone before the report of the next one
            (vec!["R 5NN TU ZL7DX ", "5NN TU ZL7DX "], None, None),
            // nor is the callsign of the DX station, sent alone or signed where it was before
            (vec!["ZL7DX ", "R 5NN "], None, Some("ZL7DX")),
            (vec!["TU ZL7DX UP "], None, Some("ZL7DX?")),
        ] {
            let mut b = QsoBank::new(ExchangeFormat::RstAny, "SP9XYZ");
            b.set_collect_channels(true);
            b.set_per_channel(true);
            for (channel, hz) in [(0, 600.0), (1, 1000.0)] {
                b.set_channel_freq(channel, hz);
            }
            over_bank(&mut b, 0, 1.0, "TU ZL7DX UP ");
            for (i, text) in callers.iter().enumerate() {
                over_bank(&mut b, 1, 10.0 + 15.0 * i as f64, text);
            }
            let label = |b: &QsoBank, channel: u32, dx| {
                let areas = b.channel_areas(channel, None).unwrap();
                b.card_label(channel, &areas, dx)
            };
            let dx = Some(("ZL7DX", 0));
            assert_eq!(label(&b, 0, dx).as_deref(), Some("ZL7DX"), "{callers:?}");
            assert_eq!(label(&b, 1, dx).as_deref(), caller, "{callers:?}");
            // where the DX station is not known, or is another one, the card is right
            for other in [None, Some(("OH2BH", 0))] {
                let label = label(&b, 1, other);
                assert_eq!(label.as_deref(), by_the_card, "{callers:?} {other:?}");
            }
            // as when it was heard at that very tone, and after its own `CQ` there
            let label = |b: &QsoBank, dx| label(b, 1, dx).unwrap_or_default();
            let runs = by_the_card.filter(|c| c.starts_with("CQ"));
            assert_eq!(label(&b, Some(("ZL7DX", 1))), runs.unwrap_or("ZL7DX"));
            over_bank(&mut b, 1, 90.0, "CQ ZL7DX ");
            assert_eq!(label(&b, dx), "CQ ZL7DX", "{callers:?}");
        }
    }

    #[test]
    fn the_cards_of_closed_channels_move_with_the_tuning_of_the_radio() {
        // the review of T39.36: a click on G4QRN, then the radio tuned to bring it to 600 Hz, where the card of DL5QSL still lay
        let band = 200.0..=3500.0;
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        for (channel, hz, text) in [
            (0, 600.0, "CQ TEST DL5QSL TEST "),
            (1, 1400.0, "CQ TEST G4QRN TEST "),
        ] {
            b.set_channel_freq(channel, hz);
            feed_bank(&mut b, channel, 1.0, text);
        }
        b.end_channel(0);
        b.end_channel(1);
        b.set_channel_freq(2, 1400.0);
        for still in [0.0, f64::NAN, f64::INFINITY] {
            b.shift_freqs(still, band.clone());
            assert_eq!(run_on(&b, 2).as_deref(), Some("G4QRN"), "{still}");
        }
        b.set_per_channel(true);
        let listed =
            |b: &QsoBank| -> Vec<u32> { b.channel_cards(None).iter().map(|c| c.channel).collect() };
        assert_eq!(listed(&b), [0, 1]);
        b.shift_freqs(-800.0, band.clone());
        assert_eq!(run_on(&b, 2).as_deref(), Some("G4QRN"));
        assert_eq!(listed(&b), [1], "the tone of the other one left the band");
        b.set_channel_freq(2, 600.0); // the engine says the same
        assert_eq!(run_on(&b, 2).as_deref(), Some("G4QRN"));
        b.shift_freqs(700.0, band.clone());
        b.set_channel_freq(3, 600.0);
        assert!(b.channel_areas(3, None).is_none(), "the card is at 1300 Hz");
        b.set_channel_freq(3, 1300.0);
        assert_eq!(run_on(&b, 3).as_deref(), Some("G4QRN"));
        // the radio is back where it was, and the station that was out of the band is there again
        b.shift_freqs(100.0, band);
        b.set_channel_freq(4, 600.0);
        assert_eq!(run_on(&b, 4).as_deref(), Some("DL5QSL"));
        assert_eq!(listed(&b), [0, 1]);
        // they closed at 11 s
        b.tick(12.0 + CLOSED_KEEP_S);
        assert!(run_on(&b, 4).is_none(), "a minute later nobody is known");
    }

    #[test]
    fn a_bank_taken_back_after_a_clear_knows_what_was_tuned_away_from() {
        for (tuned, closed_before) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut old = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
            old.set_collect_channels(true);
            old.set_channel_freq(0, 600.0);
            feed_bank(&mut old, 0, 1.0, "CQ TEST DL5QSL TEST ");
            if closed_before {
                old.end_channel(0);
            }
            // Clear, a click at 610 Hz (from many signals, or on the one signal), undo; the first channel closed before that or in the meantime
            let mut b = old.fresh();
            if tuned {
                b.leave_signal();
            }
            b.end_channel(0);
            b.set_channel_freq(1, 610.0);
            b.take_back(old);
            if !closed_before {
                b.end_channel(0);
            }
            let want = (!tuned).then_some("DL5QSL");
            let case = format!("tuned: {tuned}, closed before the clear: {closed_before}");
            assert_eq!(run_on(&b, 1).as_deref(), want, "{case}");
        }
    }

    #[test]
    fn a_swap_on_the_one_card_holds_for_the_channel_only_while_the_card_shows_its_stations() {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_collect_channels(true);
        b.set_channel_freq(0, 600.0);
        feed_bank(&mut b, 0, 1.0, "CQ TEST DL1ABC TEST ");
        feed_bank(&mut b, 0, 6.0, "S52AB 5NN 15 ");
        assert_eq!(run_on(&b, 0).as_deref(), Some("DL1ABC"));
        b.swap_roles(None);
        assert_eq!(b.channel_areas(0, None), Some(b.areas(None)));
        assert_eq!(run_on(&b, 0).as_deref(), Some("S52AB"), "the swapped roles");
        // the tuning moves to another tone, where no callsign was heard yet: the card still shows the swapped QSO, the channel does not
        b.set_channel_freq(1, 900.0);
        feed_bank(&mut b, 1, 17.0, "TEST ");
        assert!(b.roles_swapped());
        assert_eq!(run_on(&b, 1), None);
    }

    #[test]
    fn a_channel_that_took_over_a_card_lists_the_ids_it_was() {
        // RC5-6: `was` is the list of older ids whose card the channel took over
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_per_channel(true);
        b.set_channel_freq(0, 600.0);
        let mut toks = encode("CQ TEST DL1ABC TEST").unwrap();
        toks.push(SPACE);
        for (i, t) in toks.into_iter().enumerate() {
            b.push(0, &DecodedChar::new(t, 1.0 + 0.1 * i as f64, 0.9));
        }
        b.tick(10.0);
        b.end_channel(0);
        assert!(b.was(1).is_empty());
        b.set_channel_freq(1, 603.0);
        b.push(1, &DecodedChar::new(encode("K").unwrap()[0], 30.0, 0.9));
        assert_eq!(b.was(1), [0]);
        assert!(b.was(0).is_empty());
    }

    #[test]
    fn the_selected_card_is_the_pick_else_the_last_speaker_and_a_tie_takes_the_lowest_frequency() {
        // RC-9: one rule for both editions; RU-6: the pick stays, `None` follows
        let say = |b: &mut QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = encode(text).unwrap();
            toks.push(SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                b.push(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        b.set_per_channel(true);
        b.set_channel_freq(0, 900.0);
        b.set_channel_freq(1, 600.0);
        // nobody has an exchange yet: a tie, the lowest frequency (channel 1)
        say(&mut b, 0, 1.0, "CQ TEST K3LR TEST");
        say(&mut b, 1, 2.0, "CQ TEST DL1ABC TEST");
        let cards = b.channel_cards(None);
        assert_eq!(
            cards.iter().map(|c| c.hz).collect::<Vec<_>>(),
            [600.0, 900.0]
        );
        assert_eq!(b.selected_channel(&cards, None), Some(1));
        // channel 0 speaks last: follow goes there, a pick stays where it was put
        say(&mut b, 0, 10.0, "OK1ABC 5NN 14");
        let cards = b.channel_cards(None);
        assert_eq!(b.selected_channel(&cards, None), Some(0));
        assert_eq!(b.selected_channel(&cards, Some(1)), Some(1));
        // a pick that has no card any more falls back to following
        assert_eq!(b.selected_channel(&cards, Some(42)), Some(0));
        assert_eq!(b.selected_channel(&[], None), None);
        // the line of a card: both stations with what they sent (RU-18)
        let row = cards[1].row(&ExchangeFormat::RstZone);
        assert_eq!((row.run.as_str(), row.warn), ("K3LR 14", false), "{row:?}");
        assert_eq!(cards[0].row(&ExchangeFormat::RstZone).run, "DL1ABC");
        // the list under the card is the card's own (RU-7)
        say(&mut b, 0, 20.0, "TU 5NN 15");
        say(&mut b, 0, 30.0, "TU 5NN 15");
        assert!(b.channel_previous(1, 5, None).is_empty());
    }

    /// A run station works two callers; the contact with the first one is logged between them.
    fn logged_bank(engine: CardEngine, per_channel: bool) -> QsoBank {
        let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
        b.set_engine(engine);
        b.set_per_channel(per_channel);
        b.set_channel_freq(0, 700.0);
        say(&mut b, 0.0, "CQ TEST DL1ABC DL1ABC TEST ");
        say(&mut b, 20.0, "G3XYZ 5NN 14 ");
        b
    }

    fn say(b: &mut QsoBank, t0: f64, text: &str) {
        for (i, t) in encode(text.trim_end())
            .unwrap()
            .into_iter()
            .chain([SPACE])
            .enumerate()
        {
            b.push(0, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
        }
        b.tick(t0 + 8.0);
    }

    fn shown(b: &QsoBank) -> Areas {
        match b.channel_cards(None).pop() {
            Some(c) => c.areas,
            None => b.areas(None),
        }
    }

    #[test]
    fn the_next_contact_closes_a_card_that_another_channel_took_over() {
        for engine in [
            CardEngine::Legacy,
            CardEngine::Shadow,
            CardEngine::Automaton,
        ] {
            let mut b = logged_bank(engine, true);
            b.close_logged(Some(0), "1", "G3XYZ", 1);
            b.end_channel(0);
            b.set_channel_freq(1, 702.0);
            for (i, t) in encode("F5ABC 5NN 14").unwrap().into_iter().enumerate() {
                b.push(1, &DecodedChar::new(t, 40.0 + 0.1 * i as f64, 0.9));
            }
            b.push(1, &DecodedChar::new(SPACE, 42.0, 0.9));
            b.tick(48.0);
            assert_eq!(b.was(1), [0]);
            assert!(shown(&b) != Areas::default(), "{engine:?}");
            b.close_logged(Some(1), "2", "F5ABC", 1);
            assert_eq!(shown(&b), Areas::default(), "{engine:?}");
            // the old channel is forgotten, the mark is not
            b.tick(48.0 + 2.0 * CLOSED_KEEP_S);
            assert_eq!(shown(&b), Areas::default(), "{engine:?}");
        }
    }

    /// T67.22: the second opinion comes after the transmission, when the contact can be in the log already, and may have another callsign in the place of the
    /// logged one.
    #[test]
    fn a_logged_contact_knows_the_callsign_that_the_second_opinion_has_in_its_place() {
        let known = |b: &QsoBank| -> Vec<(String, String, Option<String>)> {
            let of = |r: LoggedReading| (r.id.into(), r.call.into(), r.read.map(String::from));
            b.logged_readings().map(of).collect()
        };
        let one = |call: &str, read: Option<&str>| {
            vec![("1".to_string(), call.to_string(), read.map(String::from))]
        };
        const CQ: &str = "CQ TEST DL1ABC DL1ABC TEST ";
        for per_channel in [false, true] {
            let ch = per_channel.then_some(1);
            let mut cq = QsoBank::new(ExchangeFormat::RstZone, "");
            cq.set_per_channel(per_channel);
            cq.open_channel(1, 640.0);
            // the station that calls CQ was worked: its callsign waits for the second opinion too
            let mut run = cq.clone();
            let raw = hear(&mut run, 1, 0.0, "CQ TEST DL1ABK DL1ABK TEST ");
            run.close_logged(ch, "1", "DL1ABK", 0);
            assert_eq!(known(&run), one("DL1ABK", None), "{per_channel}");
            judge(&mut run, 1, &raw, CQ);
            assert_eq!(known(&run), one("DL1ABK", Some("DL1ABC")), "{per_channel}");
            // the logged station is on the card, but in the other place
            let mut moved = cq.clone();
            let first = hear(&mut moved, 1, 0.0, CQ);
            let second = hear(&mut moved, 1, 20.0, "SP9XYZ 5NN 14 ");
            moved.close_logged(ch, "1", "SP9XYZ", 1);
            judge(&mut moved, 1, &first, "CQ TEST SP9XYZ SP9XYZ TEST ");
            judge(&mut moved, 1, &second, "DL1ABC 5NN 14 ");
            let calls = moved.logged_calls(&moved.logged[0]).unwrap().clone();
            assert_eq!(calls, ["SP9XYZ", "DL1ABC"].map(|c| Some(c.to_string())));
            assert_eq!(known(&moved), one("SP9XYZ", None), "{per_channel}");
            // the caller
            let raw = hear(&mut cq, 1, 0.0, CQ);
            judge(&mut cq, 1, &raw, CQ);
            let over = hear(&mut cq, 1, 20.0, "G4XYA 5NN 14 ");
            // with the roles swapped by hand it is looked for where it stood
            let mut swapped = cq.clone();
            swapped.swap_roles(None);
            swapped.close_logged(ch, "1", "G4XYA", 0);
            judge(&mut swapped, 1, &over, "G4XYZ 5NN 14 ");
            let want = one("G4XYA", Some("G4XYZ"));
            assert_eq!(known(&swapped), want, "{per_channel} swapped");
            // another channel takes the card over
            if per_channel {
                let mut b = cq.clone();
                b.close_logged(ch, "1", "G4XYA", 1);
                // the last final text of a channel comes before its end
                judge(&mut b, 1, &over, "G4XYZ 5NN 14 ");
                b.end_channel(1);
                b.open_channel(2, 642.0);
                let next = hear(&mut b, 2, 40.0, "F5ABC 5NN 14 ");
                assert_eq!(b.was(2), [1]);
                judge(&mut b, 2, &next, "F5ABC 5NN 14 ");
                assert_eq!(known(&b), want, "taken over");
            }
            let open = cq.clone();
            cq.close_logged(ch, "1", "G4XYA/P", 1);
            assert_eq!(known(&cq), one("G4XYA/P", None), "{per_channel}");
            for (text, read) in [
                ("G4XYA 5NN 14 ", None),
                ("G4XYZ 5NN 14 ", Some("G4XYZ")),
                ("G4X?A 5NN 14 ", None),
            ] {
                let mut b = cq.clone();
                judge(&mut b, 1, &over, text);
                assert_eq!(known(&b), one("G4XYA/P", read), "{per_channel} {text}");
                // the same when the second opinion was there before the contact (T67.24)
                let mut early = open.clone();
                judge(&mut early, 1, &over, text);
                early.close_logged(ch, "1", "G4XYA/P", 1);
                assert_eq!(known(&early), one("G4XYA/P", read), "{per_channel} {text}");
                // the next station changes nothing of it
                let next = hear(&mut b, 1, 40.0, "F5ABC 5NN 14 ");
                judge(&mut b, 1, &next, "F5ABC 5NN 14 ");
                assert_eq!(known(&b), one("G4XYA/P", read), "{per_channel} {text}");
                // another value of the contact is corrected
                b.reopen_logged("1", Some("G4XYA"));
                assert_eq!(known(&b), one("G4XYA/P", read), "{per_channel} {text}");
                b.close_logged(ch, "1", "G4XYA", 1);
                assert_eq!(known(&b), one("G4XYA", read), "{per_channel} {text}");
                // the callsign is corrected: neither reading says anything against the operator
                b.reopen_logged("1", Some("G4XYZ"));
                assert!(known(&b).is_empty(), "{per_channel} {text}");
                b.close_logged(ch, "1", "G4XYZ", 1);
                assert_eq!(known(&b), one("G4XYZ", None), "{per_channel} {text}");
            }
            // the automaton reads no second opinion
            let mut b = cq.clone();
            b.set_engine(CardEngine::Automaton);
            judge(&mut b, 1, &over, "G4XYZ 5NN 14 ");
            assert_eq!(known(&b), one("G4XYA/P", None), "{per_channel}");
        }
    }

    /// The log closes the card of a station, not its label at the trace, also when the operator had swapped the roles on the card.
    #[test]
    fn a_logged_contact_leaves_the_label_at_the_tone() {
        for engine in [
            CardEngine::Legacy,
            CardEngine::Shadow,
            CardEngine::Automaton,
        ] {
            for (per_channel, swapped) in [(false, false), (false, true), (true, false)] {
                let what = format!("{engine:?} {per_channel} {swapped}");
                let mut b = QsoBank::new(ExchangeFormat::RstZone, "");
                b.set_engine(engine);
                b.set_collect_channels(true);
                b.set_per_channel(per_channel);
                b.set_channel_freq(0, 700.0);
                say(&mut b, 0.0, "CQ TEST DL1ABC DL1ABC TEST ");
                say(&mut b, 20.0, "G3XYZ 5NN 14 ");
                if swapped {
                    b.swap_roles(None);
                }
                let label = |b: &QsoBank| match b.channel_cards(None).first() {
                    Some(c) => b.card_label(c.channel, &c.areas, None),
                    None => b.channel_label(0, None, None),
                };
                let before = label(&b);
                let run = if swapped { "G3XYZ" } else { "DL1ABC" };
                assert!(before.as_ref().is_some_and(|l| l.contains(run)), "{what}");
                b.close_logged(
                    per_channel.then_some(0),
                    "1",
                    "G3XYZ",
                    usize::from(!swapped),
                );
                assert_eq!(shown(&b), Areas::default(), "{what}");
                assert_eq!(label(&b), before, "{what}");
            }
        }
    }

    #[test]
    fn a_logged_contact_closes_the_card_until_the_next_exchange_and_keeps_it_in_the_list() {
        for engine in [
            CardEngine::Legacy,
            CardEngine::Shadow,
            CardEngine::Automaton,
        ] {
            for per_channel in [false, true] {
                let what = format!("{engine:?} {per_channel}");
                let ch = per_channel.then_some(0);
                let mut b = logged_bank(engine, per_channel);
                let list = |b: &QsoBank| match ch {
                    Some(c) => b.channel_previous(c, 8, None),
                    None => b.previous(8, None),
                };
                let before = shown(&b);
                assert!(before != Areas::default() && list(&b).is_empty(), "{what}");
                b.close_logged(ch, "1", "G3XYZ", 1);
                assert_eq!(shown(&b), Areas::default(), "{what}");
                assert_eq!(list(&b).len(), 1, "{what}");
                assert_eq!(b.swap_state(None), SwapState::default(), "{what}");
                b.swap_roles(None);
                // the contact is deleted from the log: the card as it was
                let mut again = b.clone();
                again.reopen_logged("2", None);
                assert_eq!(shown(&again), Areas::default(), "{what}");
                // corrected, but not its callsign
                again.reopen_logged("1", Some("G3XYZ/P"));
                assert_eq!(shown(&again), Areas::default(), "{engine:?}");
                again.reopen_logged("1", Some("G3XYA"));
                assert_eq!(shown(&again), before, "{what}");
                let mut all = b.clone();
                all.reopen_all_logged();
                assert_eq!(shown(&all), before, "{what}");
                // the thanks of the same station do not bring the card back, the next exchange does
                say(&mut b, 29.0, "TU ");
                assert_eq!(shown(&b), Areas::default(), "{what}");
                say(&mut b, 40.0, "F5ABC 5NN 14 ");
                let now = shown(&b);
                assert!(now != Areas::default(), "{what}");
                let mut plain = logged_bank(engine, per_channel);
                say(&mut plain, 29.0, "TU ");
                say(&mut plain, 40.0, "F5ABC 5NN 14 ");
                assert_eq!(now.caller, shown(&plain).caller, "{what}");
                assert_eq!(list(&b), list(&plain), "{what}");
                // the contact is saved again while the next exchange runs: that one stays
                for call in [None, Some("G3XYZ")] {
                    b.reopen_logged("1", call);
                    b.close_logged(ch, "1", "G3XYZ", 1);
                    assert_eq!(shown(&b), now, "{what} {call:?}");
                }
                assert!(b.fresh().logged.is_empty());
            }
        }
    }

    /// The caller of a contact calls CQ itself on the frequency afterwards: it is the run station then and not its own caller, and its exchange as a caller is on
    /// the list. RTTY and CW.
    #[test]
    fn a_caller_that_calls_cq_itself_leaves_the_callers_area() {
        let rtty = [
            "CQ TEST DE DL1ABC DL1ABC CQ ",
            "DL1ABC DE S52AB S52AB 599 15 ",
            "S52AB 599 14 TU ",
            "CQ TEST DE S52AB S52AB CQ ",
            "S52AB DE OK1QRV OK1QRV 599 15 ",
        ];
        let cw = [
            "CQ TEST DL1ABC DL1ABC TEST ",
            "S52AB ",
            "S52AB 5NN 14 ",
            "5NN 15 TU DL1ABC TEST ",
            "CQ TEST S52AB S52AB TEST ",
            "OK1QRV 5NN 15 ",
        ];
        for overs in [&rtty[..], &cw[..]] {
            let mut m = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
            let calls = |m: &QsoModel| {
                let a = m.areas(None);
                (a.run.call, a.caller.call)
            };
            let some = |c: &str| Some(c.to_string());
            for (i, text) in overs.iter().enumerate() {
                feed(&mut m, 1.0 + 6.0 * i as f64, text);
                if i + 3 == overs.len() {
                    assert_eq!(calls(&m), (some("DL1ABC"), some("S52AB")), "{overs:?}");
                }
                if i + 2 == overs.len() {
                    assert_eq!(calls(&m), (some("S52AB"), None), "{overs:?}");
                    // also when the answer was lost and the exchange is the current one still
                    let mut lost = QsoModel::new(ExchangeFormat::RstZone, "SP9XYZ");
                    for (k, text) in overs[..=i].iter().enumerate() {
                        if k + 1 != i {
                            feed(&mut lost, 1.0 + 6.0 * k as f64, text);
                        }
                    }
                    assert_eq!(calls(&lost), (some("S52AB"), None), "{overs:?}");
                    if overs == &rtty[..] {
                        let list = lost.previous(5, None);
                        let of_s52 = list.iter().filter(|v| v.field.as_deref() == Some("15"));
                        assert_eq!(of_s52.count(), 1, "{list:?}");
                    }
                    let list = m.previous(5, None);
                    assert!(list.iter().any(|v| v.call == some("S52AB")), "{list:?}");
                }
            }
            assert_eq!(calls(&m), (some("S52AB"), some("OK1QRV")), "{overs:?}");
        }
    }
}
