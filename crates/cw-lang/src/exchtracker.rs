//! The exchange of the last contest QSO, collected from the repeats (T15.17): the report, the
//! field of the chosen format, how many times the field was heard and the other readings. A
//! view only: the tracker changes neither the text nor the log.

use crate::cty::CtyTable;
use crate::exchange::{cut_number, is_report, ExchangeFormat};
use crate::over::OverTracker;
use crate::profile::valid_call;
use crate::rest::RestMeter;
use crate::roles::{Evidence, Role};
use crate::runname::RunNames;
use crate::sender::{
    is_operator_call, may_be_station, same_station, Attribution, SenderRule, CQ_CALL_MEMORY_S,
};
use crate::turns::FastTurns;
use crate::wf_letters::Stamp;
use crate::wordfeed::{ChannelWords, Word};
use crate::words::{is_call_lookalike, PROC_WORDS};
use cw_core::decoder::DecodedChar;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The gap constants live in [`crate::over`] (re-exported here for the users that always had them from this module).
pub use crate::over::{OVER_GAP_S, PARAGRAPH_GAP_S};

/// A report after more than this long (stream seconds) starts a new exchange; a repeat of the
/// field within it is the same exchange.
pub const EXCHANGE_WINDOW_S: f64 = crate::sender::EXCHANGE_WINDOW_S;

/// The exchange as it stands.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExchangeView {
    /// The callsign of the exchange (given from outside, the tracker detects no callsigns).
    pub call: Option<String>,
    /// The report word as received.
    pub report: Option<String>,
    /// The winning value of the field as received.
    pub field: Option<String>,
    /// How many times it was heard.
    pub field_seen: u32,
    /// It was heard so in more than one transmission (T67.45): `128 128` of one hand is one reading.
    pub field_again: bool,
    /// Up to two other values (most heard first, then the newest).
    pub field_alts: Vec<String>,
    /// Stream time of the last word of the exchange.
    pub t_last: f64,
    /// Stream time of the start of the transmission the exchange began in: the time the text shows for its paragraph.
    pub t_start: f64,
    /// Stream time of the start of its first word. Fast stations make no pauses: the exchanges of many contacts are in one paragraph.
    pub t_first: f64,
    /// `Some(false)` when the zone does not fit the sender's country and the evidence for the sender is strong
    /// ([`Evidence::is_strong`]): found by [`QsoModel::view`](crate::qso::QsoModel::view) with a country list.
    pub zone_ok: Option<bool>,
    /// What the zone check found: the zone as sent, the callsign it was attributed to and the zones
    /// of that callsign's country. With `zone_ok == Some(false)` it is a warning; without, the evidence was weak and the
    /// card shows it as a quiet note ([`ExchangeView::zone_hint`]).
    pub zone_note: Option<ZoneNote>,
    /// True when `call` is the sender the text names (`<to> DE <from>`), not just the callsign heard last.
    pub call_is_sender: bool,
    /// What the text has as the sender where `call` is another callsign, that of the list: a correction, or another station one letter away (T67.46d).
    pub read: Option<String>,
    /// The callsign was read so more than once in the contact: no similar one takes its place (T67.46a).
    pub call_repeated: bool,
    /// The card is pinned to the CQ station: this is the
    /// CQ station's exchange, not the last one heard (L7-B2).
    pub pinned: bool,
    /// The role of the sender: the station that runs, a caller, or unknown (`?` on the card).
    pub role: Role,
    /// By what the sender is known; a wrong zone is a warning only when it is strong ([`Evidence::is_strong`]).
    pub evidence: Evidence,
    /// The callsign that stood in front of the report (as received): the station the sender addressed, or `None`.
    pub lead: Option<String>,
    /// The second field of an exchange with two fields after the report (CQ WW RTTY: the state or province after the zone, T52.9), as
    /// received; `None` for every other exchange.
    pub field2: Option<String>,
    /// How many times the second field was heard.
    pub field2_seen: u32,
    /// Up to two other readings of the second field (most heard first, then the newest).
    pub field2_alts: Vec<String>,
}

impl ExchangeView {
    /// The quiet note of a zone that does not fit when the evidence for the sender was too weak for a warning: the callsign
    /// and the zones of its country (`DL1ABC`, `[14]`), `None` otherwise.
    pub fn zone_hint(&self) -> Option<&ZoneNote> {
        self.zone_note
            .as_ref()
            .filter(|_| self.zone_ok != Some(false))
    }

    /// The callsign to show as the sender of the exchange: the callsign when the text names the sender, `?` when it
    /// does not (the callsign that was heard is then the station that was called), `None` before any callsign.
    pub fn sender_text(&self) -> Option<String> {
        match (&self.call, self.call_is_sender) {
            (Some(c), true) => Some(c.clone()),
            (Some(_), false) => Some("?".to_string()),
            (None, _) => None,
        }
    }
}

/// The mismatch of a zone with the country of the callsign it was attributed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneNote {
    /// The zone as sent.
    pub zone: u8,
    /// The callsign the zone was checked against.
    pub call: String,
    /// The zones of that callsign's country.
    pub allowed: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Value {
    text: String,
    seen: u32,
    t: f64,
    /// The transmission in which it was heard first ([`SenderRule::turn_no`]).
    turn: u32,
    /// Another transmission had it too.
    again: bool,
}

/// The readings of a field, most heard first; a tie goes to the newer value.
fn ranked(values: &[Value]) -> Vec<&Value> {
    let mut order: Vec<&Value> = values.iter().collect();
    order.sort_by(|a, b| b.seen.cmp(&a.seen).then(b.t.total_cmp(&a.t)));
    order
}

#[derive(Clone, Debug, Default)]
struct Current {
    call: Option<String>,
    report: Option<String>,
    values: Vec<Value>,
    /// The readings of the second field ([`ExchangeFormat::AllOf`] only, T52.9).
    values2: Vec<Value>,
    awaiting_field: bool,
    last_was_field: bool,
    t_last: f64,
    t_start: f64,
    t_first: f64,
    /// The sender of the exchange (as received), by the rule of [`crate::sender`].
    sender: Option<String>,
    /// The callsign in `sender` was read so more than once in the contact.
    repeated: bool,
    /// The card is pinned to the CQ station and this is its exchange.
    pinned: bool,
    /// The callsign that stood in front of the report (as received): another one in front of the next report is another QSO.
    lead: Option<String>,
    /// The exchange is over (the station was forgotten, [`ExchangeTracker::forget_station`]): the next report is a new one.
    sealed: bool,
    /// The role of the sender and what it is known from.
    role: Role,
    evidence: Evidence,
    /// The last report was attributed to the run station by rule 6 (a repeat after `AGN`, a guess about who asked): a field that
    /// differs from the ones heard is not voted in.
    agn_repeat: bool,
}

impl Current {
    fn view(&self) -> ExchangeView {
        let order = ranked(&self.values);
        let order2 = ranked(&self.values2);
        ExchangeView {
            call: self.call.clone(),
            report: self.report.clone(),
            field: order.first().map(|v| v.text.clone()),
            field_seen: order.first().map_or(0, |v| v.seen),
            field_again: order.first().is_some_and(|v| v.again),
            field_alts: order
                .iter()
                .skip(1)
                .take(2)
                .map(|v| v.text.clone())
                .collect(),
            t_last: self.t_last,
            t_start: self.t_start,
            t_first: self.t_first,
            zone_ok: None,
            zone_note: None,
            call_is_sender: self.sender.is_some(),
            read: self
                .sender
                .clone()
                .filter(|s| self.call.as_ref() != Some(s)),
            call_repeated: self.repeated && self.call == self.sender,
            pinned: self.pinned,
            role: self.role,
            evidence: self.evidence,
            lead: self.lead.clone(),
            field2: order2.first().map(|v| v.text.clone()),
            field2_seen: order2.first().map_or(0, |v| v.seen),
            field2_alts: order2
                .iter()
                .skip(1)
                .take(2)
                .map(|v| v.text.clone())
                .collect(),
        }
    }

    fn vote(&mut self, text: &str, t: f64, turn: u32) {
        vote_in(&mut self.values, text, t, turn);
    }

    fn vote2(&mut self, text: &str, t: f64, turn: u32) {
        vote_in(&mut self.values2, text, t, turn);
    }
}

/// One more hearing of `text` among the readings of a field, in the transmission `turn`.
fn vote_in(values: &mut Vec<Value>, text: &str, t: f64, turn: u32) {
    match values.iter_mut().find(|v| v.text == text) {
        Some(v) => {
            v.seen += 1;
            v.t = t;
            v.again |= v.turn != turn;
        }
        None => values.push(Value {
            text: text.to_string(),
            seen: 1,
            t,
            turn,
            again: false,
        }),
    }
}

/// Collects the exchange of the last QSO of the words of all channels.
#[derive(Clone, Debug)]
pub(crate) struct ExchangeTracker {
    format: ExchangeFormat,
    words: ChannelWords,
    /// The silences between the words of the channels that are open.
    rests: BTreeMap<u32, RestMeter>,
    /// When the decoder stamps a letter; `None`: RTTY, whose letters say nothing of the key.
    stamp: Option<Stamp>,
    cur: Option<Current>,
    call: Option<String>,
    /// Shared with the copies of the tracker: a card that reads its text again ([`crate::reread`]) is copied with each transmission.
    history: Vec<Arc<ExchangeView>>,
    /// Who sent each report (shared with the zone check).
    rule: SenderRule,
    /// The report that the rule needs the number of ([`SenderRule::needs_number`]), until the next word: it is not on the card yet.
    waiting: Option<Waiting>,
    /// The country table ([`ExchangeTracker::set_zones`]).
    zones: Option<Arc<CtyTable>>,
    /// Where the transmission of the last word began (pauses and RTTY line breaks, `crate::over`).
    over: OverTracker,
    /// The own callsign of the operator: a run (the CQ station is the operator) pins nothing.
    own_call: Option<String>,
    /// An exchange of a station other than the CQ station heard while the card is pinned to the CQ station's exchange
    /// (S&P); it is listed with the finished ones and never takes the card.
    side: Option<Current>,
    /// The words that follow a report belong to the side exchange (`true`) or to the card's (`false`).
    on_side: bool,
    /// The latest stream time the tracker knows (the end of the last word or the last tick).
    now_s: f64,
    /// The report of the operator's own over came last: the words that follow (its field) are not collected (decision
    /// 2026-11-30, review loop 8: own overs are left out of the card and the lists).
    skip_own: bool,
    /// The channels that sent characters and have not closed.
    open: Vec<u32>,
    /// When the station was forgotten last (a retune, the last channel closed): what the areas of the card show is newer.
    forgot_at: Option<f64>,
    /// Something was heard after the station was forgotten: only then the exchanges before it leave the areas (the end of a file
    /// or of a signal keeps the last exchange on the card until the next one comes).
    forgot_armed: bool,
    /// The bound of the forgetting before that one, once it was in force: it holds until the new one does.
    forgot_before: Option<f64>,
    /// When the dial was turned fast: a word from then is of no known station ([`crate::turns`]).
    turns: FastTurns,
    /// The run station at the moment the station was forgotten: the run area keeps it until something is heard after that.
    run_before_forget: Option<String>,
    /// The operator ran (the CQ station was the operator) and when last something was heard of that run: the run area keeps
    /// his callsign while the run goes on, however long ago the CQ was (RC-7).
    own_run_t: Option<f64>,
    /// The operator's callsign was heard while another station ran ([`ExchangeTracker::own_contact`]).
    own_contact: Option<OwnContact>,
    /// The line of the last `CQ` (RTTY, T38.6b review 4): `None` when no `CQ` line is open, `Some(false)` while it has no word of
    /// the shape of a callsign, `Some(true)` once it has one (`CQ TEST DL1A,`, the call garbled). A line break after such a line
    /// ends the window even before a `DE`, since the `DE` line is then the caller's.
    cq_line_call: Option<bool>,
    /// The QSOs that ended (a `TU` or a `CQ` heard), see [`ExchangeTracker::qso_ends`].
    qso_ends: u64,
    /// `qso_ends` when the current exchange started (D-5, CR38b-4): a QSO ended after it is the first transmission of the next one.
    exch_ends: u64,
    /// Whether a QSO start was counted since the last exchange or `TU`: a `CQ` after a `CQ` (no exchange between) is the same start.
    qso_open: bool,
    /// The QSOs of the card that started: a `CQ` heard, or the first exchange after a QSO ended (UX38c-1).
    qso_nexts: u64,
    /// The stream times of the last [`QSO_STARTS_KEPT`] starts, oldest first; `qso_next_base` is the number of the first of them.
    qso_next_at: std::collections::VecDeque<f64>,
    qso_next_base: u64,
    /// The callsigns that stood in front of a report as those of the stations that were called, the newest last (at most [`CALLED_KEPT`]).
    called: std::collections::VecDeque<String>,
    /// What the last word may begin or go on with, for `signed`.
    signing: Signing,
    /// The callsign that a station signed its transmission with last, the end of that, and whether it signed the one before with it too
    /// ([`ExchangeTracker::signed`]).
    signed: Option<(String, f64, bool)>,
    /// The callsigns that the station that calls CQ was read with ([`ExchangeTracker::certain_run`]).
    run_names: RunNames,
    /// When the transmission of the last word began, a short rest of the key too, and the last `CQ` in it (without one the same).
    turn_from: (f64, f64),
    /// The last word, if it was the callsign of the station that calls CQ.
    after_run: Option<String>,
    /// What was heard since the callsign in `alone`.
    calling: Calling,
    /// The last callsign that was a transmission of its own, and its end.
    alone: Option<(String, f64)>,
    /// The one before it ([`ExchangeTracker::taken_since`]).
    alone_before: Option<(String, f64)>,
    /// The callsign in `alone` when its station sent the newest report, and the end of that report ([`ExchangeTracker::sent_alone`]).
    reported: Option<(String, f64)>,
}

/// A contact of the operator with the station that runs: his callsign was heard (T67.46a).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OwnContact {
    /// When it was heard first, stream time.
    from_s: f64,
    /// When it was heard last.
    pub last_s: f64,
    /// When another caller was heard after it.
    until_s: Option<f64>,
}

impl OwnContact {
    /// Whether the exchange `v`, whose sender is not known, is the operator's: nobody else called in between.
    pub fn has(&self, v: &ExchangeView) -> bool {
        v.role != Role::Run
            && !v.call_is_sender
            && v.report.is_some()
            && v.t_first > self.from_s
            && self.until_s.is_none_or(|t| v.t_first < t)
    }

    /// Whether the exchange `v` ended before the contact began: it is that of another one.
    pub fn is_after(&self, v: &ExchangeView) -> bool {
        v.t_last < self.from_s
    }
}

/// A report that waits for the word after it.
#[derive(Clone, Debug)]
struct Waiting {
    word: Word,
    /// It begins a paragraph.
    new_paragraph: bool,
    /// The pause before it.
    gap: f64,
}

/// How many callsigns that were only called the tracker keeps ([`ExchangeTracker::only_called`]).
const CALLED_KEPT: usize = 8;
/// So many finished exchanges are kept, four times as many as anyone asks for ([`crate::qso::AREA_SCAN`], [`crate::quiz::SESSION_SCAN`]): the card of a
/// whole band finishes tens of thousands in a contest of two days, and it is copied with each transmission that waits for a second opinion (T67.35).
const HISTORY_KEPT: usize = 256;

/// The words read of a transmission that a station signs with its callsign (`TU SP5QTH TEST`), each with the end of the last one.
#[derive(Clone, Debug, Default)]
enum Signing {
    #[default]
    No,
    /// `TU`.
    Tu(f64),
    /// `TU` and the callsign, once or more.
    Call(String, f64),
}

/// What was heard since a callsign that was a transmission of its own: with it a station calls another one, and its report comes in a later
/// transmission (`DL5QSL`, a pause, `R 5NN 14`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Calling {
    /// Something else.
    #[default]
    No,
    /// Nothing: the callsign is all of its transmission so far.
    Call,
    /// `R`, `TU` or `QSL`, the first words of the transmission of the report.
    Answer,
    /// A report, and no other transmission after it but one more of the kind.
    Report,
}

/// How many QSO start times the tracker keeps (the swap of the operator needs the times of the starts after its own).
const QSO_STARTS_KEPT: usize = 512;

/// The operator's run goes on while a word is heard at least this often (seconds of stream time).
pub const OWN_RUN_MEMORY_S: f64 = 600.0;

/// Whether the callsign the tracker heard (`reading`) may show as the callsign of the sender `from` of an exchange in `role`: it is the
/// same station, and a caller is not shown with the run station's reading (T38.20 step A2: a caller one letter off the run station
/// stays a caller, and the run station's callsign is not shown in the caller's area).
pub(crate) fn shows_as(reading: &str, from: &str, role: Role, run: Option<&str>) -> bool {
    same_station(reading, from) && (role == Role::Run || run != Some(reading))
}

/// The CQ zone (1 to 40) a field as received stands for (`15`, `T5`, `05`), `None` for anything else.
fn zone_of_field(field: &str) -> Option<u8> {
    let digits = expand_cut_numbers(field).unwrap_or_else(|| field.to_string());
    digits
        .trim_start_matches('0')
        .parse::<u8>()
        .ok()
        .filter(|z| (1..=40).contains(z))
}

/// The digit form of a field written with cut numbers (`N` = 9, `T` = 0, `A` = 1, `E` = 5);
/// `None` when it has no cut number or other letters in it.
pub fn expand_cut_numbers(field: &str) -> Option<String> {
    if field.is_empty() || !field.chars().any(|c| "NTAE".contains(c)) {
        return None;
    }
    field
        .chars()
        .map(|c| match c {
            'N' => Some('9'),
            'T' => Some('0'),
            'A' => Some('1'),
            'E' => Some('5'),
            d if d.is_ascii_digit() => Some(d),
            _ => None,
        })
        .collect()
}

/// A numeric format (its field may be written with cut numbers).
pub fn is_numeric_format(f: &ExchangeFormat) -> bool {
    match f {
        ExchangeFormat::RstZone
        | ExchangeFormat::RstPower
        | ExchangeFormat::RstSerial
        | ExchangeFormat::RstItuZone
        | ExchangeFormat::RstAge => true,
        ExchangeFormat::OneOf(v) | ExchangeFormat::AllOf(v) => v.iter().all(is_numeric_format),
        _ => false,
    }
}

/// The field as shown: as received and, for a numeric format with cut numbers, the digits in
/// brackets (`1T (10)`).
pub fn display_field(field: &str, format: &ExchangeFormat) -> String {
    match field_parts(field, format) {
        (d, Some(sent)) => format!("{sent} ({d})"),
        (f, None) => f,
    }
}

/// The field as two parts for a place where the decoded value is the big one: `(value, sent)`. A numeric format with a cut number
/// (`A5`) gives the digits as the value and the form that was sent as `Some("A5")`; any other field is its own value with `None`
/// (RU6-4: the cards draw the digits big and the sent form small, so that the fixed layout holds).
pub fn field_parts(field: &str, format: &ExchangeFormat) -> (String, Option<String>) {
    // an exchange with two fields (T52.9): the first field is the one shown as digits
    let format = format.first_field();
    match is_numeric_format(format)
        .then(|| expand_cut_numbers(field))
        .flatten()
    {
        Some(d) => (d, Some(field.to_string())),
        None => (field.to_string(), None),
    }
}

impl Default for ExchangeTracker {
    fn default() -> Self {
        ExchangeTracker::new(ExchangeFormat::RstAny)
    }
}

impl ExchangeTracker {
    /// A tracker for the exchange format of the contest.
    pub fn new(format: ExchangeFormat) -> Self {
        ExchangeTracker {
            format,
            words: ChannelWords::new(),
            rests: BTreeMap::new(),
            stamp: Some(Stamp::AfterEnd),
            cur: None,
            call: None,
            history: Vec::new(),
            rule: SenderRule::new(),
            waiting: None,
            zones: None,
            now_s: 0.0,
            over: OverTracker::new(),
            own_call: None,
            side: None,
            on_side: false,
            skip_own: false,
            open: Vec::new(),
            forgot_at: None,
            forgot_armed: false,
            forgot_before: None,
            turns: FastTurns::default(),
            run_before_forget: None,
            own_run_t: None,
            own_contact: None,
            cq_line_call: None,
            qso_ends: 0,
            exch_ends: 0,
            qso_open: false,
            qso_nexts: 0,
            qso_next_at: std::collections::VecDeque::new(),
            qso_next_base: 0,
            called: std::collections::VecDeque::new(),
            signing: Signing::No,
            signed: None,
            run_names: RunNames::default(),
            turn_from: (0.0, 0.0),
            after_run: None,
            calling: Calling::No,
            alone: None,
            alone_before: None,
            reported: None,
        }
    }

    /// Makes `c` the current exchange of the card (the one the words go to from now on), counting it as a new exchange.
    fn start_exchange(&mut self, c: Current) {
        self.count_exchange(c.t_start);
        self.cur = Some(c);
    }

    /// Counts a new exchange that starts at `t`. When a QSO ended since the previous exchange started, this exchange is the first
    /// transmission of the next QSO (UX38c-1): the QSO count goes up.
    fn count_exchange(&mut self, t: f64) {
        if self.qso_ends > self.exch_ends {
            self.start_qso(t);
        }
        self.qso_open = false;
        self.exch_ends = self.qso_ends;
    }

    /// A new QSO starts on the card at `t`, unless one was counted since the last exchange or `TU` (CR38c-1).
    fn start_qso(&mut self, t: f64) {
        if self.qso_open {
            return;
        }
        self.qso_open = true;
        self.qso_nexts += 1;
        self.qso_next_at.push_back(t);
        if self.qso_next_at.len() > QSO_STARTS_KEPT {
            self.qso_next_at.pop_front();
            self.qso_next_base += 1;
        }
    }

    /// How many QSOs the card has started (a `CQ` heard, or the first exchange after a QSO ended): the swap of the operator holds
    /// while this number does not change (UX38c-1).
    pub fn qso_nexts(&self) -> u64 {
        self.qso_nexts
    }

    /// The stream time of the `n`-th QSO start (from 0), or `None` before it happened. A start older than the kept ones (more than
    /// [`QSO_STARTS_KEPT`] starts ago) gives `-inf`: it is over.
    pub fn qso_next_at(&self, n: u64) -> Option<f64> {
        if n < self.qso_next_base {
            return Some(f64::NEG_INFINITY);
        }
        let i = usize::try_from(n - self.qso_next_base).ok()?;
        self.qso_next_at.get(i).copied()
    }

    /// How many QSO start times are kept now (the buffer is bounded, CR38c-1). Read by the tests.
    #[cfg(test)]
    pub fn qso_next_buffered(&self) -> usize {
        self.qso_next_at.len()
    }

    /// Forgets the CQ station, the addressee and the sender the text named (a retune, a new file, the last channel closed):
    /// what was heard on another frequency or in another recording names nobody now (L8-a3). The exchange on the card stays
    /// on it until the next report, which is a new exchange; the finished ones stay.
    pub fn forget_station(&mut self) {
        self.read_waiting(None);
        self.run_before_forget = self
            .rule
            .cq_station(self.now_s)
            .map(str::to_string)
            .or_else(|| self.run_before_forget.take().filter(|_| !self.forgot_armed));
        self.rule.reset();
        self.forgot_before = self.forgot_at();
        self.forgot_at = Some(self.now_s);
        self.forgot_armed = false;
        self.own_run_t = None;
        // his contact stays on the card as the exchanges do, and nothing that comes later belongs to it
        if let Some(c) = self.own_contact.as_mut() {
            c.until_s.get_or_insert(self.now_s);
        }
        if let Some(old) = self.side.take() {
            self.finish(old.view());
        }
        if let Some(c) = self.cur.as_mut() {
            c.sealed = true;
        }
        self.on_side = false;
        self.skip_own = false;
        self.over.reset();
    }

    /// The dial of the radio brought another station to the tone (T39.36): nothing of the one before is on the card from now on, not only from the
    /// next word on as after [`ExchangeTracker::forget_station`]. Its exchange is a finished one.
    pub fn next_station(&mut self) {
        self.forget_station();
        if let Some(c) = self.cur.take() {
            self.finish(c.view());
        }
        // not the time of now: the first words of the new station can be older
        let last = self.history.iter().map(|v| v.t_last);
        self.forgot_at = last.chain(self.forgot_before).reduce(f64::max);
        self.forgot_armed = true;
        self.run_before_forget = None;
        self.call = None;
        (self.signing, self.signed) = (Signing::No, None);
        self.run_names.clear();
        (self.calling, self.reported) = (Calling::No, None);
        (self.alone, self.alone_before) = (None, None);
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at `at_s`.
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.turns.note(delta_hz, at_s);
    }

    /// When the dial was turned fast, as told until now.
    pub(crate) fn turns(&self) -> &FastTurns {
        &self.turns
    }

    /// The same turns as another tracker knows of (this one begins in the middle of one).
    pub(crate) fn set_turns(&mut self, turns: FastTurns) {
        self.turns = turns;
    }

    /// The role of `call` at stream time `now_s`: the operator himself, the station that runs, or unknown (a caller is known
    /// only through the exchange it sent, [`ExchangeView::role`]).
    pub fn role_of(&self, call: &str, now_s: f64) -> Role {
        if self.is_own(call) {
            Role::Own
        } else if self
            .rule
            .cq_station(now_s)
            .is_some_and(|c| same_station(c, call))
        {
            Role::Run
        } else {
            Role::Unknown
        }
    }

    /// The run station now (the callsign after `CQ`, or the `TU <CALL>` of rule 5), `None` when nobody is known.
    pub fn run_station(&self) -> Option<&str> {
        self.rule.cq_station(self.now_s)
    }

    /// Whether [`ExchangeTracker::run_station`] is known only from `TU <CALL>` in two transmissions. Two callers on one tone that thank the station
    /// they worked look the same (`TU ZL7DX`).
    pub fn run_by_tu(&self) -> bool {
        self.rule.cq_station_by_tu(self.now_s)
    }

    fn is_own(&self, call: &str) -> bool {
        self.own_call
            .as_deref()
            .is_some_and(|o| is_operator_call(o, call))
    }

    /// The operator's own callsign (empty = none). When the CQ station heard is the operator, the operator runs and the
    /// card follows the callers; otherwise the operator searches and pounces (S&P) and the card stays on the CQ
    /// station's exchange: the exchanges of the stations it works go to the list.
    pub fn set_own_call(&mut self, call: &str) {
        let c = call.trim().to_uppercase();
        self.own_call = (!c.is_empty()).then_some(c);
        self.rule.set_own_call(self.own_call.as_deref());
    }

    /// The own callsign the tracker was given (upper case), if any.
    pub fn own_call(&self) -> Option<&str> {
        self.own_call.as_deref()
    }

    /// When the decoder stamps its letters: by default as the neural decoder does; `None` for RTTY.
    pub fn set_stamp(&mut self, stamp: Option<Stamp>) {
        if stamp != self.stamp {
            self.stamp = stamp;
            self.rests.clear();
        }
    }

    /// See [`ExchangeTracker::set_stamp`].
    pub fn stamp(&self) -> Option<Stamp> {
        self.stamp
    }

    /// The country table: in a contest with CQ zones it tells whose a zone is that both stations of a contact may have sent ([`SenderRule::set_zones`]).
    pub fn set_zones(&mut self, zones: Option<&Arc<CtyTable>>) {
        self.zones = zones.cloned();
        let cq_zones = matches!(self.format, ExchangeFormat::RstZone);
        self.rule.set_zones(zones.filter(|_| cq_zones).cloned());
    }

    /// The country table the tracker was given.
    pub fn zones(&self) -> Option<&Arc<CtyTable>> {
        self.zones.as_ref()
    }

    /// Starts over with another format (the finished exchanges are forgotten, not who was only called); the same format
    /// changes nothing.
    pub fn set_format(&mut self, format: ExchangeFormat) {
        if format != self.format {
            let own = self.own_call.take();
            let called = std::mem::take(&mut self.called);
            let turns = std::mem::take(&mut self.turns);
            let zones = self.zones.take();
            let stamp = self.stamp;
            *self = ExchangeTracker::new(format);
            self.stamp = stamp;
            self.set_zones(zones.as_ref());
            self.called = called;
            self.turns = turns;
            self.own_call = own;
            self.rule.set_own_call(self.own_call.as_deref());
        }
    }

    /// The format.
    pub fn format(&self) -> &ExchangeFormat {
        &self.format
    }

    /// The callsign of the station (the last candidate of the callsign tracker on the channel).
    ///
    /// An exchange whose sender the text names (`<to> DE <from>`) keeps that station: another
    /// callsign heard later (the one that was called) does not replace it; a better reading of the
    /// same station does.
    pub fn set_call(&mut self, text: Option<String>) {
        // the operator's own callsign is never the station of the card
        if text.as_deref().is_some_and(|t| self.is_own(t)) {
            return;
        }
        self.call = text.clone();
        let run = self.run_station().map(str::to_string);
        self.note_repeated();
        if let Some(c) = self.active_mut() {
            match (&c.sender, &text) {
                (Some(from), Some(t)) => {
                    if c.repeated {
                        c.call = c.sender.clone();
                    } else if shows_as(t, from, c.role, run.as_deref()) {
                        c.call = Some(t.clone());
                    }
                }
                _ => c.call = text,
            }
        }
    }

    /// Whether the callsign `call` was read so more than once in the contact of now: a similar one is that of another station (T67.46a).
    pub fn repeated(&self, call: &str) -> bool {
        self.rule.read_again(call)
    }

    /// The same for the sender of the exchange of now, which remembers it: the `TU` ends the contact and not the exchange.
    fn note_repeated(&mut self) {
        let sender = self.active_mut().and_then(|c| c.sender.clone());
        if sender.is_some_and(|s| self.repeated(&s)) {
            if let Some(c) = self.active_mut() {
                c.repeated = true;
            }
        }
    }

    /// The exchange the next words belong to: the side one while one is being collected, else the card's.
    fn active_mut(&mut self) -> Option<&mut Current> {
        if self.on_side && self.side.is_some() {
            self.side.as_mut()
        } else {
            self.cur.as_mut()
        }
    }

    /// The exchange now, with its zone checked against `table` at once (L7-U4): the zone check of the engine runs at the end of
    /// a transmission, seconds after the field is read, and the card would show a wrong zone as a right one until then. Only
    /// what the sender rule and the table say is wrong is marked (the same rule as the engine's check); an exchange that
    /// fits, or whose sender is unknown, stays as it is. Only the CQ zone format is checked.
    pub fn view_checked(&self, table: &crate::cty::CtyTable) -> Option<ExchangeView> {
        self.view().map(|v| self.checked(v, table))
    }

    /// [`previous_last`](Self::previous_last) with each exchange checked like [`view_checked`](Self::view_checked). The card checks the
    /// list itself after its swaps (`QsoModel::previous`); the tests use this.
    #[cfg(test)]
    pub fn previous_last_checked(
        &self,
        n: usize,
        table: &crate::cty::CtyTable,
    ) -> Vec<ExchangeView> {
        self.previous_last(n)
            .into_iter()
            .map(|v| self.checked(v, table))
            .collect()
    }

    fn checked(&self, mut v: ExchangeView, table: &crate::cty::CtyTable) -> ExchangeView {
        if !matches!(self.format, ExchangeFormat::RstZone)
            || !v.call_is_sender
            || v.zone_ok == Some(false)
        {
            return v;
        }
        let (Some(sender), Some(zone)) =
            (v.call.clone(), v.field.as_deref().and_then(zone_of_field))
        else {
            return v;
        };
        if let Some(allowed) = table.allowed_zones(&sender) {
            if !allowed.contains(&zone) {
                // a warning only on strong evidence (`not sure → no ⚠`): with weak evidence the note stays and the card says
                // it quietly, `DL1ABC: CQ zone 14?`
                if v.evidence.is_strong() {
                    v.zone_ok = Some(false);
                }
                v.zone_note = Some(ZoneNote {
                    zone,
                    call: sender,
                    allowed: allowed.to_vec(),
                });
            }
        }
        v
    }

    /// One decoded character.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        if !self.open.contains(&channel) {
            self.open.push(channel);
        }
        for w in self.words.push(channel, ch) {
            self.word_of(channel, &w);
        }
        if let Some(stamp) = self.stamp.filter(|_| !ch.is_word_cut()) {
            let rests = self.rests.entry(channel).or_default();
            rests.push(ch.token, ch.time_s, stamp);
        }
        // an RTTY carriage return or line feed ends the transmission at once (L8-a8)
        if ch.line_break {
            self.over.line_break(ch.time_s);
        }
    }

    /// The key silence of `channel` for its word feed (T38.6, [`ChannelWords::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.words.set_key_silence(channel, silence_s);
    }

    /// Stream time advanced.
    pub fn tick(&mut self, now_s: f64) {
        self.now_s = self.now_s.max(now_s);
        for (channel, w) in self.words.tick(now_s) {
            self.word_of(channel, &w);
            if let Some(rests) = self.rests.get_mut(&channel) {
                rests.end_word();
            }
        }
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        self.flush_channel(channel);
        // the last channel closed: a retune (or the end of a signal in a mode with one channel); what the rule remembers of
        // the station on it names nobody on the next frequency (L8-a3, as the engine's zone check does per channel)
        if self.open.is_empty() {
            self.forget_station();
        }
    }

    /// The run station the areas show: the one of now, the operator while his run goes on (RC-7), or, from the forgetting of
    /// the station until something is heard again, the one that was forgotten (the end of a file or of a signal keeps the card).
    pub fn area_run_call(&self) -> Option<&str> {
        self.run_station()
            .or_else(|| self.own_run_call())
            .or_else(|| {
                self.run_before_forget
                    .as_deref()
                    .filter(|_| !self.forgot_armed)
            })
    }

    /// The callsign of the station that sent the newest report, when the transmission before was nothing but that callsign (`DL1ABC`, a pause,
    /// `5NN 14`, `R 5NN 14` or `TU 5NN 14`). In the same transmission (`DL1ABC 5NN 14`) it is that of the station the sender called:
    /// [`ExchangeTracker::only_called`]. `None` after [`CQ_CALL_MEMORY_S`] and when another station called here since.
    pub fn sent_alone(&self) -> Option<&str> {
        let (call, t) = self.reported.as_ref()?;
        let old = self.now_s - t > CQ_CALL_MEMORY_S || self.forgot_at().is_some_and(|f| *t <= f);
        (!old && !self.taken_since(call, *t)).then_some(call.as_str())
    }

    /// Another station than `call` called here after `t` with nothing but its callsign: the tone is not that of `call` any more. It takes a pause
    /// after that callsign to know: `SP5QTH DE DL1ABC` begins with one too.
    pub fn taken_since(&self, call: &str, t: f64) -> bool {
        let known = |a: &&(String, f64)| self.now_s - a.1 > OVER_GAP_S;
        let last = self.alone.as_ref().filter(known);
        last.into_iter()
            .chain(self.alone_before.as_ref())
            .any(|(c, end)| *end > t && !same_station(c, call))
    }

    /// Reads one word for [`ExchangeTracker::sent_alone`]. `first`: it begins a transmission; `number`: it is the number of the report before it; `gap`: the pause before it; `report`: what the rule
    /// says of it when it is one.
    fn note_alone(
        &mut self,
        w: &Word,
        (first, number): (bool, bool),
        gap: f64,
        report: Option<&Attribution>,
    ) {
        use Calling::{Answer, Call, No, Report};
        let text = w.text.as_str();
        // the callsign is all of the transmission this word belongs to
        let bare = self.calling == Call && !first;
        if let Some(att) = report {
            let known = match self.calling {
                Call | Answer if !bare => &self.alone,
                // the same station again, but not after a callsign: the one it called, or the one that a caller before it thanked
                Report if att.lead.is_none() => &self.reported,
                _ => &None,
            };
            self.reported = known
                .clone()
                .filter(|(_, t)| w.t_start - t <= EXCHANGE_WINDOW_S)
                .map(|(c, _)| (c, w.t_end));
            if let Some((own, _)) = &self.reported {
                self.called.retain(|c| !same_station(c, own));
            }
            self.calling = Report;
        } else if valid_call(text)
            && is_call_shaped(text)
            && !number
            && !self.is_own(text)
            && (first
                || bare
                // after a report the next station may call sooner than a transmission ends; `TU ZL7DX` thanks the station that was called
                || self.calling == Report
                    && gap > OVER_GAP_S
                    && !matches!(self.signing, Signing::Call(..)))
        {
            if self.calling != Call || gap > OVER_GAP_S {
                self.alone_before = self.alone.take().or(self.alone_before.take());
            }
            self.alone = Some((text.to_string(), w.t_end));
            self.calling = Call;
            return;
        } else {
            let answers = matches!(text, "R" | "TU" | "QSL");
            self.calling = match self.calling {
                Report if answers || !first => Report,
                Call | Answer if answers && !bare => Answer,
                _ => No,
            };
        }
        // `DL5QSL 5NN 14`, `SP5QTH DE DL5QSL`: a station that was called
        if bare {
            self.alone = None;
        }
    }

    /// `call` is a callsign that the stations heard here only called: it does not name the station at the tone, whoever that is. For a tracker of
    /// one channel; the last [`CALLED_KEPT`] are known, also after the station was forgotten. A reading with doubtful letters (`DL5??L`) counts.
    pub fn only_called(&self, call: &str) -> bool {
        self.called.iter().any(|c| may_be_station(c, call))
    }

    /// The callsign that a station heard here signed its transmission with last: it stood between `TU` and `TEST`, `CQ`, `QRZ`, `UP`, `DN` or `QSX`
    /// (`TU SP5QTH TEST`), so its own station sent it. It names the station at the tone before the card knows who runs: that takes a `CQ` or a second
    /// transmission with `TU` and the callsign, and with callers that answer at once, on the same tone, there is no pause between transmissions.
    /// `None`: nobody did in the last [`CQ_CALL_MEMORY_S`], or the station was forgotten and something was heard since.
    pub fn signed(&self) -> Option<&str> {
        let (call, t, _) = self.signed.as_ref()?;
        let forgotten = self.forgot_at().is_some_and(|f| *t <= f);
        (!forgotten && self.now_s - t <= CQ_CALL_MEMORY_S).then_some(call.as_str())
    }

    /// The callsign of [`ExchangeTracker::signed`] was read once: the next transmission that is signed may say another one.
    pub fn signed_once(&self) -> bool {
        self.signed.as_ref().is_some_and(|(_, _, again)| !again)
    }

    /// Reads one word for [`ExchangeTracker::signed`]. Not a callsign that was only called (`TU DL5QSL TEST` thanks the station worked by its name),
    /// nor the operator's own.
    fn note_signed(&mut self, w: &Word) {
        let text = w.text.as_str();
        let call = valid_call(text) && is_call_shaped(text);
        let follows = |end: f64| w.t_start - end <= PARAGRAPH_GAP_S;
        self.signing = match (std::mem::take(&mut self.signing), text) {
            (_, "TU") => Signing::Tu(w.t_end),
            (Signing::Tu(end), _) if call && follows(end) => {
                Signing::Call(text.to_string(), w.t_end)
            }
            (Signing::Call(c, end), _) if call && follows(end) && same_station(&c, text) => {
                Signing::Call(text.to_string(), w.t_end)
            }
            (Signing::Call(c, end), "TEST" | "CQ" | "QRZ" | "UP" | "DN" | "QSX")
                if follows(end) && !self.only_called(&c) && !self.is_own(&c) =>
            {
                let again = self.signed() == Some(&c);
                let (from, cq) = self.turn_from;
                self.run_names.read(&c, (from.min(end), cq.min(end)), end);
                self.signed = Some((c, w.t_end, again));
                Signing::No
            }
            _ => Signing::No,
        };
    }

    /// Notes whose is the callsign in front of a report: of the station that was called, unless its own station sent it. A callsign sent twice
    /// ([`Evidence::Doubled`]) is no proof of that: a caller and the station that answers it on the same tone give `DL1ABC DL1ABC 5NN 14` as well. Nor is one in
    /// front of a second report ([`Evidence::Addressee`]): in `DL1ABC 5NN 14 DL1ABC 5NN 15` both stations are at the tone.
    fn note_called(&mut self, att: &Attribution) {
        // a station that named itself here (`DE`, `CQ`, `TU <CALL>`) was not only called
        if let Some(sender) = att.sender.as_deref().filter(|_| att.evidence.is_strong()) {
            self.called.retain(|c| !same_station(c, sender));
        }
        let Some(lead) = att.lead.as_deref() else {
            return;
        };
        self.called.retain(|c| !same_station(c, lead));
        let own = match att.sender.as_deref() {
            Some(s) => {
                let weak = matches!(att.evidence, Evidence::Doubled | Evidence::Addressee);
                same_station(s, lead) && (!weak || att.lead_apart)
            }
            None => att.lead_apart,
        };
        if !own {
            if self.called.len() == CALLED_KEPT {
                self.called.pop_front();
            }
            self.called.push_back(lead.to_string());
            // it was a caller between the `TU` and the `TEST` of the station it called
            self.signed.take_if(|(c, _, _)| same_station(c, lead));
        }
    }

    /// The contact of the operator that began last, while another station runs; his callsign was read letter by letter in the text, a portable suffix aside.
    pub fn own_contact(&self) -> Option<&OwnContact> {
        self.own_contact.as_ref()
    }

    /// Reads one word for [`ExchangeTracker::own_contact`].
    fn note_own(&mut self, w: &Word) {
        let text = w.text.as_str();
        if !is_call_shaped(text) {
            return;
        }
        let plain = crate::sender::without_portable_suffix;
        let is_it = |own: &String| plain(own) == plain(text);
        if self.own_call.as_ref().is_some_and(is_it) {
            match self.own_contact.as_mut().filter(|c| c.until_s.is_none()) {
                Some(c) => c.last_s = w.t_end,
                None => {
                    self.own_contact = Some(OwnContact {
                        from_s: w.t_start,
                        last_s: w.t_end,
                        until_s: None,
                    });
                }
            }
        } else if let Some(c) = self.own_contact {
            let runs = self.run_station().is_some_and(|r| same_station(r, text));
            if c.until_s.is_none() && !runs {
                self.own_contact = Some(OwnContact {
                    until_s: Some(w.t_start),
                    ..c
                });
            }
        }
    }

    /// Reads one word for [`ExchangeTracker::certain_run`], after the rule: the callsign of the station that calls CQ, wherever it stands. The word right
    /// after it in the same transmission is one too if the station was read so before (`CQ TEST DL1ABK DL1ABC`), alone or as the end of the callsign,
    /// which a gap has cut (`CQ TEST DL1AB C`). The `K` of `CQ DL1ABC K` and the start of a `TEST` are no letters of a callsign, even if they were read so once.
    fn note_run(&mut self, w: &Word) {
        let text = w.text.as_str();
        let call = valid_call(text) && is_call_shaped(text) && !self.is_own(text);
        let is_it = call && self.rule.cq_station(w.t_end) == Some(text);
        let before = std::mem::replace(&mut self.after_run, is_it.then(|| text.to_string()));
        if is_it {
            self.run_names.read(text, self.turn_from, w.t_end);
        } else if let Some(before) = before.filter(|_| w.t_start > self.turn_from.0) {
            let whole = before + text;
            let is_word = PROC_WORDS.contains(&text) || "TEST".starts_with(text);
            if self.run_names.has(text) {
                self.run_names.read(text, self.turn_from, w.t_end);
            } else if self.run_names.has(&whole) && !is_word {
                self.run_names.read(&whole, self.turn_from, w.t_end);
            }
        }
    }

    /// Whether the station that calls CQ was read as `call` lately.
    pub(crate) fn ran_as(&self, call: &str) -> bool {
        self.run_names.has(call)
    }

    /// The callsign that the station that calls CQ, whose newest reading is `now`, was read with in two transmissions ([`RunNames::certain`]).
    pub(crate) fn certain_run(
        &self,
        now: &str,
        alike: impl Fn(&str, &str) -> bool,
        known: impl Fn(&str) -> bool,
    ) -> Option<&str> {
        self.run_names.certain(now, self.now_s, alike, known)
    }

    /// The latest stream time the tracker knows (the newest tick or the end of the newest word).
    pub fn now_s(&self) -> f64 {
        self.now_s
    }

    /// The operator's own callsign while he runs (RC-7): the run area names him as long as the run goes on, though the CQ is
    /// older than the memory of the run station.
    pub fn own_run_call(&self) -> Option<&str> {
        self.own_run_t
            .filter(|t| self.now_s - t <= OWN_RUN_MEMORY_S)
            .and(self.own_call.as_deref())
    }

    /// When the station was forgotten last (stream time), once something was heard after it: exchanges that ended before it are
    /// not on the areas of the card.
    pub fn forgot_at(&self) -> Option<f64> {
        if self.forgot_armed {
            self.forgot_at
        } else {
            self.forgot_before
        }
    }

    /// The newest `n` views of the exchanges (finished, side, current), oldest first, unchecked.
    pub fn recent(&self, n: usize) -> Vec<ExchangeView> {
        let mut all = self.previous_last(n);
        if let Some(c) = &self.cur {
            all.push(c.view());
        }
        all
    }

    /// `v` with its zone checked against `table` like [`view_checked`](Self::view_checked).
    pub fn check_view(&self, v: ExchangeView, table: &crate::cty::CtyTable) -> ExchangeView {
        self.checked(v, table)
    }

    /// A channel closed but what the rule remembers of its station stays (the card of a channel keeps its station while the
    /// track may come back): only the word being typed is finished.
    pub fn flush_channel(&mut self, channel: u32) {
        if let Some(w) = self.words.end_channel(channel) {
            self.word_of(channel, &w);
        }
        self.rests.remove(&channel);
        self.read_waiting(None);
        self.open.retain(|c| *c != channel);
    }

    /// The exchange now (`None` before the first report).
    pub fn view(&self) -> Option<ExchangeView> {
        self.cur.as_ref().map(Current::view)
    }

    /// The finished exchanges, oldest first.
    #[cfg(test)]
    pub fn history(&self) -> &[Arc<ExchangeView>] {
        &self.history
    }

    /// The exchanges to list under the card, oldest first: the finished ones and the one of another station that is
    /// being collected while the card is pinned to the CQ station.
    #[cfg(test)]
    pub fn previous(&self) -> Vec<ExchangeView> {
        self.previous_last(usize::MAX)
    }

    /// The newest `n` of [`previous`](Self::previous), oldest first. The history is kept in order of time, so only the
    /// last `n` of it are copied (L7-6): a long contest does not cost a copy of every exchange on each repaint.
    pub fn previous_last(&self, n: usize) -> Vec<ExchangeView> {
        let skip = self.history.len().saturating_sub(n);
        let newest = self.history[skip..].iter();
        let mut all: Vec<ExchangeView> = newest.map(|h| ExchangeView::clone(h)).collect();
        if let Some(s) = &self.side {
            let v = s.view();
            let at = all.partition_point(|h| (h.t_start, h.t_last) <= (v.t_start, v.t_last));
            all.insert(at, v);
            if all.len() > n {
                all.remove(0);
            }
        }
        all
    }

    /// Forgets the finished exchanges but the newest `n`: a reader that never lists them (the row of the Radar, which reads only the
    /// run station) keeps its memory bounded over a long contest. What the tracker reads next does not depend on them.
    pub(crate) fn keep_history(&mut self, n: usize) {
        let drop = self.history.len().saturating_sub(n);
        self.history.drain(..drop);
    }

    /// Puts a finished exchange into the history, in the order of time.
    fn finish(&mut self, view: ExchangeView) {
        // the placeholder of a station the operator called has no report: nothing to list
        if view.report.is_none() {
            return;
        }
        let at = self
            .history
            .partition_point(|h| (h.t_start, h.t_last) <= (view.t_start, view.t_last));
        self.history.insert(at, Arc::new(view));
        self.keep_history(HISTORY_KEPT);
    }

    /// A new exchange of `from` (the sender the rule found, if any), whose first word begins at `t_first`: the callsign in the reading the tracker has of it.
    fn new_current(
        &mut self,
        t_first: f64,
        from: Option<String>,
        role: Role,
        evidence: Evidence,
    ) -> Current {
        let run = self.run_station().map(str::to_string);
        let repeated = from.as_deref().is_some_and(|f| self.repeated(f));
        let call = match &from {
            Some(f) => Some(
                self.call
                    .clone()
                    .filter(|c| !repeated && shows_as(c, f, role, run.as_deref()))
                    .unwrap_or_else(|| f.clone()),
            ),
            None => self.call.clone(),
        };
        Current {
            call,
            sender: from,
            repeated,
            lead: None,
            sealed: false,
            role,
            evidence,
            t_start: self.over.paragraph_start().unwrap_or(0.0),
            t_first,
            ..Current::default()
        }
    }

    /// Whether `text` is a number that an exchange may have after its report: a field of the format. Without a format only what is written as a number,
    /// not the `K`, `BK` or `TU` that comes after a report too.
    fn is_number(&self, text: &str) -> bool {
        // (`5NN` can be read as a serial number)
        !is_report(text)
            && match self.format {
                ExchangeFormat::RstAny => cut_number(text).is_some(),
                _ => self.format.field_matches(text),
            }
    }

    /// Reads the report that waits, if there is one, with the `number` after it.
    fn read_waiting(&mut self, number: Option<&str>) {
        if let Some(r) = self.waiting.take() {
            self.read(&r.word, r.new_paragraph, r.gap, number);
        }
    }

    /// A word of `channel` is over.
    fn word_of(&mut self, channel: u32, w: &Word) {
        let rests = self.stamp.zip(self.rests.get(&channel));
        let turn = rests.is_some_and(|(stamp, r)| !w.prosign && r.turn_before(w.t_start, stamp));
        self.read_word(w, turn);
    }

    /// A word that no turn came before.
    #[cfg(test)]
    fn word(&mut self, w: &Word) {
        self.read_word(w, false);
    }

    /// `turn`: the pause before the word is longer than between two words of one hand.
    fn read_word(&mut self, w: &Word, turn: bool) {
        if self.waiting.is_some() {
            // the number of a report is the word after it in the same transmission
            let after = !self.over.begins_over(w.t_start) && !self.turns.hides(w.t_start, w.t_end);
            let number = Some(w.text.as_str()).filter(|n| after && self.is_number(n));
            self.read_waiting(number);
        }
        // read while the band went by: it names nobody and is no field of an exchange
        if self.turns.hides(w.t_start, w.t_end) {
            self.now_s = self.now_s.max(w.t_end);
            if let Some(c) = self.active_mut() {
                (c.awaiting_field, c.last_was_field) = (false, false);
            }
            return;
        }
        // the end of a QSO: `TU` (the QSO is closed) and `CQ` (a new one starts) (D-5)
        // a `CQ` also starts the QSO of the card at once (the first transmission of the next QSO); a `TU` does not: the swap of the
        // operator holds until the next QSO is transmitted (UX38c-1)
        if w.text == "CQ" {
            self.qso_ends += 1;
            self.start_qso(w.t_start);
            self.exch_ends = self.qso_ends;
        } else if w.text == "TU" {
            self.qso_ends += 1;
            // the next transmission that starts a QSO counts (the first exchange after this TU, or a CQ)
            self.qso_open = false;
        }
        // where the transmission of this word began; a new transmission for the sender rule at the pause the zone check ends its
        // transmissions at, or at a line break (L7-3, L8-a7, L8-a8)
        // the pause before this word, measured before the tracker moves on (T38.6b: the CQ window follows it)
        let gap = self.over.last_end().map_or(0.0, |end| w.t_start - end);
        let boundary = self.over.advance(w.t_start, w.t_end);
        if boundary.new_over {
            // an RTTY line break ends the window of the CQ station at once, so the callsign on the next line is not the run station
            // (T38.6b review 3). A line that begins with `DE` is the sender's line after the CQ (`CQ TEST`, break, `DE DL1ABC DL1ABC`):
            // it is not ended by the break, so the window is ended only as a pause ends it (the window used up or a pause over 3 s).
            // That holds only when the CQ line had no callsign (T38.6b review 4): `CQ TEST DL1A,`, break, `DE S52AB S52AB` is the
            // caller's line, and the break ends the window
            let de_after_plain_cq_line = w.text == "DE" && self.cq_line_call != Some(true);
            let gap = if boundary.by_line_break && !de_after_plain_cq_line {
                f64::INFINITY
            } else {
                gap
            };
            self.rule.new_over_after(gap);
        } else if turn {
            self.rule.turn();
        }
        // (T38.20 step A1, CRA-2) a callsign after a `TEST` that began an over opens a QSO as a `CQ` does: the QSO count goes up the same way
        if self
            .rule
            .test_opens_qso(is_call_shaped(&w.text), &w.text, w.t_start)
        {
            self.qso_ends += 1;
            self.start_qso(w.t_start);
            self.exch_ends = self.qso_ends;
        }
        // the line of the CQ: a word after a line break starts another line, so it is not counted in the CQ line
        if boundary.new_over && boundary.by_line_break {
            self.cq_line_call = None;
        }
        if w.text == "CQ" {
            self.cq_line_call = Some(false);
        } else if self.cq_line_call == Some(false) && is_call_shaped(&w.text) {
            self.cq_line_call = Some(true);
        }
        self.now_s = self.now_s.max(w.t_end);
        if self.forgot_at.is_some_and(|f| w.t_start > f) && !self.forgot_armed {
            self.forgot_armed = true;
            self.run_names.clear();
        }
        if turn || boundary.new_over {
            self.turn_from = (w.t_start, w.t_start);
        }
        // the operator runs while the CQ station is he; any word heard during the run keeps it going (RC-7)
        if self
            .rule
            .cq_station(w.t_start)
            .is_some_and(|c| self.is_own(c))
            || self
                .own_run_t
                .is_some_and(|t| w.t_start - t <= OWN_RUN_MEMORY_S)
                && self
                    .rule
                    .cq_station(w.t_start)
                    .is_none_or(|c| self.is_own(c))
        {
            self.own_run_t = Some(w.t_end);
        }
        // (`5NN 38N`: it has the shape of a callsign)
        let number = self.is_number(&w.text);
        let of_report = self.rule.number_of_report(&w.text, w.t_start, number);
        self.note_signed(w);
        if w.text == "CQ" {
            self.turn_from.1 = w.t_start;
        }
        if !of_report {
            self.note_own(w);
        }
        if w.prosign {
            self.rule.prosign();
            return;
        }
        let new_paragraph = boundary.new_paragraph;
        if is_report(&w.text) && self.rule.needs_number(w.t_start) {
            let word = w.clone();
            self.waiting = Some(Waiting {
                word,
                new_paragraph,
                gap,
            });
        } else {
            let number = Some(w.text.as_str()).filter(|n| self.is_number(n));
            self.read(w, new_paragraph, gap, number);
        }
    }

    /// The word on the card, once it is known who sent it. `number`: that of the report, when it waited for it, or the word itself, when it is one.
    fn read(&mut self, w: &Word, new_paragraph: bool, gap: f64, number: Option<&str>) {
        let text = w.text.as_str();
        // a report glued to its field (`5NN14`)
        let glued = (text.len() > 3 && text.is_char_boundary(3))
            .then(|| text.split_at(3))
            .filter(|(r, f)| is_report(r) && self.format.field_matches(f));
        let report = is_report(text) || glued.is_some();
        let number = glued.map(|(_, f)| f).or(number);
        let of_report = !report
            && self
                .rule
                .number_of_report(text, w.t_start, number.is_some());
        let attribution = self
            .rule
            .feed_with(text, w.t_start, w.t_end, report, number);
        self.note_run(w);
        self.note_alone(w, (new_paragraph, of_report), gap, attribution.as_ref());
        if let Some(att) = attribution {
            self.note_called(&att);
            // who sent it: the one rule of `crate::sender`, the same the zone check applies
            let answers = att.answers;
            let from = att.sender;
            let lead = att.lead;
            let (role, evidence) = (att.role, att.evidence);
            // the operator's own over (his exchange as the CQ station, or as a caller): it is not collected, not listed and not
            // shown; in a run the card holds the station he works, which he sent the report to
            if from.as_deref().is_some_and(|f| self.is_own(f)) {
                self.skip_own = true;
                if let Some(a) = att.addressee {
                    if let Some(old) = self.side.take() {
                        self.finish(old.view());
                    }
                    if let Some(old) = self.cur.take() {
                        self.finish(old.view());
                    }
                    self.on_side = false;
                    let mut c = self.new_current(w.t_start, None, Role::Unknown, Evidence::None);
                    c.call = Some(a.clone());
                    c.lead = Some(a);
                    c.t_last = w.t_end;
                    self.start_exchange(c);
                }
                return;
            }
            self.skip_own = false;
            // S&P: while the card holds the exchange of the CQ station (and the operator is
            // not that station), the exchange of another station goes to the list and does not take the card
            let cq = self.rule.cq_station(w.t_start).map(str::to_string);
            let is_cq = |x: &str| cq.as_deref().is_some_and(|c| same_station(c, x));
            let pinned = cq.is_some()
                && !self
                    .own_call
                    .as_deref()
                    .is_some_and(|o| cq.as_deref().is_some_and(|c| is_operator_call(o, c)));
            // (a caller one letter off the CQ station is another station: its exchange goes to the list, T38.20 step A2)
            let other = !answers
                && pinned
                && self
                    .cur
                    .as_ref()
                    .and_then(|c| c.sender.as_deref())
                    .is_some_and(is_cq)
                && from
                    .as_deref()
                    .is_some_and(|f| !is_cq(f) || role == Role::Caller);
            if other {
                let continues = self.side.as_ref().is_some_and(|s| {
                    w.t_start - s.t_last <= EXCHANGE_WINDOW_S
                        && matches!((&s.sender, &from), (Some(a), Some(b)) if same_station(a, b))
                });
                if !continues {
                    if let Some(old) = self.side.take() {
                        self.finish(old.view());
                    }
                    // a new exchange on the side counts too (T38.19): a swap made for the CQ station's exchange does not hold for it
                    self.count_exchange(w.t_start);
                    self.side = Some(self.new_current(w.t_start, from, role, evidence));
                }
                self.on_side = true;
            } else {
                // another station answered in between: the CQ station's next exchange is a new one
                let answered = self.side.is_some();
                if let Some(old) = self.side.take() {
                    self.finish(old.view());
                }
                self.on_side = false;
                // another exchange: another sender, or a sender known against one not known (a report the rule could not
                // attribute is not added to the exchange of a known sender, L8-a1, and the other way round, L8-a2), or
                // another callsign in front of the report (a new addressee is a new QSO)
                let fresh = answers || answered || self.cur.as_ref().is_none_or(|c| {
                    w.t_start - c.t_last > EXCHANGE_WINDOW_S
                        || c.sealed
                        || c.sender.is_some() != from.is_some()
                        || (c.role == Role::Run) != (role == Role::Run)
                        || matches!((&c.sender, &from), (Some(a), Some(b)) if !same_station(a, b))
                        || matches!((&c.lead, &lead), (Some(a), Some(b)) if !same_station(a, b))
                });
                if fresh {
                    if let Some(old) = self.cur.take() {
                        self.finish(old.view());
                    }
                    let c = self.new_current(w.t_start, from, role, evidence);
                    self.start_exchange(c);
                }
                if let Some(c) = self.cur.as_mut() {
                    // a caller one letter off the CQ station is not pinned to it (T38.20 step A2)
                    c.pinned =
                        pinned && c.role != Role::Caller && c.sender.as_deref().is_some_and(is_cq);
                    if lead.is_some() {
                        c.lead = lead.clone();
                    }
                }
            }
            let turn = self.rule.turn_no();
            if let Some(c) = self.active_mut() {
                c.agn_repeat = evidence == Evidence::RunAgn;
                if c.agn_repeat {
                    c.evidence = Evidence::RunAgn;
                }
                c.report = Some(if glued.is_some() {
                    text[..3].to_string()
                } else {
                    text.to_string()
                });
                c.t_last = w.t_end;
                c.awaiting_field = true;
                c.last_was_field = false;
                if let Some((_, f)) = glued {
                    c.vote(f, w.t_end, turn);
                    c.awaiting_field = false;
                    c.last_was_field = true;
                }
            }
            return;
        }
        let any_format = matches!(self.format, ExchangeFormat::RstAny);
        let format = self.format.clone();
        if self.skip_own {
            return;
        }
        let turn = self.rule.turn_no();
        let Some(c) = self.active_mut() else { return };
        if w.t_start - c.t_last > EXCHANGE_WINDOW_S {
            return;
        }
        // (T57.3) `R` right after a field, when `R` is not what the exchange has voted for so far, is the confirmation of the
        // other station (`5NN 14` then `R 5NN 15 TU`, `R R`), not a repeat of the field: it does not vote for the exchange of
        // the station that has just sent its report. `R` right after the report stays the field (a genuine province `R`), and
        // so does a repeat of an `R` already voted (`5NN R R`). Only `R`; `K` is the invitation to transmit and is not covered.
        // An `R` that is the second field of a two-field exchange (a catalogue `all_of` with `R` in its list) is that field.
        if text == "R"
            && c.last_was_field
            && !c.awaiting_field
            && !format.is_second_field(text)
            && !c.values.iter().any(|v| v.text == "R")
        {
            c.last_was_field = false;
            return;
        }
        let candidate = c.awaiting_field || c.last_was_field;
        let fits = format.field_matches(text)
            || (any_format
                && c.awaiting_field
                && text.chars().all(|ch| ch.is_ascii_alphanumeric()));
        if candidate && fits {
            // the second field of an exchange with two fields (T52.9) is voted apart from the first; no other format has one
            if format.is_second_field(text) {
                let known = c.values2.iter().any(|v| v.text == text);
                if !(c.agn_repeat && !known && !c.values2.is_empty()) {
                    c.vote2(text, w.t_end, turn);
                }
            } else {
                let known = c.values.iter().any(|v| v.text == text);
                if !(c.agn_repeat && !known && !c.values.is_empty()) {
                    c.vote(text, w.t_end, turn);
                }
            }
            c.t_last = w.t_end;
            c.awaiting_field = false;
            c.last_was_field = true;
        } else {
            c.awaiting_field = false;
            c.last_was_field = false;
        }
    }
}

/// Whether a word has the shape of a callsign as the sender rule reads it (`valid_call`, not a report, not a rig or a power
/// figure), with the punctuation at its end left out: a garbled call `DL1A,` is still a callsign-shaped word (T38.6b review 4).
pub(crate) fn is_call_shaped(text: &str) -> bool {
    let core = text.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    valid_call(core) && !is_report(core) && !is_call_lookalike(core)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wordfeed::tests::feed_chars;

    fn run(format: ExchangeFormat, parts: &[(f64, &str)]) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(format);
        let mut w = ChannelWords::new();
        for (t0, text) in parts {
            for word in feed_chars(&mut w, 0, *t0, text) {
                t.word(&word);
            }
        }
        if let Some(word) = w.end_channel(0) {
            t.word(&word);
        }
        t
    }

    /// T67.45: a number read again counts only from another transmission (the count of `SenderRule::turn_no`), and only the same number.
    #[test]
    fn t6745_a_number_is_read_again_only_in_another_transmission() {
        let again = |parts: &[(f64, &str)]| {
            let v = run(ExchangeFormat::RstSerial, parts).view().unwrap();
            (v.field, v.field_seen, v.field_again)
        };
        let is = |n: &str, seen, twice| (Some(n.to_string()), seen, twice);
        assert_eq!(again(&[(1.0, "5NN 300 ")]), is("300", 1, false));
        assert_eq!(again(&[(1.0, "5NN 300 300 ")]), is("300", 2, false));
        let later = [(1.0, "5NN 300 "), (12.0, "300 300 ")];
        assert_eq!(again(&later), is("300", 3, true));
        // another number in the other transmission does not confirm this one
        let other = [(1.0, "5NN 300 300 "), (12.0, "5NN 301 ")];
        let (_, _, twice) = again(&other);
        assert!(!twice);
    }

    #[test]
    fn a_cut_number_is_not_the_caller() {
        let parts = |numbers: &'static str| {
            [
                (0.0, "CQ TEST DL1ABC DL1ABC TEST "),
                (12.0, "HA6GIA "),
                (17.0, numbers),
                (26.0, "5NN A6T3 "),
            ]
        };
        for numbers in [
            "HA6GIA 5NN 38N ",
            "HA6GIA 5NN NR 38N ",
            "HA6GIA 5NN 38N 38N ",
            "HA6GIA 5NN 38N NR 38N ",
            "HA6GIA 5NN 38N BK 38N ",
        ] {
            let t = run(ExchangeFormat::RstSerial, &parts(numbers));
            // (the card stays with the station that runs, the caller is beside it)
            let v = t.side.as_ref().map(Current::view).expect("the caller");
            assert_eq!(v.call.as_deref(), Some("HA6GIA"), "{numbers}");
            let run = t.view().expect("the station that runs");
            assert_eq!(run.call.as_deref(), Some("DL1ABC"), "{numbers}");
            // (the card reads no field after `NR`)
            let field = (!numbers.contains("5NN NR")).then_some("38N");
            assert_eq!(run.field.as_deref(), field, "{numbers}");
            assert_eq!(v.field.as_deref(), Some("A6T3"), "{numbers}");
        }
        // a report glued to its number has it already: what follows is a callsign
        for glued in ["K1XX 5NN001 9A5N 5NN 002 ", "K1XX 5NN 001 9A5N 5NN 002 "] {
            let t = run(ExchangeFormat::RstSerial, &[(1.0, glued)]);
            assert!(t.only_called("9A5N"), "{glued}");
        }
        // a callsign of digits and cut digits after the pause between two transmissions
        let own = |pause: f64| {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstSerial);
            let mut words = ChannelWords::new();
            t.set_own_call("SP9XYZ");
            for (at, text) in [(0.0, "SP9XYZ 5NN "), (pause, "9A5N "), (pause + 6.0, "K ")] {
                for w in feed_chars(&mut words, 0, at, text) {
                    t.word(&w);
                }
            }
            t.own_contact().and_then(|c| c.until_s).is_some()
        };
        assert!(own(12.0), "another station sends");
        assert!(!own(1.3), "the number of the report");
    }

    /// Feeds the words of a QSO through the tracker the way the cards do: the callsign tracker gives
    /// the callsigns it hears, in the order it hears them.
    fn qso(parts: &[(f64, &str)], calls_after: &[(usize, &str)]) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for (i, (t0, text)) in parts.iter().enumerate() {
            for w in feed_chars(&mut feed, 0, *t0, text) {
                t.word(&w);
            }
            for (_, call) in calls_after.iter().filter(|(k, _)| *k == i) {
                t.set_call(Some((*call).to_string()));
            }
        }
        t
    }

    #[test]
    fn the_callsign_before_a_report_is_the_senders_own_or_was_only_called() {
        // the texts, the callsign that was sent alone, and those of DL5QSL, OK1QRV and SP5QTH that were only called
        type Case = (Vec<(f64, &'static str)>, Option<&'static str>, &'static str);
        let cases: Vec<Case> = vec![
            // called in the same transmission, or sent alone and the report later
            (vec![(1.0, "DL5QSL 5NN 14 ")], None, "DL"),
            (vec![(1.0, "DL5QSL "), (8.0, "5NN 14 ")], Some("DL5QSL"), ""),
            // 12 WPM: 1.6 s from the stamp of `L` to that of `5`, one transmission
            (vec![(1.0, "DL5QSL "), (3.1, "5NN 14 ")], None, "DL"),
            // the newest report counts for the sender, every one for the others
            (
                vec![(1.0, "DL5QSL "), (8.0, "5NN 14 "), (20.0, "OK1QRV 5NN 14 ")],
                None,
                "OK",
            ),
            (
                vec![(1.0, "DL5QSL 5NN 14 "), (20.0, "OK1QRV 5NN 14 ")],
                None,
                "DL OK",
            ),
            (
                vec![
                    (1.0, "DL5QSL 5NN 14 "),
                    (20.0, "DL5QSL "),
                    (28.0, "5NN 15 "),
                ],
                Some("DL5QSL"),
                "",
            ),
            // no report, no callsign in front of it, or the sender is known
            (vec![(1.0, "DL5QSL ")], None, ""),
            (vec![(1.0, "5NN 14 ")], None, ""),
            (vec![(1.0, "SP5QTH DE DL5QSL 5NN 14 ")], None, ""),
            (
                vec![(1.0, "CQ TEST SP5QTH "), (8.0, "DL5QSL 5NN 14 ")],
                None,
                "DL",
            ),
            (
                vec![
                    (1.0, "CQ TEST SP5QTH "),
                    (8.0, "DL5QSL 5NN 14 DL5QSL 5NN 15 "),
                ],
                None,
                "DL",
            ),
            // sent twice: a caller, or a caller and the station that answers it on the same tone; a pause before the report says which
            (vec![(1.0, "DL5QSL DL5QSL 5NN 14 ")], None, "DL"),
            (
                vec![(1.0, "DL5QSL DL5QSL "), (8.0, "5NN 14 ")],
                Some("DL5QSL"),
                "",
            ),
            // the report may begin with an acknowledgement, and come again; not after other words or half a minute later
            (
                vec![(1.0, "DL5QSL "), (8.0, "R 5NN TU ZL7DX ")],
                Some("DL5QSL"),
                "",
            ),
            (
                vec![
                    (1.0, "DL5QSL 5NN "),
                    (20.0, "DL5QSL "),
                    (28.0, "QSL TU 5NN14 "),
                    (38.0, "R 5NN 14 "),
                ],
                Some("DL5QSL"),
                "",
            ),
            (vec![(1.0, "DL5QSL "), (8.0, "AGN 5NN 14 ")], None, ""),
            (
                vec![(1.0, "DL5QSL "), (8.0, "AGN "), (15.0, "5NN 14 ")],
                None,
                "",
            ),
            (vec![(1.0, "DL5QSL "), (40.0, "5NN 14 ")], None, ""),
            // the report after a call that was not read is nobody's; `TU ZL7DX` is no call
            (
                vec![
                    (1.0, "DL5QSL "),
                    (8.0, "5NN TU ZL7DX "),
                    (20.0, "OK?QRV "),
                    (28.0, "5NN TU ZL7DX "),
                ],
                None,
                "",
            ),
            (
                vec![(1.0, "R 5NN TU ZL7DX "), (15.0, "5NN TU ZL7DX ")],
                None,
                "",
            ),
            // the run station answers the next caller without a pause, and a report after the thanks is not the same station's
            (
                vec![
                    (1.0, "DL5QSL "),
                    (8.0, "5NN 15 TU SP5QTH TEST OK1QRV OK1QRV 5NN 14 "),
                ],
                None,
                "OK",
            ),
            (
                vec![
                    (1.0, "DL5QSL "),
                    (8.0, "5NN TU ZL7DX "),
                    (20.0, "5NN TU ZL7DX "),
                ],
                None,
                "",
            ),
            // the next station calls 2 s after the thanks
            (
                vec![
                    (1.0, "DL5QSL "),
                    (8.0, "5NN TU ZL7DX "),
                    (11.3, "OK1QRV "),
                    (18.0, "TU 5NN "),
                ],
                Some("OK1QRV"),
                "",
            ),
            // a pause within the thanks
            (
                vec![
                    (1.0, "DL5QSL "),
                    (8.0, "5NN TU "),
                    (10.7, "ZL7DX "),
                    (18.0, "5NN "),
                ],
                None,
                "",
            ),
            // a station that was called and then names itself on the tone
            (
                vec![
                    (1.0, "DL5QSL 5NN 14 "),
                    (20.0, "CQ TEST DL5QSL "),
                    (30.0, "OK1QRV 5NN 14 "),
                ],
                None,
                "OK",
            ),
        ];
        for (parts, alone, called) in cases {
            let mut t = run(ExchangeFormat::RstZone, &parts);
            assert_eq!(t.sent_alone(), alone, "{parts:?}");
            // also when the station is forgotten and when the format changes
            for _ in 0..2 {
                let of = ["DL5QSL", "OK1QRV", "SP5QTH"].map(|c| (t.only_called(c), &c[..2]));
                let of: Vec<&str> = of.iter().filter(|x| x.0).map(|x| x.1).collect();
                assert_eq!(of.join(" "), called, "{parts:?}");
                t.forget_station();
                t.set_format(ExchangeFormat::RstSerial);
            }
        }
        // a callsign that was sent alone stands over a retune until something is heard
        let parts = [(1.0, "DL5QSL "), (8.0, "5NN 14 ")];
        let mut t = run(ExchangeFormat::RstZone, &parts);
        t.forget_station();
        assert_eq!(t.sent_alone(), Some("DL5QSL"));
        for w in feed_chars(&mut ChannelWords::new(), 0, 20.0, "TEST ") {
            t.word(&w);
        }
        assert_eq!(t.sent_alone(), None);
    }

    #[test]
    fn a_callsign_between_tu_and_test_is_the_senders_own() {
        let own = "SP9XYZ";
        for (parts, want) in [
            (vec![(1.0, "TU SP5QTH TEST ")], Some("SP5QTH")),
            (vec![(1.0, "5NN 15 TU SP5QTH SP5QTH TEST ")], Some("SP5QTH")),
            (vec![(1.0, "TU ZL7DX UP ")], Some("ZL7DX")),
            (vec![(1.0, "TU SP5QTH CQ TEST ")], Some("SP5QTH")),
            (vec![(1.0, "TU SP5QTH QRZ ")], Some("SP5QTH")),
            // in one transmission of words that follow each other
            (vec![(1.0, "TU "), (3.5, "SP5QTH ")], None),
            (vec![(1.0, "TU "), (3.5, "SP5QTH TEST ")], Some("SP5QTH")),
            (vec![(1.0, "TU "), (5.0, "SP5QTH TEST ")], None),
            (vec![(1.0, "TU SP5QTH "), (6.0, "TEST ")], None),
            // a caller may thank the station it works, and call between two words of it
            (vec![(1.0, "TU SP5QTH ")], None),
            (vec![(1.0, "OK1QRV TEST SP5QTH ")], None),
            (vec![(1.0, "TU SP5QTH OK1QRV TEST ")], None),
            (vec![(1.0, "TU TEST SP5QTH ")], None),
            (vec![(1.0, "TU <AR> SP5QTH TEST ")], None),
            // the station that was worked, before or after
            (vec![(1.0, "DL5QSL 5NN 14 TU DL5QSL TEST ")], None),
            (vec![(1.0, "TU OK1QRV TEST SP5QTH OK1QRV 5NN 14 ")], None),
            (vec![(1.0, "TU SP5QTH TEST OK1QRV 5NN 14 ")], Some("SP5QTH")),
            (vec![(1.0, "TU SP9XYZ TEST ")], None),
            // the newest one
            (
                vec![(1.0, "TU SP5QTH TEST "), (60.0, "TU OK1QRV TEST ")],
                Some("OK1QRV"),
            ),
        ] {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
            t.set_own_call(own);
            let mut words = ChannelWords::new();
            for (t0, text) in &parts {
                for w in feed_chars(&mut words, 0, *t0, text) {
                    t.word(&w);
                }
            }
            assert_eq!(t.signed(), want, "{parts:?}");
        }
        // one reading may be wrong, two in a row are not doubted
        let texts = [
            "TU SP5QTH TEST ",
            "TU SP5QTH TEST ",
            "TU SP5QTA TEST ",
            "TU SP5QTH TEST ",
        ];
        for (n, once) in [(1, true), (2, false), (3, true), (4, true)] {
            let parts: Vec<_> = (0..n).map(|i| (1.0 + 20.0 * i as f64, texts[i])).collect();
            let t = run(ExchangeFormat::RstZone, &parts);
            assert_eq!(t.signed_once(), once, "{parts:?}");
        }
        let apart = [(1.0, texts[0]), (125.0, texts[1])];
        assert!(run(ExchangeFormat::RstZone, &apart).signed_once());
        assert!(!run(ExchangeFormat::RstZone, &[(1.0, "CQ SP5QTH ")]).signed_once());
        // it stands as long as the run station does, and after a retune until something is heard
        let mut t = run(ExchangeFormat::RstZone, &[(1.0, "TU SP5QTH TEST ")]);
        t.tick(100.0);
        assert_eq!(t.signed(), Some("SP5QTH"));
        let mut old = t.clone();
        old.tick(125.0);
        assert_eq!(old.signed(), None);
        t.forget_station();
        assert_eq!(t.signed(), Some("SP5QTH"));
        for w in feed_chars(&mut ChannelWords::new(), 0, 101.0, "TEST ") {
            t.word(&w);
        }
        assert_eq!(t.signed(), None);
    }

    #[test]
    fn a_station_thanked_twice_is_known_by_that_until_its_cq() {
        let thanks = [(1.0, "TU ZL7DX "), (30.0, "TU ZL7DX ")];
        assert!(!run(ExchangeFormat::RstAny, &thanks[..1]).run_by_tu());
        let mut t = run(ExchangeFormat::RstAny, &thanks);
        assert_eq!(t.run_station(), Some("ZL7DX"));
        assert!(t.run_by_tu());
        for w in feed_chars(&mut ChannelWords::new(), 0, 50.0, "CQ ZL7DX ") {
            t.word(&w);
        }
        assert_eq!(t.run_station(), Some("ZL7DX"));
        assert!(!t.run_by_tu());
    }

    #[test]
    fn the_stations_that_were_only_called_are_bounded_and_a_doubtful_reading_counts() {
        let call = |i: u8| {
            let suffix = char::from(b'A' + i).to_string().repeat(3);
            format!("DL{}{suffix}", i % 10)
        };
        let calls: Vec<String> = (0..20).map(call).collect();
        let texts: Vec<String> = calls.iter().map(|c| format!("{c} 5NN 14 ")).collect();
        let parts = texts
            .iter()
            .zip(0..)
            .map(|(text, i)| (10.0 * f64::from(i), text.as_str()));
        let mut t = run(ExchangeFormat::RstZone, &parts.collect::<Vec<_>>());
        assert_eq!(t.called.len(), CALLED_KEPT);
        assert!(t.only_called(&calls[19]));
        t.called = ["DL5QSL".to_string()].into();
        for reading in ["DL5QSL", "DL5QSV", "DL5QL", "DL5??L", "DL5?L", "?L5QS?"] {
            assert!(t.only_called(reading), "{reading}");
        }
        for reading in ["OK1QRV", "OK1?RV", "DL5QTH", "DL5QS/P"] {
            assert!(!t.only_called(reading), "{reading}");
        }
    }

    #[test]
    fn a_sender_that_repeats_its_callsign_after_de_keeps_its_exchange() {
        // `W1AW DE DL1XYZ DL1XYZ 599 14 14 K`: the repeat is the sender, not the station that was called
        let calls = [(0, "W1AW"), (0, "DL1XYZ")];
        let t = qso(&[(1.0, "W1AW DE DL1XYZ DL1XYZ 599 14 14 K ")], &calls);
        let v = t.view().expect("an exchange");
        assert!(v.call_is_sender, "{v:?}");
        assert_eq!(v.call.as_deref(), Some("DL1XYZ"));
        assert_eq!(v.field.as_deref(), Some("14"));
        // the same station again in the next over is the same card, not a new one
        let t = qso(
            &[
                (1.0, "W1AW DE DL1XYZ DL1XYZ 599 14 14 K "),
                (12.0, "W1AW DE DL1XYZ DL1XYZ 599 14 14 K "),
            ],
            &calls,
        );
        assert!(t.history().is_empty(), "{:?}", t.history());
        assert!(t.view().expect("an exchange").call_is_sender);
        // a repeat of the sender far from DE is still the answer of the other station (the case of the U4 test)
        let t = qso(
            &[
                (1.0, "W1AW DE DL1XYZ DL1XYZ 599 14 14 K "),
                (12.0, "DL1XYZ 599 05 05 TU "),
            ],
            &calls,
        );
        assert!(!t.view().expect("an exchange").call_is_sender);
        assert_eq!(t.history().len(), 1);
    }

    #[test]
    fn a_leading_callsign_without_de_is_not_the_sender_of_the_answer() {
        // W1AW calls DL1XYZ, who sends 599 14; then W1AW answers `DL1XYZ 599 05 05 TU` without DE: the 05 is
        // W1AW's zone, it is not DL1XYZ's, and it is not added to DL1XYZ's exchange
        let t = qso(
            &[
                (1.0, "W1AW DE DL1XYZ 599 14 14 K "),
                (12.0, "DL1XYZ 599 05 05 TU "),
            ],
            &[(0, "W1AW"), (0, "DL1XYZ"), (1, "DL1XYZ")],
        );
        let now = t.view().expect("an exchange");
        assert_eq!(now.field.as_deref(), Some("05"), "{now:?}");
        assert!(
            !now.call_is_sender,
            "no DE: the sender of this exchange is not known"
        );
        assert!(
            now.field_alts.is_empty(),
            "14 is not an alternative reading of 05: {now:?}"
        );
        // the first exchange is DL1XYZ's, named by DE, with its own field
        let first = t.history().first().expect("the exchange before");
        assert_eq!(first.field.as_deref(), Some("14"));
        assert!(first.call_is_sender);
        assert_eq!(first.call.as_deref(), Some("DL1XYZ"));
        // a bare callsign in front of a report starts another exchange whose sender is not known (a report that no rule can
        // attribute is not added to the exchange of a known sender; the decisions of review loop 8 changed this)
        let same = qso(
            &[
                (1.0, "W1AW DE DL1XYZ 599 14 14 K "),
                (12.0, "SP9ABC 599 14 14 K "),
            ],
            &[(0, "W1AW"), (0, "DL1XYZ")],
        );
        assert_eq!(same.view().unwrap().field.as_deref(), Some("14"));
        assert!(!same.view().unwrap().call_is_sender);
        assert_eq!(same.history().len(), 1);
    }

    #[test]
    fn the_callsign_after_de_is_the_sender_of_the_exchange() {
        // SP9ABC calls DL1XYZ, who answers, then SP9ABC answers back: the last callsign the
        // tracker heard is the one that was called, not the one that sent the exchange
        let t = qso(
            &[
                (1.0, "SP9ABC DE DL1XYZ 5NN 14 14 K "),
                (12.0, "DL1XYZ DE SP9ABC 5NN 15 15 K "),
            ],
            &[
                (0, "SP9ABC"),
                (0, "DL1XYZ"),
                (1, "DL1XYZ"),
                (1, "SP9ABC"),
                (1, "DL1XYZ"),
            ],
        );
        let v = t.view().unwrap();
        assert_eq!(
            v.call.as_deref(),
            Some("SP9ABC"),
            "the sender of the second exchange"
        );
        assert!(v.call_is_sender);
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("15"), 2));
        assert!(
            v.field_alts.is_empty(),
            "the zone of the other station is no alternative"
        );
        assert_eq!(t.history().len(), 1);
        assert_eq!(t.history()[0].call.as_deref(), Some("DL1XYZ"));
        assert_eq!(t.history()[0].field.as_deref(), Some("14"));
    }

    #[test]
    fn a_repeat_by_the_same_sender_is_the_same_exchange_and_a_better_reading_is_taken() {
        let t = qso(
            &[
                (1.0, "CQ DE DL1XYZ 5NN 14 "),
                (8.0, "DL1XYZ DE DL1XYZ 5NN 14 "),
            ],
            &[(0, "DL1XY2"), (1, "DL1XYZ")],
        );
        let v = t.view().unwrap();
        assert_eq!(v.call.as_deref(), Some("DL1XYZ"));
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("14"), 2));
        assert!(t.history().is_empty());
        assert!(same_station("DL1XYZ", "DL1XY"));
        assert!(same_station("DL1XYZ", "DL1XQZ"));
        assert!(!same_station("DL1XYZ", "SP9ABC"));
    }

    #[test]
    fn without_de_the_callsign_heard_last_stays_the_call() {
        let t = qso(&[(1.0, "DL1ABC 5NN 14 ")], &[(0, "DL1ABC")]);
        let v = t.view().unwrap();
        assert_eq!(v.call.as_deref(), Some("DL1ABC"));
        assert!(!v.call_is_sender);
    }

    #[test]
    fn a_zone_after_the_report_is_the_field() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_call(Some("DL1ABC".into()));
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 1.0, "DL1ABC 5NN 14 ") {
            t.word(&w);
        }
        let v = t.view().unwrap();
        assert_eq!(v.call.as_deref(), Some("DL1ABC"));
        assert_eq!(
            (v.report.as_deref(), v.field.as_deref(), v.field_seen),
            (Some("5NN"), Some("14"), 1)
        );
    }

    #[test]
    fn a_repeated_field_counts_its_repeats() {
        let t = run(ExchangeFormat::RstZone, &[(1.0, "5NN 14 14 ")]);
        let v = t.view().unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("14"), 2));
        assert!(v.field_alts.is_empty());
    }

    #[test]
    fn a_different_value_within_30_seconds_is_an_alternative_and_a_tie_goes_to_the_newer() {
        let t = run(
            ExchangeFormat::RstZone,
            &[(1.0, "5NN 14 "), (6.0, "5NN 15 ")],
        );
        let v = t.view().unwrap();
        assert_eq!(v.field.as_deref(), Some("15"));
        assert_eq!(v.field_alts, vec!["14".to_string()]);
        // the more often heard value wins over the newer one
        let t = run(
            ExchangeFormat::RstZone,
            &[(1.0, "5NN 14 14 "), (8.0, "5NN 15 ")],
        );
        let v = t.view().unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("14"), 2));
        assert_eq!(v.field_alts, vec!["15".to_string()]);
    }

    #[test]
    fn a_field_glued_to_the_report_is_found() {
        let v = run(ExchangeFormat::RstZone, &[(1.0, "5NN14 ")])
            .view()
            .unwrap();
        assert_eq!(
            (v.report.as_deref(), v.field.as_deref()),
            (Some("5NN"), Some("14"))
        );
    }

    #[test]
    fn cut_numbers_are_shown_in_digits_next_to_the_received_form() {
        let v = run(ExchangeFormat::RstZone, &[(1.0, "ENN 1T ")])
            .view()
            .unwrap();
        assert_eq!(
            (v.report.as_deref(), v.field.as_deref()),
            (Some("ENN"), Some("1T"))
        );
        assert_eq!(display_field("1T", &ExchangeFormat::RstZone), "1T (10)");
        assert_eq!(display_field("14", &ExchangeFormat::RstZone), "14");
        assert_eq!(display_field("5NN", &ExchangeFormat::RstZone), "5NN (599)");
        // a list format has no cut numbers
        assert_eq!(
            display_field("NT", &ExchangeFormat::RstList(vec!["NT".into()])),
            "NT"
        );
        // RU6-4: the digits are the value, the cut form that was sent is the small one
        assert_eq!(
            field_parts("A5", &ExchangeFormat::RstZone),
            ("15".to_string(), Some("A5".to_string()))
        );
        assert_eq!(
            field_parts("14", &ExchangeFormat::RstZone),
            ("14".to_string(), None)
        );
        assert_eq!(
            field_parts("NT", &ExchangeFormat::RstList(vec!["NT".into()])),
            ("NT".to_string(), None)
        );
        assert_eq!(expand_cut_numbers("EA"), Some("51".into()));
        assert_eq!(expand_cut_numbers("14"), None);
        assert_eq!(expand_cut_numbers("1X"), None);
    }

    #[test]
    fn a_report_after_more_than_30_seconds_starts_a_new_exchange() {
        let t = run(
            ExchangeFormat::RstZone,
            &[(1.0, "5NN 14 "), (60.0, "5NN 15 ")],
        );
        let v = t.view().unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("15"), 1));
        assert!(v.field_alts.is_empty());
        assert_eq!(t.history().len(), 1);
        assert_eq!(t.history()[0].field.as_deref(), Some("14"));
    }

    #[test]
    fn a_new_format_starts_over_and_the_same_one_does_not() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 1.0, "5NN 14 ") {
            t.word(&w);
        }
        t.set_format(ExchangeFormat::RstZone);
        assert!(t.view().is_some());
        t.set_format(ExchangeFormat::RstSerial);
        assert!(t.view().is_none() && t.history().is_empty());
    }

    #[test]
    fn serial_and_list_formats() {
        let v = run(ExchangeFormat::RstSerial, &[(1.0, "5NN 123 ")])
            .view()
            .unwrap();
        assert_eq!(v.field.as_deref(), Some("123"));
        let list = ExchangeFormat::RstList(vec!["ON".into(), "BC".into()]);
        let v = run(list.clone(), &[(1.0, "5NN ON ")]).view().unwrap();
        assert_eq!(v.field.as_deref(), Some("ON"));
        // a word that is not in the list is no field
        let v = run(list, &[(1.0, "5NN XX ")]).view().unwrap();
        assert!(v.field.is_none());
    }

    #[test]
    fn words_that_follow_the_exchange_are_not_fields() {
        // "5NN 14 TU 73": 73 is a valid serial but not a repeat of the field
        let v = run(ExchangeFormat::RstSerial, &[(1.0, "5NN 14 TU 73 ")])
            .view()
            .unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("14"), 1));
        assert!(v.field_alts.is_empty());
    }

    #[test]
    fn the_tracker_works_through_push_and_tick() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.tick(0.5);
        for (i, tok) in cw_core::token::encode("5NN 14")
            .unwrap()
            .into_iter()
            .enumerate()
        {
            t.push(0, &DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9));
        }
        assert_eq!(t.view().unwrap().field, None, "the last word is still open");
        t.tick(1.6);
        t.tick(3.0);
        assert_eq!(t.view().unwrap().field.as_deref(), Some("14"));
        t.end_channel(0);
    }

    #[test]
    fn an_answer_that_starts_with_the_senders_callsign_is_not_the_senders_exchange() {
        // `W1AW DE DL1XYZ`, a pause, then `DL1XYZ 599 05 05 TU`: the usual answer of an S&P or DX station
        // (L5-1). With and without the prosign that ends the first over.
        for first in ["W1AW DE DL1XYZ ", "W1AW DE DL1XYZ <AR> "] {
            let t = qso(
                &[(1.0, first), (6.0, "DL1XYZ 599 05 05 TU ")],
                &[(0, "W1AW"), (0, "DL1XYZ")],
            );
            let v = t.view().expect("an exchange");
            assert!(!v.call_is_sender, "{first:?}: {v:?}");
            assert_eq!(v.field.as_deref(), Some("05"));
        }
        // the repeat right behind the sender still is the sender (the case of L4-3)
        let t = qso(
            &[(1.0, "W1AW DE DL1XYZ DL1XYZ 599 14 14 K ")],
            &[(0, "W1AW"), (0, "DL1XYZ")],
        );
        assert!(t.view().unwrap().call_is_sender);
    }

    #[test]
    fn the_sender_text_is_the_callsign_or_a_question_mark() {
        let mut v = ExchangeView::default();
        assert_eq!(v.sender_text(), None);
        v.call = Some("DL1XYZ".into());
        assert_eq!(v.sender_text().as_deref(), Some("?"));
        v.call_is_sender = true;
        assert_eq!(v.sender_text().as_deref(), Some("DL1XYZ"));
    }

    #[test]
    fn the_card_and_the_zone_check_name_the_same_sender() {
        // the CQ WW scene as seen by the station that runs (DL1ABC): `S52AB 5NN 15` is the operator's own exchange (not on the
        // card: the card holds the station he works), `TU 5NN 15` the caller's, and the card follows the caller
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("DL1ABC");
        let mut feed = ChannelWords::new();
        for (t0, text) in [
            (1.0, "CQ TEST DL1ABC TEST "),
            (6.0, "S52AB "),
            (9.0, "S52AB 5NN 15 "),
        ] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        for w in feed_chars(&mut feed, 0, 12.0, "TU ") {
            t.word(&w);
        }
        let held = t.view().expect("the station he works");
        assert_eq!(held.call.as_deref(), Some("S52AB"), "{held:?}");
        assert_eq!(held.field, None, "his own exchange is not collected");
        for w in feed_chars(&mut feed, 0, 13.0, "5NN 15 ") {
            t.word(&w);
        }
        if let Some(w) = feed.end_channel(0) {
            t.word(&w);
        }
        let now = t.view().expect("an exchange");
        assert!(now.call_is_sender, "{now:?}");
        assert_eq!(now.call.as_deref(), Some("S52AB"));
        assert_eq!(now.field.as_deref(), Some("15"));
        assert!(
            t.history().is_empty(),
            "no own exchange in the list: {:?}",
            t.history()
        );
    }

    /// Feeds the parts the way `scene` does.
    fn feed_parts(t: &mut ExchangeTracker, parts: &[(f64, &str)]) {
        let mut feed = ChannelWords::new();
        for (t0, text) in parts {
            for w in feed_chars(&mut feed, 0, *t0, text) {
                t.word(&w);
            }
        }
        if let Some(w) = feed.end_channel(0) {
            t.word(&w);
        }
    }

    #[test]
    fn the_own_call_is_kept_when_the_format_changes_and_is_upper_case() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        assert_eq!(t.own_call(), None);
        t.set_own_call(" dl1abc ");
        assert_eq!(t.own_call(), Some("DL1ABC"));
        t.set_format(ExchangeFormat::RstAny);
        assert_eq!(
            t.own_call(),
            Some("DL1ABC"),
            "a new format keeps who the operator is"
        );
        t.set_own_call("");
        assert_eq!(t.own_call(), None);
    }

    #[test]
    fn the_card_checks_its_zone_as_the_field_is_read() {
        // L7-U4: DL1ABC (zone 14) sends 15 in its exchange (S&P: the card holds the CQ station's exchange); the engine's check comes seconds later, the card knows at once
        let table = crate::cty::CtyTable::parse(
            "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nCzech Republic: 15: 28: EU: 50: -15: -1.0: OK:\n    OK;\n",
        )
        .expect("a table");
        let run = |zone: &str| {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
            t.set_own_call("SP9XYZ");
            feed_parts(
                &mut t,
                &[
                    (1.0, "CQ TEST DL1ABC TEST "),
                    (6.0, "OK1ABC "),
                    (9.0, &format!("OK1ABC 5NN {zone} ")),
                ],
            );
            t.view_checked(&table).expect("an exchange")
        };
        let wrong = run("15");
        assert_eq!(wrong.zone_ok, Some(false), "{wrong:?}");
        let n = wrong.zone_note.expect("a note");
        assert_eq!(
            (n.zone, n.call.as_str(), n.allowed.as_slice()),
            (15, "DL1ABC", &[14][..])
        );
        assert_eq!(run("14").zone_ok, None, "a zone that fits is not marked");
        // cut numbers: T5 is 05, not a zone of Germany either
        assert_eq!(run("1N").zone_ok, Some(false), "1N = 19");
        // another format has no CQ zone
        let mut t = ExchangeTracker::new(ExchangeFormat::RstSerial);
        feed_parts(
            &mut t,
            &[(1.0, "CQ TEST DL1ABC TEST "), (9.0, "OK1ABC 5NN 15 ")],
        );
        assert_eq!(t.view_checked(&table).and_then(|v| v.zone_ok), None);
        // the list under the card is checked the same way
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        feed_parts(
            &mut t,
            &[
                (1.0, "CQ TEST DL1ABC TEST "),
                (6.0, "OK1ABC "),
                (9.0, "OK1ABC 5NN 15 "),
                (14.0, "R 5NN 15 "),
                (40.0, "CQ TEST DL1ABC TEST "),
                (46.0, "OK2ABC "),
                (49.0, "OK2ABC 5NN 14 "),
            ],
        );
        let list = t.previous_last_checked(5, &table);
        assert!(list.iter().any(|v| v.zone_ok == Some(false)), "{list:?}");
    }

    #[test]
    fn previous_last_gives_the_newest_in_order_and_sets_the_side_exchange_in_place() {
        let t = scene("SP9XYZ");
        let all = t.previous();
        assert_eq!(all.len(), 3);
        let two = t.previous_last(2);
        assert_eq!(two.len(), 2);
        for (a, b) in two.iter().zip(&all[1..]) {
            assert!((a.t_start - b.t_start).abs() < 1e-9);
        }
        assert_eq!(t.previous_last(0).len(), 0);
        assert_eq!(t.previous_last(10).len(), 3);
    }

    /// The CQ WW scene as heard by a station that searches and pounces (SP9XYZ).
    fn scene(own: &str) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call(own);
        let mut feed = ChannelWords::new();
        for (t0, text) in [
            (1.0, "CQ TEST DL1ABC TEST "),
            (8.0, "OK1ABC "),
            (14.0, "OK1ABC 5NN 14 "),
            (22.0, "R 5NN 15 TU "),
            (32.0, "S52AB "),
            (38.0, "S52AB 5NN 14 "),
            (46.0, "TU 5NN 15 "),
        ] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        if let Some(w) = feed.end_channel(0) {
            t.word(&w);
        }
        t
    }

    #[test]
    fn in_s_and_p_the_card_stays_on_the_cq_station_and_the_others_go_to_the_list() {
        let t = scene("SP9XYZ");
        let now = t.view().expect("an exchange");
        assert_eq!(now.call.as_deref(), Some("DL1ABC"), "{now:?}");
        assert!(now.call_is_sender);
        assert_eq!(now.field.as_deref(), Some("14"));
        // the list, oldest first: the CQ station's earlier exchange, then the answer of OK1ABC, then S52AB's (still open)
        let list: Vec<(Option<String>, Option<String>)> = t
            .previous()
            .iter()
            .map(|v| (v.sender_text(), v.field.clone()))
            .collect();
        assert_eq!(
            list,
            [
                (Some("DL1ABC".to_string()), Some("14".to_string())),
                (Some("OK1ABC".to_string()), Some("15".to_string())),
                (Some("S52AB".to_string()), Some("15".to_string())),
            ],
            "{list:?}"
        );
    }

    /// UX38c-1 (CR38c-6): the QSO starts of the card: a `CQ` after a `CQ` with no exchange between is one start; the first exchange
    /// after a `TU` is the next one; the list of the start times is bounded and the oldest of it read as over.
    #[test]
    fn the_qso_starts_count_a_cq_once_and_the_first_exchange_after_a_tu() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        let mut feed = ChannelWords::new();
        for (t0, text) in [(1.0, "CQ TEST DL1ABC TEST "), (5.0, "CQ TEST DL2XYZ TEST ")] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        assert_eq!(
            t.qso_nexts(),
            1,
            "two CQs with no exchange between: one start"
        );
        assert!(t.qso_next_at(0).is_some());
        for (t0, text) in [
            (10.0, "DE OK1ABC 5NN 14 "),
            (14.0, "TU "),
            (18.0, "DE S52AB 5NN 14 "),
        ] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        assert_eq!(
            t.qso_nexts(),
            2,
            "the first exchange after the TU starts the next QSO"
        );
        assert!(
            t.qso_next_at(1).is_some_and(|x| x > 14.0),
            "{:?}",
            t.qso_next_at(1)
        );
        assert_eq!(t.qso_next_at(2), None, "no third start yet");
        // a long run of QSOs: the start times are kept up to the bound, the older ones read as over
        for i in 0..600 {
            let t0 = 100.0 + f64::from(i) * 20.0;
            // another caller each time (the exchange of the same caller is the same one)
            let call = if i % 2 == 0 { "OK1ABC" } else { "S52AB" };
            let report = format!("DE {call} 5NN 12 ");
            for (dt, text) in [(0.0, "TU "), (4.0, report.as_str())] {
                for w in feed_chars(&mut feed, 0, t0 + dt, text) {
                    t.word(&w);
                }
            }
        }
        assert_eq!(t.qso_nexts(), 602);
        assert!(t.qso_next_buffered() <= super::QSO_STARTS_KEPT);
        assert_eq!(
            t.qso_next_at(0),
            Some(f64::NEG_INFINITY),
            "an old start reads as over"
        );
        assert!(t.qso_next_at(601).is_some_and(|x| x.is_finite()));
    }

    #[test]
    fn an_exchange_on_the_side_is_no_new_qso_on_the_card() {
        // D-5 (UX38c-1): the exchange of another station started on the side (S&P) after the CQ station's exchange, with no QSO ended
        // in between, is still the same QSO: the QSO starts do not move (a swap made for the CQ station's exchange holds for it).
        // In the S&P scene OK1ABC's `R 5NN 15 TU` at 22 s starts its exchange on the side.
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        let mut feed = ChannelWords::new();
        for (t0, text) in [
            (1.0, "CQ TEST DL1ABC TEST "),
            (8.0, "OK1ABC "),
            (14.0, "OK1ABC 5NN 14 "),
        ] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        let starts = t.qso_nexts();
        assert_eq!(
            t.view().and_then(|v| v.call).as_deref(),
            Some("DL1ABC"),
            "the card holds the CQ station"
        );
        for w in feed_chars(&mut feed, 0, 22.0, "R 5NN 15 TU ") {
            t.word(&w);
        }
        assert_eq!(
            t.qso_nexts(),
            starts,
            "no QSO start: the side exchange came before the TU of this QSO"
        );
        assert_eq!(
            t.view().and_then(|v| v.call).as_deref(),
            Some("DL1ABC"),
            "the card stays on the CQ station"
        );
        assert!(
            t.previous()
                .iter()
                .any(|v| v.sender_text().as_deref() == Some("OK1ABC")),
            "OK1ABC's exchange is on the side"
        );
    }

    #[test]
    fn the_card_says_when_it_is_pinned_to_the_cq_station() {
        // L7-B2: S&P with a CQ heard: the CQ station's exchange; a run or no CQ: the last exchange heard
        assert!(scene("SP9XYZ").view().expect("a card").pinned);
        assert!(!scene("DL1ABC").view().expect("a card").pinned);
        assert!(
            scene("").view().expect("a card").pinned,
            "an empty own call pins too (the hint beside the card says where to enter it)"
        );
    }

    #[test]
    fn a_portable_suffix_on_the_operators_own_cq_is_no_pinned_cq_station() {
        // T38.6b: `SP9XYZ` in the configuration and `SP9XYZ/P` heard as the CQ station are one operator (the suffix is left
        // out), so the card is not pinned to that CQ station. Only a sender one character away from `SP9XYZ/P` with another
        // suffix (`SP9XYZ/Q`, not a real portable suffix) tells the two readings apart: the operator's own exchanges are
        // skipped before they could be pinned, so no realistic scene does (see the report). Control: a foreign operator pins.
        let pinned_to = |own: &str| {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
            t.set_own_call(own);
            feed_parts(
                &mut t,
                &[
                    (1.0, "CQ TEST SP9XYZ/P TEST "),
                    (8.0, "DL1ABC DE SP9XYZ/Q 5NN 14 "),
                ],
            );
            t.view().expect("an exchange").pinned
        };
        assert!(
            pinned_to("DL1ABC"),
            "control: a foreign operator pins the card to the CQ station"
        );
        assert!(
            !pinned_to("SP9XYZ"),
            "the operator's own CQ with /P does not pin"
        );
    }

    #[test]
    fn the_operator_who_runs_sees_the_callers_on_the_card() {
        // the CQ station is the operator: the card follows the caller (as before)
        let t = scene("DL1ABC");
        let now = t.view().expect("an exchange");
        assert_eq!(now.call.as_deref(), Some("S52AB"), "{now:?}");
        assert_eq!(now.field.as_deref(), Some("15"));
        // a callsign of the same station with one wrong character counts as the operator
        let t = scene("DL1AB");
        assert_eq!(t.view().and_then(|v| v.call).as_deref(), Some("S52AB"));
        // nobody heard calling CQ: nothing is pinned
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for (t0, text) in [(1.0, "OK1ABC 5NN 14 "), (5.0, "S52AB 5NN 15 ")] {
            for w in feed_chars(&mut feed, 0, t0, text) {
                t.word(&w);
            }
        }
        if let Some(w) = feed.end_channel(0) {
            t.word(&w);
        }
        assert_eq!(t.view().and_then(|v| v.field).as_deref(), Some("15"));
        assert_eq!(
            t.history().len(),
            1,
            "the two callers are two exchanges, not one merged (L8-a2): {:?}",
            t.history()
        );
    }

    const L8_TABLE: &str = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nPoland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP,SQ;\nCzech Republic: 15: 28: EU: 50: -15: -1.0: OK:\n    OK;\n";

    fn l8_run(parts: &[(f64, &str)], own: &str) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call(own);
        feed_parts(&mut t, parts);
        t
    }

    #[test]
    fn the_other_stations_bare_report_does_not_vote_into_the_de_senders_exchange() {
        // L8-a1: `SP9ABC DE DL1XYZ 5NN 14`, then the other station's bare `5NN 15` in a later over
        let table = crate::cty::CtyTable::parse(L8_TABLE).expect("a table");
        for answer in ["5NN 15 ", "5NN 15 TU ", "R 5NN 15 ", "TU 5NN 15 "] {
            for own in ["", "SP9XYZ"] {
                let t = l8_run(&[(1.0, "SP9ABC DE DL1XYZ 5NN 14 "), (8.0, answer)], own);
                let v = t.view_checked(&table).expect("an exchange");
                assert_eq!(v.zone_ok, None, "{answer} own {own}: {v:?}");
                assert!(!v.call_is_sender, "{answer}: {v:?}");
                let prev = t.previous_last_checked(5, &table);
                assert!(prev.iter().all(|p| p.zone_ok != Some(false)), "{prev:?}");
                // DL1XYZ's own exchange is the one before, with its zone
                assert_eq!(
                    t.history().first().and_then(|h| h.field.clone()).as_deref(),
                    Some("14")
                );
            }
        }
    }

    #[test]
    fn without_a_cq_every_caller_has_an_exchange_of_its_own() {
        // L8-a2: a runner that only sends `TU DL1ABC`; three callers, each with an exchange
        let t = l8_run(
            &[
                (1.0, "S52AB 5NN 14 "),
                (8.0, "TU 5NN 15 "),
                (14.0, "TU DL1ABC "),
                (20.0, "OK1ABC "),
                (23.0, "OK1ABC 5NN 14 "),
                (29.0, "TU 5NN 15 "),
                (35.0, "TU DL1ABC "),
                (41.0, "EA3XYZ 5NN 14 "),
                (47.0, "TU 5NN 14 "),
            ],
            "SP9XYZ",
        );
        let now = t.view().expect("an exchange");
        assert_eq!(now.field.as_deref(), Some("14"), "{now:?}");
        assert_eq!(
            now.field_seen, 1,
            "one reading, not the zones of four stations"
        );
        assert!(t.history().len() >= 3, "{:?}", t.history());
        assert!(
            t.history().iter().all(|h| h.field_seen == 1),
            "{:?}",
            t.history()
        );
    }

    #[test]
    fn a_caller_who_corrects_his_callsign_is_not_the_cq_station() {
        // L8-d2: S&P; the runner busts the call, the caller sends his own callsign twice and his zone
        let table = crate::cty::CtyTable::parse(L8_TABLE).expect("a table");
        let t = l8_run(
            &[
                (1.0, "CQ TEST DL1XYZ TEST "),
                (7.0, "OK1ABC "),
                (10.0, "OK1ABD 5NN 14 "),
                (14.0, "OK1ABC OK1ABC 5NN 15 "),
            ],
            "SP9XYZ",
        );
        for v in t
            .previous_last_checked(5, &table)
            .iter()
            .chain(t.view_checked(&table).iter())
        {
            assert_ne!(v.zone_ok, Some(false), "{v:?}");
        }
        let side = t.previous().pop().expect("the caller's exchange");
        assert_eq!(side.call.as_deref(), Some("OK1ABC"), "{side:?}");
        assert_eq!(side.field.as_deref(), Some("15"));
        assert!(side.call_is_sender);
        // a run: the card holds the caller, not the operator
        let t = l8_run(
            &[
                (1.0, "CQ TEST SP9XYZ TEST "),
                (7.0, "DL1ABD 5NN 15 "),
                (12.0, "DL1ABC DL1ABC 5NN 14 14 "),
            ],
            "SP9XYZ",
        );
        let v = t.view_checked(&table).expect("an exchange");
        assert_eq!(v.call.as_deref(), Some("DL1ABC"), "{v:?}");
        assert_eq!(v.field.as_deref(), Some("14"));
        assert_eq!(v.zone_ok, None, "{v:?}");
    }

    #[test]
    fn in_a_run_the_card_holds_the_station_worked_and_not_the_operators_own_exchange() {
        // decision 2026-11-30: own overs are left out of the card and the lists
        let t = l8_run(
            &[(1.0, "CQ TEST SP9XYZ TEST "), (6.0, "DL1ABC 5NN 14 ")],
            "SP9XYZ",
        );
        let v = t.view().expect("the station worked");
        assert_eq!(v.call.as_deref(), Some("DL1ABC"), "{v:?}");
        assert_eq!((v.report.clone(), v.field.clone()), (None, None));
        assert!(t.previous().is_empty(), "{:?}", t.previous());
        // the caller's answer takes the card; the operator's next exchange does not enter the list
        let t = l8_run(
            &[
                (1.0, "CQ TEST SP9XYZ TEST "),
                (6.0, "DL1ABC 5NN 14 "),
                (10.0, "TU 5NN 14 "),
                (16.0, "OK1ABC 5NN 14 "),
            ],
            "SP9XYZ",
        );
        let v = t.view().expect("the next station");
        assert_eq!(v.call.as_deref(), Some("OK1ABC"), "{v:?}");
        assert_eq!(
            t.previous().len(),
            1,
            "only the caller's exchange: {:?}",
            t.previous()
        );
        assert_eq!(t.previous()[0].call.as_deref(), Some("DL1ABC"));
        // the own callsign from the callsign tracker never replaces the station on the card
        let mut t = t;
        t.set_call(Some("SP9XYZ".into()));
        assert_eq!(t.view().unwrap().call.as_deref(), Some("OK1ABC"));
    }

    #[test]
    fn forgetting_the_station_ends_the_cq_station_and_the_exchange_being_collected() {
        // L8-a3: a retune; the new frequency's callers are not answers of the old CQ station
        let mut t = l8_run(
            &[(1.0, "CQ TEST DL1XYZ TEST "), (7.0, "OK1ABC 5NN 14 ")],
            "SP9XYZ",
        );
        assert!(t.view().expect("the card").pinned);
        t.forget_station();
        assert!(
            t.view().is_some(),
            "the card keeps the last exchange until the next report"
        );
        feed_parts(&mut t, &[(40.0, "SP9ABC 5NN 15 ")]);
        let v = t.view().expect("an exchange");
        assert!(!v.pinned, "{v:?}");
        assert!(!v.call_is_sender, "no CQ station to attribute it to: {v:?}");
        assert_eq!(t.history().len(), 1, "the earlier exchange is listed");
        // the last channel closing does the same
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        let mut feed = ChannelWords::new();
        for (t0, text) in [(1.0, "CQ TEST DL1XYZ TEST ")] {
            for (i, tok) in cw_core::token::encode(text.trim_end())
                .unwrap()
                .into_iter()
                .enumerate()
            {
                t.push(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
            }
        }
        let _ = &mut feed;
        t.end_channel(0);
        assert_eq!(t.rule.cq_station(5.0), None);
    }

    /// Pushes the words as a station keys them with dots of `dot_s` seconds, `rest_s` after the last key-up (`end`): the stamps of the neural decoder.
    fn key(t: &mut ExchangeTracker, end: &mut f64, rest_s: f64, dot_s: f64, text: &str) {
        let mut at = *end + rest_s;
        for token in cw_core::token::encode(text).unwrap() {
            if token == cw_core::token::SPACE {
                t.push(0, &DecodedChar::new(token, *end + 8.0 * dot_s, 0.9));
                at += 4.0 * dot_s;
                continue;
            }
            *end = at + crate::wf_letters::length_dots(token) * dot_s;
            t.push(0, &DecodedChar::new(token, *end + 3.0 * dot_s, 0.9));
            at = *end + 3.0 * dot_s;
        }
        let space = DecodedChar::new(cw_core::token::SPACE, *end + 8.0 * dot_s, 0.9);
        t.push(0, &space);
    }

    #[test]
    fn a_callsign_repeated_after_a_short_pause_was_read_twice() {
        // T67.46d: the caller sends his callsign, the run station answers with it 0.8 s later
        let repeated = |stamp: Option<Stamp>, rest_s: f64, dot_s: f64| {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstSerial);
            t.set_stamp(stamp);
            let mut end = 1.0;
            key(&mut t, &mut end, 1.0, dot_s, "CQ TEST DL1ABC");
            key(&mut t, &mut end, 1.0, dot_s, "K1ABD");
            key(&mut t, &mut end, rest_s, dot_s, "K1ABD 5NN 428");
            t.repeated("K1ABD")
        };
        let neural = Some(Stamp::AfterEnd);
        for rest_s in [0.8, 0.9, 1.0, 1.2, 1.5, 1.7, 2.5] {
            assert!(repeated(neural, rest_s, 0.04), "{rest_s} s at 30 WPM");
        }
        // one hand, also a slow one and one that leaves long spaces
        for (rest_s, dot_s) in [(0.28, 0.04), (0.5, 0.04), (0.47, 0.067), (0.85, 0.067)] {
            assert!(!repeated(neural, rest_s, dot_s), "{rest_s} s, dot {dot_s}");
        }
        // RTTY knows only the over
        assert!(!repeated(None, 1.0, 0.04));
        assert!(repeated(None, 2.5, 0.04));
    }

    #[test]
    fn the_stamp_of_the_letters_stays_with_another_format() {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstSerial);
        assert_eq!(t.stamp(), Some(Stamp::AfterEnd));
        t.set_stamp(None);
        t.set_format(ExchangeFormat::RstZone);
        assert_eq!(t.stamp(), None);
    }

    #[test]
    fn a_line_break_ends_the_transmission_at_once_for_the_sender_rule() {
        // L8-a8: RTTY, the answer comes after a carriage return and less than the pause after the exchange
        let run = |line_break: bool| {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
            let push = |t: &mut ExchangeTracker, t0: f64, text: &str| {
                for (i, tok) in cw_core::token::encode(text)
                    .expect("tokens")
                    .into_iter()
                    .enumerate()
                {
                    t.push(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
                }
            };
            push(&mut t, 10.0, "SP9ABC DE DL1XYZ 5NN 14");
            let sep = if line_break {
                DecodedChar::line_break(12.4, 0.9)
            } else {
                DecodedChar::new(cw_core::token::SPACE, 12.4, 0.9)
            };
            t.push(0, &sep);
            push(&mut t, 12.6, "5NN 15");
            t.end_channel(0);
            t
        };
        let merged = run(false);
        assert!(merged.view().expect("an exchange").call_is_sender);
        assert!(merged.history().is_empty());
        let broken = run(true);
        assert!(!broken.view().expect("an exchange").call_is_sender);
        assert_eq!(broken.history().len(), 1);
    }

    #[test]
    fn an_exchange_has_the_time_its_paragraph_has_in_the_text() {
        // L6-U5: the list of previous exchanges shows the time of the start of the transmission, not of its end
        let t = scene("SP9XYZ");
        let times: Vec<f64> = t.previous().iter().map(|v| v.t_start).collect();
        // the scene's transmissions with a report start at 14 s, 22 s and 46 s, and the card's at 38 s (the callsign in front of
        // the report is the first word of its transmission)
        assert_eq!(times.len(), 3, "{times:?}");
        for (got, want) in times.iter().zip([14.0, 22.0, 46.0]) {
            assert!(
                (*got - want).abs() < 0.5,
                "{times:?} vs the starts of the scene's transmissions"
            );
        }
        assert!(
            times.windows(2).all(|w| w[0] < w[1]),
            "oldest first: {times:?}"
        );
        let now = t.view().expect("the card");
        assert!((now.t_start - 38.0).abs() < 0.5, "{now:?}");
        assert!(now.t_start < now.t_last);
    }

    /// The run station heard after `CQ TEST` (T38.6b): `CQ TEST` ends at 1.6 s, so `DL1ABC` starting at `t0` comes after a pause
    /// of `t0 - 1.6` seconds. The callsign after a pause up to [`crate::sender::RUN_KEEP_GAP_S`] is the run station; after a
    /// longer one it is not.
    fn cq_test_then_call(gap: f64) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 1.0, "CQ TEST ") {
            t.word(&w);
        }
        for w in feed_chars(&mut feed, 0, 1.6 + gap, "DL1ABC ") {
            t.word(&w);
        }
        t
    }

    #[test]
    fn cq_test_then_a_callsign_after_a_1_7_s_pause_is_the_run_station() {
        let t = cq_test_then_call(1.7);
        assert_eq!(t.rule.cq_station(4.5), Some("DL1ABC"));
    }

    #[test]
    fn cq_test_then_a_callsign_after_a_3_5_s_pause_is_not_the_run_station() {
        let t = cq_test_then_call(3.5);
        assert_eq!(t.rule.cq_station(4.5), None);
    }

    /// `CQ UP` (the pile-up's call without a DX callsign, T38.12), then a pause of `gap` seconds, then `DL1ABC`.
    fn cq_up_then_call(word: &str, gap: f64) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 0.0, &format!("CQ {word} ")) {
            t.word(&w);
        }
        for w in feed_chars(&mut feed, 0, 0.6 + gap, "DL1ABC ") {
            t.word(&w);
        }
        t
    }

    #[test]
    fn cq_up_then_a_callsign_in_the_next_over_is_not_the_run_station() {
        // T38.12: `UP` (and `QRZ`) that end the over close the window after `CQ` when no callsign was in it; the caller who answers
        // in the next over is not shown as the station that runs (the scene `CQ UP`, pause of 1.6 s, `DL1ABC 5NN 14`)
        for word in ["UP", "QRZ"] {
            for gap in [2.0, 2.5] {
                let t = cq_up_then_call(word, gap);
                assert_eq!(t.run_station(), None, "{word} after {gap} s");
            }
        }
    }

    #[test]
    fn cq_up_then_a_callsign_in_the_same_over_is_the_run_station() {
        // T38.12 (narrowed 2026-12-03): inside one over `UP` does not end the window, so `CQ UP DL1ABC` (a pause shorter than an
        // over, as the word gap of the same transmission) gives `DL1ABC` as the run station, the same as `CQ UP DE DL1ABC`
        for word in ["UP", "QRZ"] {
            for gap in [0.5, 1.0] {
                let t = cq_up_then_call(word, gap);
                assert_eq!(t.run_station(), Some("DL1ABC"), "{word} after {gap} s");
            }
        }
    }

    #[test]
    fn cq_with_a_call_then_up_keeps_that_run_station() {
        // `CQ DL1ABC UP`: the window was used by the callsign; `UP` after it changes nothing
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 0.0, "CQ DL1ABC UP ") {
            t.word(&w);
        }
        assert_eq!(t.run_station(), Some("DL1ABC"));
    }

    #[test]
    fn a_cq_that_ends_the_transmission_names_nobody_after_a_short_pause() {
        // L8-a4: `CQ` is the last word of its over; the next over's callsign is not the run station, whatever the pause
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 1.0, "CQ ") {
            t.word(&w);
        }
        for w in feed_chars(&mut feed, 0, 2.8, "S52AB ") {
            t.word(&w);
        }
        assert_eq!(t.rule.cq_station(3.5), None);
    }

    #[test]
    fn a_run_station_already_named_keeps_its_place_when_a_caller_comes_after_a_short_pause() {
        // T38.6b review: the longer window must not hand the run role to a caller who answers `CQ TEST DL1ABC TEST` within the
        // keep gap: the window was used up by `DL1ABC`
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, 1.0, "CQ TEST DL1ABC TEST ") {
            t.word(&w);
        }
        for w in feed_chars(&mut feed, 0, 5.4, "S52AB ") {
            t.word(&w);
        }
        assert_eq!(t.rule.cq_station(7.0), Some("DL1ABC"));
    }

    #[test]
    fn a_cq_with_a_call_and_a_pause_keeps_the_run_station_when_the_caller_comes_after_de() {
        // T38.6b review (1), CW 18 WPM: `CQ DL1ABC`, 2 s pause, `DL1ABC DE S52AB K`. The window was used up by DL1ABC, so the
        // `DE` after the pause does not reopen it: DL1ABC runs, S52AB calls
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        feed_parts(
            &mut t,
            &[(0.0, "CQ DL1ABC "), (2.8, "DL1ABC DE S52AB K 5NN 14 ")],
        );
        assert_eq!(t.run_station(), Some("DL1ABC"));
        assert_eq!(t.view().and_then(|v| v.call).as_deref(), Some("S52AB"));
    }

    #[test]
    fn rtty_cq_with_a_call_twice_and_a_pause_keeps_the_run_station_when_the_caller_comes_after_de()
    {
        // T38.6b review (1), RTTY: `CQ DL1ABC DL1ABC`, 2 s pause, `DE S52AB S52AB`
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        feed_parts(
            &mut t,
            &[(0.0, "CQ DL1ABC DL1ABC "), (3.5, "DE S52AB S52AB 5NN 14 ")],
        );
        assert_eq!(t.run_station(), Some("DL1ABC"));
        assert_eq!(t.view().and_then(|v| v.call).as_deref(), Some("S52AB"));
    }

    #[test]
    fn the_operators_own_callsign_after_cq_in_a_later_over_is_not_the_run_station() {
        // T38.6b review (2): S&P, `CQ TEST` with the call unread, 1.8 s later SP9XYZ (the operator) calls with its own call: the
        // operator did not send the CQ, so the card does not show him as the run station
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        feed_parts(&mut t, &[(0.0, "CQ TEST "), (2.4, "SP9XYZ 5NN 14 ")]);
        assert_eq!(t.run_station(), None);
        assert_eq!(t.own_run_call(), None);
    }

    #[test]
    fn the_operators_own_cq_in_the_same_over_makes_him_the_run_station() {
        // RC-7: the operator sends `CQ TEST SP9XYZ TEST` in one over: he runs
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ");
        feed_parts(&mut t, &[(0.0, "CQ TEST SP9XYZ TEST ")]);
        assert_eq!(t.run_station(), Some("SP9XYZ"));
        assert_eq!(t.own_run_call(), Some("SP9XYZ"));
    }

    #[test]
    fn a_line_break_after_cq_closes_the_window_of_the_run_station() {
        // T38.6b review (3), RTTY: `CQ TEST` ends its line with no callsign after CQ; the callsign on the next line is not the run
        // station (the line break ends the transmission, and the window with it)
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        let push = |t: &mut ExchangeTracker, t0: f64, text: &str| {
            for (i, tok) in cw_core::token::encode(text)
                .expect("tokens")
                .into_iter()
                .enumerate()
            {
                t.push(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
            }
        };
        push(&mut t, 0.0, "CQ TEST");
        t.push(0, &DecodedChar::line_break(0.8, 0.9));
        push(&mut t, 1.0, "DL1ABC DL1ABC");
        assert_eq!(t.run_station(), None);
    }

    /// Pushes `text` as decoded letters from `t0` (0.1 s per letter, a space is a word break).
    fn push_letters(t: &mut ExchangeTracker, t0: f64, text: &str) {
        for (i, tok) in cw_core::token::encode(text)
            .expect("tokens")
            .into_iter()
            .enumerate()
        {
            t.push(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
        }
    }

    #[test]
    fn rtty_cq_test_with_a_garbled_call_and_a_line_break_does_not_take_the_next_call() {
        // T38.6b review 3, scene 1: `CQ TEST DL1A,` (the call garbled), a line break, then `S52AB` starts the next line: the window of
        // the CQ station is closed by the break, so S52AB is not the run station (`?`)
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ TEST DL1A,");
        t.push(0, &DecodedChar::line_break(1.6, 0.9));
        push_letters(&mut t, 2.0, "S52AB");
        assert_eq!(t.run_station(), None);
    }

    #[test]
    fn rtty_cq_test_a_line_break_and_de_call_twice_make_the_caller_the_run_station() {
        // T38.6b (restored after review 3), scene 3: `CQ TEST`, a line break, `DE DL1ABC DL1ABC` on the next line: the line starts
        // with `DE`, so the window the pause would keep stays open and DL1ABC runs
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ TEST");
        t.push(0, &DecodedChar::line_break(0.8, 0.9));
        push_letters(&mut t, 1.0, "DE DL1ABC DL1ABC");
        assert_eq!(t.run_station(), Some("DL1ABC"));
    }

    #[test]
    fn rtty_cq_test_a_line_break_de_call_twice_keeps_the_window_only_for_a_short_pause() {
        // review of round 2: `CQ TEST`, break, `DE S52AB S52AB` (no call after `CQ`): S52AB is the sender of the line after the CQ,
        // so it runs (the `DE` exception of the line break); after a pause over 3 s the window is over as for any pause, and no
        // one runs
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ TEST");
        t.push(0, &DecodedChar::line_break(0.8, 0.9));
        push_letters(&mut t, 1.0, "DE S52AB S52AB");
        assert_eq!(t.run_station(), Some("S52AB"));
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ TEST");
        t.push(0, &DecodedChar::line_break(0.8, 0.9));
        push_letters(&mut t, 6.0, "DE S52AB S52AB");
        assert_eq!(t.run_station(), None);
    }

    #[test]
    fn rtty_cq_test_with_a_garbled_call_and_a_de_line_does_not_take_the_caller_as_run_station() {
        // T38.6b review 4, scene (e): `CQ TEST DL1A,` (the call of the CQ line is garbled but it has the shape of a callsign), a
        // line break, then `DE S52AB S52AB`: the CQ line had a callsign, so the `DE` line is the caller's line and closes the
        // window of the CQ station (`?`); S52AB is the caller, not the run station
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ TEST DL1A,");
        t.push(0, &DecodedChar::line_break(1.6, 0.9));
        push_letters(&mut t, 2.0, "DE S52AB S52AB 5NN 14");
        assert_eq!(t.run_station(), None);
        assert_eq!(t.view().and_then(|v| v.call).as_deref(), Some("S52AB"));
    }

    #[test]
    fn rtty_cq_cq_test_and_a_line_break_do_not_take_the_next_line() {
        // T38.6b review 4, scene (d): `CQ CQ TEST`, a line break, `DL1ABC DL1ABC`: the window of the second CQ is ended by the
        // break, the callsign on the next line is not the run station (`?`)
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        push_letters(&mut t, 0.0, "CQ CQ TEST");
        t.push(0, &DecodedChar::line_break(1.2, 0.9));
        push_letters(&mut t, 1.6, "DL1ABC DL1ABC");
        assert_eq!(t.run_station(), None);
    }

    #[test]
    fn the_operators_call_with_a_portable_suffix_is_his_own_on_the_card_both_ways() {
        // T38.6b review 2 with the suffixes (`/P`, `/M`): the configuration with the suffix and the call sent without it, and the
        // other way round, are the same operator; another callsign is not
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("sp9xyz/p");
        assert_eq!(t.role_of("SP9XYZ", 0.0), Role::Own);
        assert_eq!(t.role_of("SP9XYZ/P", 0.0), Role::Own);
        assert_eq!(t.role_of("SP9XYZ/M", 0.0), Role::Own);
        assert_eq!(
            t.role_of("SP9XYW", 0.0),
            Role::Own,
            "one letter off is still near, as before"
        );
        assert_eq!(t.role_of("DL1ABC", 0.0), Role::Unknown);
        t.set_own_call("SP9XYZ");
        assert_eq!(t.role_of("SP9XYZ/M", 0.0), Role::Own);
    }

    #[test]
    fn a_later_cq_of_the_operator_with_a_suffix_is_not_the_run_station_both_ways() {
        // the window of `CQ TEST` stays open over a 1.9 s pause (the control: DL1ABC takes it); the operator's own call, sent with or
        // without its suffix in a later over, does not
        for (own, sent) in [("SP9XYZ/P", "SP9XYZ"), ("SP9XYZ", "SP9XYZ/P")] {
            let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
            t.set_own_call(own);
            feed_parts(&mut t, &[(0.0, "CQ TEST ")]);
            let reply = format!("{sent} 5NN 14 ");
            feed_parts(&mut t, &[(2.4, reply.as_str())]);
            assert_eq!(t.run_station(), None, "own {own}, sent {sent}");
            assert_eq!(t.own_run_call(), None, "own {own}, sent {sent}");
        }
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("SP9XYZ/P");
        feed_parts(&mut t, &[(0.0, "CQ TEST "), (2.4, "DL1ABC 5NN 14 ")]);
        assert_eq!(
            t.run_station(),
            Some("DL1ABC"),
            "the control: another call takes the window"
        );
    }

    #[test]
    fn the_operators_own_cq_with_a_suffix_in_one_over_makes_him_the_run_station() {
        // RC-7 with a suffix: `CQ TEST SP9XYZ/M TEST` in one over, the own call is `SP9XYZ` (or lower case): he runs
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call("sp9xyz");
        feed_parts(&mut t, &[(0.0, "CQ TEST SP9XYZ/M TEST ")]);
        assert_eq!(t.run_station(), Some("SP9XYZ/M"));
        // `own_run_call` is the operator's configured call (upper case), as the card shows it
        assert_eq!(t.own_run_call(), Some("SP9XYZ"));
    }

    /// The exchanges of every format but a two-field one, read from the same texts: what the tracker holds, as one line each.
    fn unchanged_summary() -> String {
        let list: Vec<String> = ["CA", "TN", "ON", "SK"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let formats = [
            ExchangeFormat::RstZone,
            ExchangeFormat::RstSerial,
            ExchangeFormat::RstList(list.clone()),
            ExchangeFormat::RstAny,
            ExchangeFormat::RstItuZone,
            ExchangeFormat::RstPower,
            ExchangeFormat::RstAge,
            ExchangeFormat::OneOf(vec![
                ExchangeFormat::RstList(list),
                ExchangeFormat::RstSerial,
            ]),
        ];
        let texts: [&[(f64, &str)]; 6] = [
            &[
                (1.0, "CQ TEST DL1ABC DL1ABC "),
                (6.0, "DL1ABC DE W1AW 599 05 CA 05 CA K "),
            ],
            &[
                (1.0, "W1AW DE DL1XYZ 599 14 14 K "),
                (12.0, "DL1XYZ 599 05 TN 05 TN TU 73 "),
            ],
            &[
                (1.0, "DL1ABC 5NN 001 001 "),
                (9.0, "DL1ABC DE W1AW 5NN 073 SK 73 "),
            ],
            &[
                (1.0, "CQ DE DL1XYZ 5NN 14 5NN 15 TU "),
                (8.0, "SP9ABC 599 100 K "),
            ],
            &[
                (1.0, "DL1ABC DE W1AW 599 ON 05 ON 05 "),
                (7.0, "W1AW 5NN 25 5NN 25 "),
            ],
            &[
                (1.0, "CQ CQ DE W1AW "),
                (4.0, "W1AW DE DL1ABC 599 1T5 K "),
                (9.0, "DL1ABC 5NN 5NN 12 12 12 "),
            ],
        ];
        let mut out = String::new();
        for (fi, f) in formats.iter().enumerate() {
            for (ti, parts) in texts.iter().enumerate() {
                let t = run(f.clone(), parts);
                let line = |v: &ExchangeView| {
                    format!(
                        "{:?}|{:?}|{:?}|{}|{:?}|{:.2}|{:.2}|{:?}|{:?}|{:?}|{}",
                        v.call,
                        v.report,
                        v.field,
                        v.field_seen,
                        v.field_alts,
                        v.t_last,
                        v.t_start,
                        v.role,
                        v.evidence,
                        v.lead,
                        v.call_is_sender
                    )
                };
                out.push_str(&format!(
                    "{fi}.{ti} now: {}\n",
                    t.view().as_ref().map_or("-".into(), line)
                ));
                for h in t.history() {
                    out.push_str(&format!("{fi}.{ti} hist: {}\n", line(h)));
                }
            }
        }
        out
    }

    /// FNV-1a over the bytes of `s`.
    fn fnv1a(s: &str) -> u64 {
        s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn the_exchanges_of_every_other_format_are_read_bit_for_bit_as_before_the_second_field() {
        // T52.9: the readings of `RstZone`, `RstSerial`, `RstList`, `RstAny`, `RstItuZone`, `RstPower`, `RstAge` and `OneOf` from six
        // texts (88 lines: the exchange now and the finished ones). The hash was taken from the tracker as it was before the second
        // field (HEAD 53fb284) and the lines are the same; no exchange but an `AllOf` has a second field.
        let s = unchanged_summary();
        assert_eq!(s.lines().count(), 88);
        assert_eq!(fnv1a(&s), 0x6990_7057_3779_15a3, "{s}");
    }

    fn two_fields() -> ExchangeFormat {
        let list = ["CA", "TN", "ON", "NT", "PE"].iter().map(|s| s.to_string());
        ExchangeFormat::AllOf(vec![
            ExchangeFormat::RstZone,
            ExchangeFormat::RstList(list.collect()),
        ])
    }

    #[test]
    fn the_second_field_of_a_two_field_exchange_is_read_apart_from_the_first_in_either_order() {
        for text in [
            "W1AW DE DL1XYZ 599 05 CA 05 CA K ",
            "W1AW DE DL1XYZ 599 05 05 CA CA K ",
            "W1AW DE DL1XYZ 599 CA 05 CA 05 K ",
        ] {
            let t = run(two_fields(), &[(1.0, text)]);
            let v = t.view().expect("an exchange");
            assert_eq!(
                (v.field.as_deref(), v.field_seen, v.field_alts.as_slice()),
                (Some("05"), 2, &[][..]),
                "{text}: {v:?}"
            );
            assert_eq!(
                (v.field2.as_deref(), v.field2_seen, v.field2_alts.as_slice()),
                (Some("CA"), 2, &[][..]),
                "{text}: {v:?}"
            );
        }
        // the other readings of each field are kept apart, most heard first
        let t = run(
            two_fields(),
            &[(1.0, "W1AW DE DL1XYZ 599 05 CA 05 CA 05 ON K ")],
        );
        let v = t.view().unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("05"), 3));
        assert_eq!((v.field2.as_deref(), v.field2_seen), (Some("CA"), 2));
        assert_eq!(v.field2_alts, ["ON"]);
        // an exchange with a zone only has no second field yet
        let t = run(two_fields(), &[(1.0, "W1AW DE DL1XYZ 599 05 05 K ")]);
        let v = t.view().unwrap();
        assert_eq!((v.field.as_deref(), v.field_seen), (Some("05"), 2));
        assert_eq!((v.field2, v.field2_seen), (None, 0));
        // Tennessee is a state, not the cut zone 09 (letters that fit both fields are the second)
        let t = run(two_fields(), &[(1.0, "W1AW DE DL1XYZ 599 05 TN 05 TN K ")]);
        let v = t.view().unwrap();
        assert_eq!(v.field.as_deref(), Some("05"));
        assert_eq!(v.field2.as_deref(), Some("TN"));
    }

    #[test]
    fn a_single_field_exchange_has_no_second_field_whatever_follows_the_field() {
        let t = run(
            ExchangeFormat::RstZone,
            &[(1.0, "W1AW DE DL1XYZ 599 05 05 CA K ")],
        );
        let v = t.view().unwrap();
        assert_eq!((v.field2, v.field2_seen, v.field2_alts), (None, 0, vec![]));
        assert!(!ExchangeFormat::RstZone.is_second_field("05"));
        assert!(!ExchangeFormat::RstSerial.is_second_field("05"));
        assert!(two_fields().is_second_field("CA"));
        assert!(!two_fields().is_second_field("05"));
        assert_eq!(two_fields().first_field(), &ExchangeFormat::RstZone);
        assert!(two_fields().second_field().is_some());
        assert!(ExchangeFormat::RstZone.second_field().is_none());
    }

    #[test]
    fn the_cut_numbers_of_the_first_field_show_as_digits_and_the_second_field_is_left_as_sent() {
        // `1T` is the zone 10 in the cut form; the first field of a two-field exchange is shown as digits as a zone alone is
        assert_eq!(display_field("1T", &two_fields()), "1T (10)");
        assert_eq!(
            display_field("1T", &ExchangeFormat::RstZone),
            display_field("1T", &two_fields())
        );
        assert_eq!(field_parts("CA", &two_fields()), ("CA".to_string(), None));
    }

    fn spdx() -> ExchangeFormat {
        let list = ["R", "M", "K", "B", "S"].iter().map(|s| s.to_string());
        ExchangeFormat::OneOf(vec![
            ExchangeFormat::RstList(list.collect()),
            ExchangeFormat::RstSerial,
        ])
    }

    /// The fields of every exchange the tracker holds (finished, side, current), oldest first.
    fn fields(t: &ExchangeTracker) -> Vec<(Option<String>, Vec<String>)> {
        t.recent(usize::MAX)
            .into_iter()
            .map(|v| (v.field, v.field_alts))
            .collect()
    }

    #[test]
    fn t573_review_a_confirmation_r_with_no_field_before_it_votes_for_nothing() {
        // the station's first transmission begins with the confirmation (`R 5NN M TU`): no exchange is open, the field is `M`
        let t = run(spdx(), &[(1.0, "SP9XYZ "), (4.0, "R 5NN M TU ")]);
        assert_eq!(fields(&t), [(Some("M".to_string()), vec![])]);
    }

    #[test]
    fn t573_review_a_double_confirmation_r_r_before_the_answer_does_not_take_the_field() {
        let t = run(spdx(), &[(1.0, "SP9XYZ 5NN 14 "), (5.0, "R R 5NN 15 TU ")]);
        for (field, alts) in fields(&t) {
            assert_ne!(field.as_deref(), Some("R"));
            assert!(!alts.iter().any(|a| a == "R"), "{alts:?}");
        }
        assert_eq!(
            fields(&t).first().and_then(|f| f.0.clone()).as_deref(),
            Some("14")
        );
    }

    #[test]
    fn t573_review_a_genuine_r_of_one_exchange_does_not_let_the_confirmation_of_the_next_vote() {
        // QSO 1: the province `R` is the field (twice); QSO 2 with another station: `5NN 14`, then the confirmation `R 5NN 15 TU`
        let t = run(
            spdx(),
            &[
                (1.0, "DL1ABC 5NN R R TU "),
                (30.0, "OK1ABC 5NN 14 "),
                (34.0, "R 5NN 15 TU "),
            ],
        );
        let f = fields(&t);
        assert_eq!(f.first().and_then(|x| x.0.clone()).as_deref(), Some("R"));
        assert!(
            f.iter().skip(1).all(
                |(field, alts)| field.as_deref() != Some("R") && !alts.iter().any(|a| a == "R")
            ),
            "{f:?}"
        );
    }

    #[test]
    fn t573_review_tu_r_and_r_tu_after_the_field_do_not_vote() {
        for text in ["SP9XYZ 5NN 14 TU R ", "SP9XYZ 5NN 14 R TU "] {
            let t = run(spdx(), &[(1.0, text)]);
            assert_eq!(fields(&t), [(Some("14".to_string()), vec![])], "{text}");
        }
    }

    #[test]
    fn t573_review_an_r_that_is_the_second_field_of_a_two_field_exchange_is_read() {
        // a catalogue `all_of` (serial and a list with `R`): `R` after the serial is the second field, not a confirmation
        let list = ["R", "M"].iter().map(|s| s.to_string());
        let f = ExchangeFormat::AllOf(vec![
            ExchangeFormat::RstSerial,
            ExchangeFormat::RstList(list.collect()),
        ]);
        let t = run(f, &[(1.0, "W1AW DE SP5XYZ 599 14 R K ")]);
        let v = t.view().expect("an exchange");
        assert_eq!(v.field.as_deref(), Some("14"));
        assert_eq!(v.field2.as_deref(), Some("R"), "{v:?}");
    }

    #[test]
    fn a_long_contest_keeps_the_newest_exchanges_only() {
        let text: Vec<(f64, String)> = (0..HISTORY_KEPT + 20)
            .map(|i| {
                let call = format!("S5{}{}", i % 10, ["AB", "CD", "EF"][i % 3]);
                (
                    10.0 + 30.0 * i as f64,
                    format!("{call} 5NN {} ", 1 + i % 40),
                )
            })
            .collect();
        let parts: Vec<(f64, &str)> = text.iter().map(|(t, s)| (*t, s.as_str())).collect();
        let mut t = ExchangeTracker::new(spdx());
        feed_parts(&mut t, &parts);
        assert_eq!(t.history().len(), HISTORY_KEPT);
        // the newest one is the last but one that was sent (the last one is on the card)
        let newest = t.history().last().map(|v| v.t_start);
        assert!(newest.is_some_and(|s| (s - parts[parts.len() - 2].0).abs() < 5.0));
        assert_eq!(
            t.recent(crate::qso::AREA_SCAN).len(),
            crate::qso::AREA_SCAN + 1
        );
    }

    #[test]
    fn keep_history_forgets_the_older_finished_exchanges_and_not_the_run_station() {
        let parts = [
            (1.0, "CQ TEST DL1ABC TEST "),
            (5.0, "OK1ABC 5NN 14 "),
            (30.0, "S52AB 5NN 15 "),
            (55.0, "G3XYZ 5NN 16 "),
        ];
        let mut t = ExchangeTracker::new(spdx());
        feed_parts(&mut t, &parts);
        assert_eq!(t.history().len(), 2, "{:?}", t.history());
        let run = t.area_run_call().map(str::to_string);
        t.keep_history(1);
        assert_eq!(t.history().len(), 1);
        assert_eq!(t.history()[0].field.as_deref(), Some("15"));
        t.keep_history(0);
        assert!(t.history().is_empty());
        assert_eq!(t.area_run_call().map(str::to_string), run);
        assert_eq!(t.view().and_then(|v| v.field).as_deref(), Some("16"));
    }

    /// Zone 14 (DL1ABC, DK5AB) and zone 15 (S52AB, SP9XYZ).
    fn countries() -> Arc<CtyTable> {
        let table = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nSlovenia: 15: 28: EU: 46: -14: -1.0: S5:\n    S5;\nPoland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP,SQ;\n";
        Arc::new(CtyTable::parse(table).expect("a table"))
    }

    /// The card of the operator `own` in a contest with CQ zones, with the countries.
    fn zone_card(own: &str) -> ExchangeTracker {
        let mut t = ExchangeTracker::new(ExchangeFormat::RstZone);
        t.set_own_call(own);
        t.set_zones(Some(&countries()));
        t
    }

    /// Every exchange the tracker holds, the one that began first in front, as its sender and its number: `S52AB 15` (`?`: the sender is not known, `-`: no
    /// number).
    fn numbers(t: &ExchangeTracker) -> String {
        let mut all = t.recent(usize::MAX);
        all.sort_by(|a, b| a.t_first.total_cmp(&b.t_first));
        let of = |v: &ExchangeView| {
            let sender = v.sender_text().unwrap_or("?".into());
            format!("{sender} {}", v.field.as_deref().unwrap_or("-"))
        };
        all.iter().map(of).collect::<Vec<_>>().join(", ")
    }

    /// What the card `t` holds after `CQ TEST DL1ABC TEST` and then `parts`.
    fn after_cq(mut t: ExchangeTracker, parts: &[(f64, &str)]) -> ExchangeTracker {
        feed_parts(&mut t, &[(1.0, "CQ TEST DL1ABC TEST ")]);
        feed_parts(&mut t, parts);
        t
    }

    #[test]
    fn each_number_stands_beside_the_station_that_sent_it_at_any_tempo() {
        // T67.18: DL1ABC (zone 14) runs, S52AB (zone 15) or DK5AB (zone 14) calls it
        type Scene = (&'static [(f64, &'static str)], &'static str);
        let both = "DL1ABC 14, S52AB 15";
        let scenes: [Scene; 14] = [
            // the caller answers before the pause that ends a transmission
            (&[(8.0, "S52AB S52AB 5NN 14 5NN 15 TU ")], both),
            (&[(8.0, "S52AB 5NN 14 5NN 15 TU ")], both),
            (&[(8.0, "S52AB 5NN 14 TU 5NN 15 TU ")], both),
            (&[(8.0, "S52AB 5NN 14 S52AB 5NN 15 TU ")], both),
            (&[(8.0, "S52AB 5NN 14 "), (11.0, "5NN 15 TU ")], both),
            // and after it
            (&[(8.0, "S52AB S52AB 5NN 14 "), (15.0, "TU 5NN 15 ")], both),
            (&[(8.0, "S52AB 5NN 14 "), (15.0, "5NN 15 ")], both),
            // the CQ station repeats its report, and the caller is not lost
            (&[(8.0, "S52AB 5NN 14 5NN 14 TU 5NN 15 ")], both),
            (&[(8.0, "S52AB 5NN 14 5NN 14 "), (15.0, "TU 5NN 15 ")], both),
            // two stations of one zone
            (
                &[(8.0, "DK5AB DK5AB 5NN 14 5NN 14 TU ")],
                "DL1ABC 14, DK5AB 14",
            ),
            (
                &[(8.0, "DK5AB 5NN 14 "), (15.0, "TU 5NN 14 ")],
                "DL1ABC 14, DK5AB 14",
            ),
            // the report of the CQ station was not read
            (&[(8.0, "S52AB S52AB 5NN 15 TU ")], "S52AB 15"),
            // a number was not read
            (&[(8.0, "S52AB 5NN 14 5NN TU ")], "DL1ABC 14, S52AB -"),
            (&[(8.0, "S52AB 5NN 5NN TU ")], "DL1ABC -, ? -"),
        ];
        for (parts, want) in scenes {
            // the operator is not known, or listens
            for own in ["", "SP9XYZ"] {
                let t = after_cq(zone_card(own), parts);
                assert_eq!(numbers(&t), want, "{parts:?}");
                let now = t.view_checked(&countries());
                let all = t
                    .previous_last_checked(9, &countries())
                    .into_iter()
                    .chain(now);
                let notes: Vec<_> = all.filter_map(|v| v.zone_note).collect();
                assert!(notes.is_empty(), "{parts:?}: {notes:?}");
            }
        }
        // a number that was sent twice was heard twice, and a wrong one is the station's too, with a quiet note
        let t = after_cq(zone_card(""), &[(8.0, "S52AB 5NN 14 5NN 14 TU 5NN 16 ")]);
        assert_eq!(numbers(&t), "DL1ABC 14, S52AB 16");
        assert_eq!(t.view().map(|v| v.field_seen), Some(2));
        let side = t.previous_last_checked(1, &countries()).remove(0);
        assert_eq!(
            (side.zone_ok, side.zone_hint().map(|n| n.zone)),
            (None, Some(16))
        );
    }

    #[test]
    fn the_operator_who_runs_has_the_number_of_the_caller_at_once() {
        // his own report is not on the card, and the number of the caller is not asked: it may be the same as his
        for (text, want) in [
            ("S52AB S52AB 5NN 14 5NN 14 TU ", "S52AB 14"),
            ("S52AB 5NN 14 5NN 15 TU ", "S52AB 15"),
        ] {
            let t = after_cq(zone_card("DL1ABC"), &[(8.0, text)]);
            assert_eq!(numbers(&t), want, "{text}");
        }
        let t = after_cq(zone_card("DL1ABC"), &[(8.0, "S52AB 5NN 14 5NN ")]);
        assert_eq!(numbers(&t), "S52AB -", "without the number yet");
        let t = after_cq(zone_card(""), &[(8.0, "S52AB 5NN 14 5NN ")]);
        assert_eq!(numbers(&t), "DL1ABC 14", "another one waits for it");
    }

    #[test]
    fn the_operator_who_calls_a_station_is_told_by_the_pause_as_before() {
        for (parts, want) in [
            (
                vec![(8.0, "SP9XYZ 5NN 14 "), (15.0, "TU 5NN 15 ")],
                "DL1ABC 14",
            ),
            (vec![(8.0, "SP9XYZ 5NN 14 TU 5NN 15 ")], "DL1ABC 14"),
            // the number is read wrong and right: the right one stays on the card
            (vec![(8.0, "SP9XYZ 5NN 4 5NN 14 ")], "DL1ABC 4, ? 14"),
            // the CQ station answers another station
            (vec![(8.0, "S52AB 5NN 14 5NN 15 ")], "DL1ABC 14, S52AB 15"),
        ] {
            assert_eq!(
                numbers(&after_cq(zone_card("SP9XYZ"), &parts)),
                want,
                "{parts:?}"
            );
        }
    }

    #[test]
    fn nothing_on_the_card_moves_after_it_was_shown() {
        // letter by letter, as the text arrives: a report that waits for its number is not on the card yet
        for (own, parts, want) in [
            (
                "",
                vec![(8.0, "S52AB S52AB 5NN 14 5NN 15 TU ")],
                "DL1ABC 14, S52AB 15",
            ),
            (
                "SP9XYZ",
                vec![(8.0, "S52AB 5NN 14 5NN 14 TU 5NN 15 TU ")],
                "DL1ABC 14, S52AB 15",
            ),
            (
                "",
                vec![(8.0, "S52AB 5NN 14 "), (15.0, "TU 5NN 15 ")],
                "DL1ABC 14, S52AB 15",
            ),
            ("", vec![(8.0, "S52AB S52AB 5NN 15 TU ")], "S52AB 15"),
            (
                "",
                vec![(8.0, "S52AB 5NN 14 5NN "), (15.0, "15 TU ")],
                "DL1ABC 14, S52AB 15",
            ),
            ("", vec![(8.0, "S52AB 5NN 14 5NN")], "DL1ABC 14, S52AB -"),
        ] {
            let mut t = after_cq(zone_card(own), &[]);
            let mut shown: Vec<ExchangeView> = Vec::new();
            let mut look = |t: &ExchangeTracker| {
                let now = t.recent(usize::MAX);
                for old in shown.drain(..) {
                    let still = now.iter().find(|v| (v.t_first - old.t_first).abs() < 1e-9);
                    let still = still.expect("it stays on the card");
                    assert_eq!(still.sender_text(), old.sender_text(), "{parts:?}");
                    assert!(old.field.is_none() || still.field == old.field, "{parts:?}");
                }
                shown = now;
            };
            for (t0, text) in &parts {
                let letters = cw_core::token::encode(text.trim_end()).expect("tokens");
                let space = text.ends_with(' ').then_some(cw_core::token::SPACE);
                for (i, letter) in letters.into_iter().chain(space).enumerate() {
                    let at = t0 + 0.1 * i as f64;
                    t.push(0, &DecodedChar::new(letter, at, 0.9));
                    t.tick(at);
                    look(&t);
                }
            }
            t.end_channel(0);
            look(&t);
            assert_eq!(numbers(&t), want, "{parts:?}");
        }
    }

    #[test]
    fn a_report_that_waits_is_on_the_card_when_the_text_ends() {
        for end in 0..4 {
            let mut t = after_cq(zone_card(""), &[]);
            push_letters(&mut t, 8.0, "S52AB 5NN 14 5NN ");
            t.push(0, &DecodedChar::new(cw_core::token::SPACE, 9.7, 0.9));
            assert_eq!(numbers(&t), "DL1ABC 14");
            match end {
                0 => t.end_channel(0),
                1 => t.flush_channel(0),
                2 => t.forget_station(),
                _ => t.next_station(),
            }
            assert_eq!(numbers(&t), "DL1ABC 14, S52AB -", "{end}");
        }
    }

    #[test]
    fn a_line_break_ends_the_transmission_in_rtty_also_before_the_number() {
        let read = |lines: &[&str]| {
            let mut t = zone_card("");
            let mut at = 1.0;
            for line in ["CQ TEST DL1ABC DL1ABC CQ", "S52AB S52AB"]
                .iter()
                .chain(lines)
            {
                push_letters(&mut t, at, line);
                at += 0.1 * line.len() as f64;
                t.push(0, &DecodedChar::line_break(at, 0.9));
                at += 0.2;
            }
            t.end_channel(0);
            numbers(&t)
        };
        let both = "DL1ABC 14, S52AB 15";
        assert_eq!(read(&["S52AB 599 14 14", "DL1ABC 599 15 15 TU"]), both);
        assert_eq!(read(&["S52AB S52AB 599 14 14 599 15 15 TU"]), both);
        assert_eq!(read(&["S52AB 599 14 14 599 14 14", "599 15 15 TU"]), both);
        // on another line the first report is that of the station that was called, whatever the number
        assert_eq!(
            read(&["S52AB 599 14 14", "599 14 14"]),
            "DL1ABC 14, S52AB 14"
        );
        // the number comes on the next line: the report has none
        assert_eq!(read(&["S52AB 599 14 599", "15 15 TU"]), both);
        assert_eq!(
            read(&["S52AB 599 14 599", "14 14 TU"]),
            "DL1ABC 14, S52AB 14"
        );
    }

    #[test]
    fn in_the_other_contests_the_same_number_is_a_repeat_only_in_the_same_transmission() {
        let read = |format: ExchangeFormat, parts: &[(f64, &str)]| {
            let mut t = ExchangeTracker::new(format);
            t.set_zones(Some(&countries()));
            numbers(&after_cq(t, parts))
        };
        // serial numbers: the first contacts of two stations
        let serial = || ExchangeFormat::RstSerial;
        let text = "S52AB S52AB 5NN 001 5NN 002 TU ";
        assert_eq!(read(serial(), &[(8.0, text)]), "DL1ABC 001, S52AB 002");
        let two = [(8.0, "S52AB 5NN 001 "), (15.0, "TU 5NN 001 ")];
        assert_eq!(read(serial(), &two), "DL1ABC 001, S52AB 001");
        assert_eq!(
            read(serial(), &[(8.0, "S52AB 5NN 001 5NN TT1 ")]),
            "DL1ABC TT1"
        );
        // the ITU zones of the IARU contest: both stations are in zone 28, and the CQ zones of the countries say nothing
        let itu = || ExchangeFormat::RstItuZone;
        let two = [(8.0, "S52AB 5NN 28 "), (15.0, "TU 5NN 28 ")];
        assert_eq!(read(itu(), &two), "DL1ABC 28, S52AB 28");
        assert_eq!(read(itu(), &[(8.0, "S52AB 5NN 28 5NN 28 ")]), "DL1ABC 28");
        assert_eq!(read(itu(), &[(8.0, "S52AB S52AB 5NN 15 ")]), "DL1ABC 15");
        // a contest that is not known: only what reads as a number is one, not the words that end a transmission
        let any = || ExchangeFormat::RstAny;
        let text = "S52AB 5NN 14 5NN 15 TU ";
        assert_eq!(read(any(), &[(8.0, text)]), "DL1ABC 14, S52AB 15");
        for k in ["K", "BK", "TU"] {
            let text = format!("S52AB 5NN {k} 5NN {k} ");
            let want = format!("DL1ABC {k}, ? {k}");
            assert_eq!(read(any(), &[(8.0, text.as_str())]), want);
        }
    }

    #[test]
    fn without_the_countries_the_numbers_still_tell() {
        let read = |parts: &[(f64, &str)]| {
            numbers(&after_cq(
                ExchangeTracker::new(ExchangeFormat::RstZone),
                parts,
            ))
        };
        let text = "S52AB S52AB 5NN 14 5NN 15 TU ";
        assert_eq!(read(&[(8.0, text)]), "DL1ABC 14, S52AB 15");
        // the zone of the called station's country, and the report of the CQ station that was not read: both are not known
        assert_eq!(read(&[(8.0, "DK5AB 5NN 14 5NN 14 ")]), "DL1ABC 14");
        assert_eq!(read(&[(8.0, "S52AB S52AB 5NN 15 ")]), "DL1ABC 15");
        let two = [(8.0, "DK5AB 5NN 14 "), (15.0, "TU 5NN 14 ")];
        assert_eq!(read(&two), "DL1ABC 14, DK5AB 14");
    }

    #[test]
    fn another_format_keeps_the_countries_and_only_the_cq_zones_use_them() {
        let text = [(8.0, "S52AB S52AB 5NN 15 ")];
        let mut t = zone_card("");
        assert_eq!(numbers(&after_cq(t.clone(), &text)), "S52AB 15");
        t.set_format(ExchangeFormat::RstSerial);
        assert!(t.zones().is_some());
        assert_eq!(numbers(&after_cq(t.clone(), &text)), "DL1ABC 15");
        t.set_format(ExchangeFormat::RstZone);
        assert_eq!(numbers(&after_cq(t.clone(), &text)), "S52AB 15");
        t.set_zones(None);
        assert!(t.zones().is_none());
        assert_eq!(numbers(&after_cq(t, &text)), "DL1ABC 15");
    }

    #[test]
    fn a_word_that_was_read_while_the_band_went_by_is_not_the_number_of_a_report() {
        // (the dial is read at 11 s: what was read from 10 s on is of no known station)
        let parts = [(8.0, "S52AB 5NN 14 5NN "), (10.3, "15 ")];
        let mut t = zone_card("");
        assert_eq!(numbers(&after_cq(t.clone(), &parts)), "DL1ABC 14, S52AB 15");
        t.note_turn(-50.0, 11.0);
        assert_eq!(numbers(&after_cq(t, &parts)), "DL1ABC 14, S52AB -");
    }
}
