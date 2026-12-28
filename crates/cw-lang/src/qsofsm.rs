//! The explicit state machine of the exchange card (T38.20 B1, plan B 2.2–2.6): the QSO on the card as states and events, in
//! shadow to the old card ([`crate::qso::QsoBank`], which is unchanged). The words are read by the same rules as today: the sender
//! rule ([`crate::sender::SenderRule`]), the overs ([`crate::over::OverTracker`]) and the word feed ([`crate::wordfeed::ChannelWords`]).
//! The machine decides only what the card shows of them: the run station, the caller, the phase, the mode, the swap and the
//! strong-evidence rule (a callsign on the card only with a strong basis; otherwise `?` with a reason).
//!
//! Not in B1 (later steps of plan B): the per-channel cards (B2), the callsign tracker's candidates beyond the spelling of a named
//! sender ([`QsoFsm::set_call_candidate`]), the zone warnings (the engine's check), the `Waiting` state of D-3, the time expiry of the
//! areas (B3 decides it with the measures). The machine never changes the decoding.

use crate::card::{
    line_of, AreaCall, AreaView, Basis, CardState, Mode, Phase, Reason, SwapView, Who,
};
use crate::exchange::{is_report, ExchangeFormat};
use crate::exchtracker::{is_call_shaped, shows_as, ExchangeView};
use crate::invariants::CardLook;
use crate::over::{Boundary, OverTracker, OVER_GAP_S, PARAGRAPH_GAP_S};
use crate::profile::valid_call;
use crate::qso::SwapState;
use crate::qso::{Area, Areas};
use crate::roles::{Evidence, Role};
use crate::sender::{
    is_operator_call, near_station, same_station, SenderRule, CQ_CALL_MEMORY_S, EXCHANGE_WINDOW_S,
    SPELLING_SWITCH_MARGIN,
};
use crate::turns::FastTurns;
use crate::wordfeed::{ChannelWords, Word};
use crate::words::is_call_lookalike;
use cw_core::decoder::DecodedChar;

/// The finished exchanges the card keeps (the list "Poprzednie"), the same bound as the old card's history.
pub const PREVIOUS_KEPT: usize = 50;

/// How many different readings of callsigns one QSO counts for the spelling vote (round 4, item 3; the bound keeps the memory fixed).
const READS_KEPT: usize = 32;

/// How often a clean callsign of the QSO must be heard for a reading one letter off it to be the damaged one (round 5, item 4): twice,
/// the rule ("znak potwierdzony dwa razy"). At once, the caller one letter off the run station of `DL1ABC DE DL1ABD` (row
/// `a2-caller-named-after-the-run-station-one-letter-off-stays-the-caller`) would be taken for the run station's damaged reading.
const DAMAGE_CONFIRM: u32 = 2;

/// The shortest callsign whose one-letter reading may be the clean one (round 5, item 4; round 7, item 4, CRB6-3): the same as the sender
/// rule's [`crate::sender::ONE_LETTER_MIN_LEN`]. Four-character calls (`W1AW`, `W1AX`) are two stations one letter apart, not a damaged
/// reading; the damaged readings of the sessions that were clean on five characters or more are still cleaned (`DL1ABC`, `DL1ABD`).
const DAMAGE_MIN_LEN: usize = 5;

/// How long the operator's own run stays on the card without a new exchange (the old card's `OWN_RUN_MEMORY_S`).
const OWN_RUN_S: f64 = 600.0;

/// A bare report (no sender) that repeats the caller's or the run station's report comes within this gap (seconds). The `AGN`
/// repeat has no window of its own; this is a few seconds, as a repeat by the same sender after its pause (round 2 CRB3-3).
const CALLER_REPEAT_GAP_S: f64 = 3.0;

/// How long after the run station's own report its echo with its callsign may come (seconds). The echo is the run station's repeat over
/// the operator's reading of it. Round 2 set 15 s by the pauses of the generator's sessions on seed 1 (CRB3-12). Round 3 (item 2) chose
/// 20 s on the development seed 2, by the least `ceiling_wrong` of the values 5, 10, 15, 20, 25, 30 (20 to 30 s give the same result).
const ECHO_GAP_S: f64 = 20.0;

/// What a bare report decided before its field was heard, and how to undo it when the field says it was another exchange
/// (round 2 CRB3-3 and CRB3-12): the field after the report is read by the next word, after the decision.
#[derive(Clone, Debug, PartialEq)]
struct BareUndo {
    /// The area the decision was made in.
    target: Target,
    /// The field the area's exchange held before the decision; `None` when it had none (no comparison).
    prior_field: Option<String>,
    /// What to restore when the field differs.
    restore: Restore,
}

/// The two decisions a bare report can take before its field is known (see [`BareUndo`]).
#[derive(Clone, Debug, PartialEq)]
enum Restore {
    /// The bare report was taken as a repeat of the caller's exchange: the caller's exchange `prior` is listed again and the
    /// report starts `fresh`.
    Repeat { prior: Box<Exch>, fresh: Box<Exch> },
    /// The bare report was taken as the run station's echo (`X 5NN` shown as `?` in the run area): the run area shows `call`
    /// again, and the station `addressee` is the caller to come, when the caller area was empty (`caller_was_none`).
    Echo {
        call: AreaCall,
        addressee: String,
        t: f64,
        caller_was_none: bool,
        /// Round 7, item 1 (CRB6-1): the exchange before the echo was unsigned and addressed to the operator (see
        /// [`QsoFsm::last_unsigned_to_operator`]); then the callsign in front is no sure caller
        prior_to_operator: bool,
    },
}

/// The exchange of one transmission as the classifier gives it (the words after the rule, see [`QsoFsm::push_word`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Exchange {
    /// The station that sent the report, as the rule names it (`None` when it is not known).
    pub sender: Option<String>,
    /// What the sender is known from.
    pub basis: Basis,
    /// Who the sender is for the card, as the classifier reads it (the operator's own over is [`Who::Own`]).
    pub who: Who,
    /// The callsign in front of the report, when there was one.
    pub to: Option<String>,
    /// The report as received (glued fields are split off before).
    pub report: String,
    /// Stream time of the first word of the transmission's report.
    pub t_start: f64,
    /// Stream time of the end of the report.
    pub t_end: f64,
}

/// What the automaton is told (plan B 2.3). The words reach it through [`QsoFsm::push_word`]; the operator's actions and the
/// stream clock through the methods of [`QsoFsm`], which build these events.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A `CQ` (or `CQ TEST`, `TEST <CALL>`): a new QSO starts; `call` is the station that runs when it is already named.
    Cq { call: Option<String> },
    /// A callsign that is the run station (named by its `CQ` or by `TU <CALL>`), with the basis it is known from.
    RunCall { call: String, basis: Basis },
    /// A transmission of callsigns only, with no report.
    CallOnly { calls: Vec<String> },
    /// A report, with who sent it.
    Exchange(Exchange),
    /// The field after a report (the serial number, the zone...).
    Field(String),
    /// The second field after a report, for an exchange with two fields (CQ WW RTTY, T52.9).
    Field2(String),
    /// `AGN`, `?` or `NR?`.
    Query,
    /// `R` or `QSL`.
    Ack,
    /// `TU`, `73`, `SK`: the QSO is closed.
    Close,
    /// The frequency changed: the card is empty.
    Retune,
    /// The operator swapped the roles (the key `W`, the button).
    Swap,
    /// The operator chose a mode.
    Mode(Mode),
    /// The operator's callsign (empty: none).
    OwnCall(String),
    /// Stream time passed with nothing heard.
    Tick,
}

/// One station's exchange or station on the card, as the automaton holds it. The `call` is what the area shows; `sender` is the
/// callsign the rule named (kept for the repeats of the same over).
#[derive(Clone, Debug, PartialEq)]
struct Exch {
    call: AreaCall,
    sender: Option<String>,
    to: Option<String>,
    report: Option<String>,
    /// The readings of the field as heard: the value, how many times, and when it was last heard (the old card's rule).
    votes: Vec<(String, u32, f64)>,
    /// The readings of the second field ([`ExchangeFormat::AllOf`] only, T52.9), like `votes`.
    votes2: Vec<(String, u32, f64)>,
    who: Who,
    t_start: f64,
    t_last: f64,
    /// When the station was last heard with a reading that is not weak (round 3, item 1): the run station's memory (the CQ memory,
    /// the role of the run station, the expiry) runs from it, so a weak reading that keeps the station does not renew it.
    heard_t: f64,
    /// A copy of this exchange is in the list already (it held the current place): it is not listed twice.
    archived: bool,
    /// The number of the QSO the exchange belongs to (the swap of the list is read by it, CRB1-11c).
    qso: u64,
}

/// A swap of the operator on the card (plan B 2.4, CRB1-11c): the QSO it was made in, when, and the run station of the swapped roles
/// (the list shows the exchanges finished inside it with that station as the run station, as the old card does, UX38c-1).
#[derive(Clone, Debug, PartialEq)]
struct SwapMark {
    qso: u64,
    from: f64,
    run: Option<(String, Basis)>,
}

/// How many swaps the list keeps (the old card's `SWAPS_KEPT`).
const SWAPS_KEPT: usize = 64;

/// The slack of the zone warning's exchange (the old card's `ZONE_SIGN_SLACK_S`): the card's words end a little after the engine's
/// transmission.
const ZONE_SIGN_SLACK_S: f64 = 3.0;

impl Exch {
    /// The field the card shows: the value heard most often, a tie goes to the newer one (as the old card's exchange view).
    fn field(&self) -> Option<String> {
        most_heard(&self.votes).map(|v| v.0.clone())
    }

    /// How many times the shown field was heard.
    fn field_seen(&self) -> u32 {
        most_heard(&self.votes).map_or(0, |v| v.1)
    }

    /// The other readings of the field, most heard first (a tie goes to the newer one), at most two (the old card's `field_alts`).
    fn field_alts(&self) -> Vec<String> {
        alt_readings(&self.votes)
    }

    /// The second field the card shows (T52.9), chosen like [`Exch::field`].
    fn field2(&self) -> Option<String> {
        most_heard(&self.votes2).map(|v| v.0.clone())
    }

    /// One more hearing of a field reading at `t`.
    fn vote(&mut self, text: &str, t: f64) {
        vote_reading(&mut self.votes, text, t);
    }

    /// One more hearing of a reading of the second field at `t` (T52.9).
    fn vote2(&mut self, text: &str, t: f64) {
        vote_reading(&mut self.votes2, text, t);
    }

    /// A station on an area without an exchange yet.
    fn station(call: &str, basis: Basis, who: Who, t: f64) -> Self {
        Exch {
            call: AreaCall::Known {
                call: call.to_string(),
                evidence: basis,
            },
            sender: Some(call.to_string()),
            to: None,
            report: None,
            votes: Vec::new(),
            votes2: Vec::new(),
            who,
            t_start: t,
            t_last: t,
            heard_t: t,
            archived: false,
            qso: 0,
        }
    }

    /// A station the run station's CQ did not name: the area shows `?` with the reason (T38.20, plan B 2.4, `CqHeard`).
    fn unheard(t: f64) -> Self {
        Exch {
            call: AreaCall::Unknown {
                reason: Reason::NoCallHeard,
            },
            sender: None,
            to: None,
            report: None,
            votes: Vec::new(),
            votes2: Vec::new(),
            who: Who::Run,
            t_start: t,
            t_last: t,
            heard_t: t,
            archived: false,
            qso: 0,
        }
    }

    /// The station of the area, `None` when the area shows none (`?` counts as a station without a callsign).
    fn known_call(&self) -> Option<&str> {
        match &self.call {
            AreaCall::Known { call, .. } => Some(call),
            _ => None,
        }
    }

    /// The view of this exchange for the card and the page.
    fn view(&self) -> AreaView {
        AreaView {
            call: self.call.clone(),
            to: self.to.clone(),
            report: self.report.clone(),
            field: self.field(),
            field_seen: self.field_seen(),
            field_alts: self.field_alts(),
            who: self.who,
            t_start: self.t_start,
            t_last: self.t_last,
        }
    }
}

/// The reading heard most often, a tie goes to the newer one.
fn most_heard(votes: &[(String, u32, f64)]) -> Option<&(String, u32, f64)> {
    votes
        .iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)))
}

/// The other readings of a field after the one shown, most heard first (a tie goes to the newer one), at most two.
fn alt_readings(votes: &[(String, u32, f64)]) -> Vec<String> {
    let mut order: Vec<&(String, u32, f64)> = votes.iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
    order.iter().skip(1).take(2).map(|v| v.0.clone()).collect()
}

/// One more hearing of a reading at `t`.
fn vote_reading(votes: &mut Vec<(String, u32, f64)>, text: &str, t: f64) {
    match votes.iter_mut().find(|v| v.0 == text) {
        Some(v) => {
            v.1 += 1;
            v.2 = t;
        }
        None => votes.push((text.to_string(), 1, t)),
    }
}

/// The two areas the classifier's exchange goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Run,
    Caller,
}

/// The QSO on one card as the explicit state machine (plan B). Build with [`QsoFsm::new`], feed characters with
/// [`QsoFsm::push`] (or words with [`QsoFsm::push_word`]), read the card with [`QsoFsm::state`] or [`QsoFsm::areas_view`].
#[derive(Clone, Debug)]
pub struct QsoFsm {
    format: ExchangeFormat,
    /// When the dial was turned fast: a word from then is of no known station.
    turns: FastTurns,
    mode: Mode,
    /// What the text comes from (T52.3). Every rule that is only for RTTY text reads it; with [`TextSource::Cw`] (the default) the
    /// machine does what it did before the RTTY rules existed.
    source: TextSource,
    own: Option<String>,
    phase: Phase,
    /// The number of the QSO the card shows; it rises at every QSO start and is the same for the swap (plan B 2.4).
    qso_id: u64,
    run: Option<Exch>,
    caller: Option<Exch>,
    /// The operator's swap of the two areas: it holds until the first transmission of the next QSO (`swap_now`).
    swap_now: Option<SwapMark>,
    /// Every swap made and not undone, in order: the finished exchanges of the list that belong to one are shown with its roles.
    swap_log: Vec<SwapMark>,
    previous: Vec<Exch>,
    /// The caller the run station addressed (`<CALL> 5NN`) in this QSO and when: its report is the caller's (strong evidence) within
    /// the exchange window of that report (plan B 2.5).
    addressed: Option<(String, f64)>,
    /// A `TU` was heard in the current over: the QSO closes at the end of the over, after the reports of the same over (CRB1-1).
    close_pending: bool,
    /// The area of the callsign on the line of the last `CQ` (RTTY line breaks, `cq_line_call` of the old tracker).
    cq_line_call: Option<bool>,
    /// The callsign the callsign tracker holds, when it reads a named sender as this callsign too (spelling only).
    candidate: Option<String>,
    /// The area of the last exchange: a field after it belongs to it.
    last: Option<Target>,
    /// The area of the exchange the card shows as current (the newest one heard). When another exchange takes the current place,
    /// the one that held it goes to the list (the old card's history).
    current: Option<Target>,
    now: f64,
    rule: SenderRule,
    over: OverTracker,
    words: ChannelWords,
    open: Vec<u32>,
    /// Callsigns of the current transmission and whether it had a report (a transmission of callsigns only is [`Event::CallOnly`]).
    over_calls: Vec<String>,
    over_report: bool,
    /// The basis of a callsign that may be the run station: the word after `CQ` (RunCq) or after `TU` (RunTu).
    pending_run: Option<Basis>,
    awaiting_field: bool,
    /// The decision of the last bare report, undone when its field differs (see [`BareUndo`]).
    bare_undo: Option<BareUndo>,
    /// The callsign word just before the words now read (cleared by any other word): the callsign in front of a `DE` (round 3, item 4).
    last_call: Option<String>,
    /// The callsign in front of the `DE` of the transmission being read: the station the sender of the `DE` form answers (its `to`).
    de_lead: Option<String>,
    /// The field the last word read as a field was (round 4, item 5): the same field said again at once is heard again (`15 15`).
    last_field: Option<String>,
    /// How often each callsign reading named a sender in the current QSO (round 4, item 3): the spelling vote of the station on the card.
    reads: Vec<(String, u32)>,
    /// The run station a bare `CQ` took off the card, until the word after it says who calls (round 4, item 3): the same station, one
    /// letter off at most, keeps its spelling and the card.
    cq_was: Option<Exch>,
    /// The operator's own over was the last exchange heard in this QSO (round 5, item 2b): the next `X 5NN` with its callsign in
    /// front is the run station's repeat (after the operator's X), not a second over of the operator.
    last_own: bool,
    /// An `AGN` or `?` was heard since the last exchange: the next bare report is the run station's repeat (round 5, item 2c).
    queried: bool,
    /// Where the `DE` phrase stands (round 5, item 2d): 1 after a `DE`, 2 after the callsign that follows it, 0 otherwise.
    de_phrase: u8,
    /// Round 7, item 2 (the end of the QSO in situation h-wpm14): the last word was `CQ`, so the callsign after it is the phrase's
    /// callsign (`CQ <CALL>`) and a pause before it does not end the over (see `push_word`).
    cq_phrase: bool,
    /// Round 10, item 1 (CRB9-1): the over so far is a `CQ` phrase: it begins with `CQ` and holds only `CQ`, `TEST`, `DE` and callsigns
    /// (`CQ TEST DL1ABC`). Only such a `CQ` keeps the callsign after it in its over; `TU X CQ` does not (see [`QsoFsm::push_word`]).
    over_cq_head: bool,
    /// How often each callsign word was heard in the current QSO, counted once per transmission (round 10, item 2, CRB9-2): the clean
    /// reading of a damaged one (see [`QsoFsm::clean_reading`]).
    qso_calls: Vec<(String, u32)>,
    /// T52.3 (RTTY only): the word `DE` of a `CQ ... DE <call>` phrase was just read, so the callsign after it is the CQ station.
    cq_de: bool,
    /// T52.3 (RTTY only): a closing word (`TU`, `73`, `SK`) is in the over being read.
    over_closing: bool,
    /// T52.3 (RTTY only): the over that just ended had a closing word (read by [`Event::CallOnly`]).
    closing_over: bool,
}

/// What the text that feeds a card comes from (T52.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSource {
    /// A CW decoder: the rules of the machine as they were frozen for PL2.
    #[default]
    Cw,
    /// An RTTY receiver: also the markers of RTTY text (`RYRY`, `CQ ... DE <call>`, `73` and `SK`) and a line break that ends the over
    /// at once.
    Rtty,
}

/// Whether `w` is the `RYRY...` filling of an RTTY transmitter (only the letters `R` and `Y`, alternating, four or more of them).
fn is_ryry_filler(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() >= 4 && b.windows(2).all(|p| p[0] != p[1]) && b.iter().all(|c| matches!(c, b'R' | b'Y'))
}

/// The operator's callsign as the card keeps it: upper case, without surrounding blanks; empty is none.
fn normalise_own(call: &str) -> Option<String> {
    let c = call.trim().to_uppercase();
    (!c.is_empty()).then_some(c)
}

/// The evidence of a callsign on the card as the old card's views name it ([`crate::roles::Evidence`]).
fn evidence_of(b: Basis) -> Evidence {
    match b {
        Basis::None => Evidence::None,
        Basis::Named | Basis::Operator | Basis::Mode => Evidence::Named,
        Basis::RunCq => Evidence::RunCq,
        Basis::RunTu => Evidence::RunTu,
        Basis::Addressed | Basis::Addressee => Evidence::Addressee,
        Basis::AddresseeOnce => Evidence::AddresseeOnce,
        Basis::Doubled => Evidence::Doubled,
        Basis::RunAgn => Evidence::RunAgn,
        Basis::RunStale => Evidence::RunStale,
    }
}

/// The evidence an area's callsign has, for the view of the old card.
fn evidence_of_call(c: &AreaCall) -> Evidence {
    match c {
        AreaCall::Known { evidence, .. } => evidence_of(*evidence),
        AreaCall::Unknown {
            reason: Reason::WeakEvidence { basis },
        } => evidence_of(*basis),
        AreaCall::Unknown {
            reason: Reason::StaleRun,
        } => Evidence::RunStale,
        _ => Evidence::None,
    }
}

/// The role of a who for the view of the old card.
fn role_of(w: Who) -> Role {
    match w {
        Who::Run => Role::Run,
        Who::Caller => Role::Caller,
        Who::Own => Role::Own,
        Who::Unknown => Role::Unknown,
    }
}

/// Whether two senders are the same station (both unknown is the same).
fn same_sender(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => same_station(x, y),
        _ => false,
    }
}

/// The reason a weakly known sender is `?` on the card.
fn reason_of(basis: Basis) -> Reason {
    match basis {
        Basis::RunStale => Reason::StaleRun,
        b => Reason::WeakEvidence { basis: b },
    }
}

impl Default for QsoFsm {
    /// No operator, the format that rewards only the report word (as [`crate::qso::QsoModel`]'s default), mode [`Mode::Listen`].
    fn default() -> Self {
        QsoFsm::new(ExchangeFormat::RstAny, "")
    }
}

impl QsoFsm {
    /// A card with no QSO for a format and the operator's callsign (empty: none), in mode [`Mode::Listen`].
    pub fn new(format: ExchangeFormat, own_call: &str) -> Self {
        let own = normalise_own(own_call);
        let mut rule = SenderRule::frozen();
        rule.set_own_call(own.as_deref());
        QsoFsm {
            format,
            turns: FastTurns::default(),
            mode: Mode::Listen,
            source: TextSource::Cw,
            own,
            phase: Phase::Empty,
            qso_id: 0,
            run: None,
            caller: None,
            swap_now: None,
            swap_log: Vec::new(),
            previous: Vec::new(),
            addressed: None,
            close_pending: false,
            cq_line_call: None,
            candidate: None,
            last: None,
            current: None,
            now: 0.0,
            rule,
            over: OverTracker::new(),
            words: ChannelWords::new(),
            open: Vec::new(),
            over_calls: Vec::new(),
            over_report: false,
            pending_run: None,
            awaiting_field: false,
            bare_undo: None,
            last_call: None,
            de_lead: None,
            last_field: None,
            reads: Vec::new(),
            cq_was: None,
            last_own: false,
            queried: false,
            de_phrase: 0,
            cq_phrase: false,
            over_cq_head: false,
            qso_calls: Vec::new(),
            cq_de: false,
            over_closing: false,
            closing_over: false,
        }
    }

    /// The mode the card is in.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// What the text of this card comes from.
    pub fn source(&self) -> TextSource {
        self.source
    }

    /// Tells the machine what the text comes from (T52.3). The default is [`TextSource::Cw`], which keeps the machine as it was
    /// frozen (decision 2026-12-05); [`TextSource::Rtty`] adds the rules for the markers and the line breaks of RTTY text.
    pub fn set_source(&mut self, source: TextSource) {
        self.source = source;
    }

    /// The phase of the QSO.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The number of the QSO the card shows.
    pub fn qso_id(&self) -> u64 {
        self.qso_id
    }

    /// The operator's callsign the card knows (upper case).
    pub fn own_call(&self) -> Option<&str> {
        self.own.as_deref()
    }

    /// Whether `call` is the operator's own callsign (portable suffixes left out, as the old card reads it).
    fn is_own(&self, call: &str) -> bool {
        self.own
            .as_deref()
            .is_some_and(|o| is_operator_call(o, call))
    }

    /// Feeds one decoded character of `channel`: the words it finishes go through [`QsoFsm::push_word`].
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        if !self.open.contains(&channel) {
            self.open.push(channel);
        }
        self.now = self.now.max(ch.time_s);
        for w in self.words.push(channel, ch) {
            self.push_word(&w);
        }
        if ch.line_break {
            self.over.line_break(ch.time_s);
            // an RTTY line break is the end of the line the words before it were on: the over ends there (T52.3), not at the next word
            if self.source == TextSource::Rtty {
                self.end_over(ch.time_s);
            }
        }
    }

    /// Stream time advanced: the words that ended by then are read.
    pub fn tick(&mut self, now_s: f64) {
        for (_, w) in self.words.tick(now_s) {
            self.push_word(&w);
        }
        if self
            .over
            .last_end()
            .is_some_and(|end| now_s - end > OVER_GAP_S)
        {
            self.end_over(now_s);
        }
        self.apply(now_s, Event::Tick);
    }

    /// The role of `call` for the card (the old card's `role_of`): [`Who::Own`] for the operator, [`Who::Run`] for the station that runs
    /// (within its memory at stream time `now_s`), [`Who::Unknown`] for anything else.
    pub fn role_of(&self, call: &str, now_s: f64) -> Who {
        if self.is_own(call) {
            return Who::Own;
        }
        let run_known = self.run.as_ref().is_some_and(|r| {
            r.known_call().is_some_and(|c| same_station(c, call))
                && now_s - r.heard_t <= CQ_CALL_MEMORY_S
        });
        if run_known {
            Who::Run
        } else {
            Who::Unknown
        }
    }

    /// How many QSOs the automaton has started (the number of the QSO it is in; a `CQ` heard or the first exchange after a QSO ended).
    pub fn qso_starts(&self) -> u64 {
        self.qso_id
    }

    /// The role of `call` in the old card's shape ([`Role`]), as [`QsoFsm::role_of`] gives it (CRB2-3).
    pub fn card_role(&self, call: &str, now_s: f64) -> Role {
        role_of(self.role_of(call, now_s))
    }

    /// Whether the exchange of station `call` that ended within the transmission from `t_start` to `t_end` (with the slack of
    /// [`ZONE_SIGN_SLACK_S`]) is one the card is sure about: its basis is strong (the old card's `zone_sign_is_strong`, RU5-3). The
    /// exchanges on the card and in its list are read; an exchange that is not found is not sure.
    pub fn zone_sign_is_strong(&self, call: &str, t_start: f64, t_end: f64) -> bool {
        let lo = t_start - ZONE_SIGN_SLACK_S;
        let hi = t_end + ZONE_SIGN_SLACK_S;
        self.run
            .iter()
            .chain(self.caller.iter())
            .chain(self.previous.iter())
            .filter(|x| {
                x.sender.as_deref().is_some_and(|s| same_station(s, call))
                    && x.report.is_some()
                    && x.t_last >= lo
                    && x.t_last <= hi
            })
            .max_by(|a, b| a.t_last.total_cmp(&b.t_last))
            .is_some_and(
                |x| matches!(&x.call, AreaCall::Known { evidence, .. } if evidence.is_strong()),
            )
    }

    /// The key silence of `channel` for its word feed (see [`ChannelWords::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.words.set_key_silence(channel, silence_s);
    }

    /// A new card for `format`, keeping the operator's callsign and mode; the same format changes nothing.
    pub fn set_format(&mut self, format: ExchangeFormat) {
        if format != self.format {
            *self = self.fresh_with(format);
        }
    }

    /// An empty card with the same format, callsign and mode (a new file starts so).
    pub fn fresh(&self) -> QsoFsm {
        self.fresh_with(self.format.clone())
    }

    fn fresh_with(&self, format: ExchangeFormat) -> QsoFsm {
        let mut f = QsoFsm::new(format, self.own.as_deref().unwrap_or(""));
        f.mode = self.mode;
        f.source = self.source;
        f.turns = self.turns.clone();
        f
    }

    /// The finished exchanges of the list, the newest `n`, oldest first (the card's "Poprzednie").
    pub fn previous(&self, n: usize) -> Vec<AreaView> {
        let all = self.list_views();
        let skip = all.len().saturating_sub(n);
        all.into_iter().skip(skip).collect()
    }

    /// The list as the card shows it. Pinned to the run station (see [`QsoFsm::pinned`]), the list holds the caller's exchange, which is
    /// not on it yet, as its newest entry, and not the copy of the run station's exchange that is on the card (round 4, decision 2).
    fn list_views(&self) -> Vec<AreaView> {
        let pinned_run = self.pinned().then_some(self.run.as_ref()).flatten();
        // the copy is the run station's exchange of the same start (its votes may have grown since it was copied)
        let is_copy = |x: &Exch, r: &Exch| x.t_start == r.t_start && x.call == r.call;
        let mut out: Vec<AreaView> = self
            .previous
            .iter()
            .filter(|x| pinned_run.is_none_or(|r| !is_copy(x, r)))
            .map(|x| self.listed(x))
            .collect();
        if let Some(c) = self
            .caller
            .as_ref()
            .filter(|c| pinned_run.is_some() && c.report.is_some() && !c.archived)
        {
            out.push(self.listed(c));
        }
        out
    }

    /// A channel closed: its last word is read and the channel leaves the open ones. The stations stay: the end of a signal keeps the
    /// card (the old card's `area_run_call` keeps the forgotten run station), and a retune is [`QsoFsm::retune`], not this.
    pub fn end_channel(&mut self, channel: u32) {
        if let Some(w) = self.words.end_channel(channel) {
            self.push_word(&w);
        }
        self.open.retain(|c| *c != channel);
    }

    /// A channel's card is kept with its stations when the channel closes (the old card's `flush_channel`): the word being typed is read,
    /// the stations stay. Here the same as [`QsoFsm::end_channel`].
    pub fn flush_channel(&mut self, channel: u32) {
        self.end_channel(channel);
    }

    /// The frequency changed at `t`: the words still open are read, then the card is empty (plan B 2.4, decision 2026-12-04 3).
    pub fn retune(&mut self) {
        for ch in std::mem::take(&mut self.open) {
            if let Some(w) = self.words.end_channel(ch) {
                self.push_word(&w);
            }
        }
        let t = self.now;
        self.apply(t, Event::Retune);
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at `at_s`.
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.turns.note(delta_hz, at_s);
    }

    /// The same turns as another reader knows of (this one begins in the middle of one).
    pub(crate) fn set_turns(&mut self, turns: FastTurns) {
        self.turns = turns;
    }

    /// The operator chose a mode (plan B 2.6). A change ends the QSO on the card (its record goes to the list).
    pub fn set_mode(&mut self, mode: Mode) {
        let t = self.now;
        self.apply(t, Event::Mode(mode));
    }

    /// The operator set his callsign (empty: none).
    pub fn set_own_call(&mut self, call: &str) {
        let t = self.now;
        self.apply(t, Event::OwnCall(call.to_string()));
    }

    /// The operator swapped the roles on the card (plan B 2.4, I5): a swap does something only with an exchange on the card.
    pub fn swap(&mut self) {
        let t = self.now;
        self.apply(t, Event::Swap);
    }

    /// The callsign the callsign tracker holds for the station on the card (its spelling only; empty clears it).
    pub fn set_call_candidate(&mut self, call: &str) {
        let c = call.trim().to_uppercase();
        self.candidate = (!c.is_empty()).then_some(c);
    }

    /// Reads one finished word: the over boundary, the sender rule, the words after it (plan B 2.3). The events it gives are
    /// applied at once; the classification is the one of the old card, word for word.
    pub fn push_word(&mut self, w: &Word) {
        let t = w.t_start;
        self.now = self.now.max(w.t_end);
        // read while the band went by (`crate::turns`): it names nobody and is no field of an exchange
        if self.turns.hides(w.t_start, w.t_end) {
            self.awaiting_field = false;
            return;
        }
        let rtty = self.source == TextSource::Rtty;
        // T52.3: the `RYRY...` line of an RTTY transmitter is filling, not a word of the QSO
        if rtty && is_ryry_filler(&w.text) {
            return;
        }
        let gap = self.over.last_end().map_or(0.0, |end| w.t_start - end);
        let first_word = self.over.last_end().is_none();
        let boundary = self.over.advance(w.t_start, w.t_end);
        // round 5, item 2d (I1 in session 1064, hand keying at 14 WPM): inside one `DE` phrase (`ZK7CE DE P8G 5NN 40`) a pause shorter than
        // a paragraph does not end the over. The zone check's over (`OVER_GAP_S`) stays as it is; the card's sender rule forgets a
        // `DE` sender at a new over (`new_over_after`), so a pause of 1,5 s to 3 s after `DE` or after its callsign took the sender away
        // and the station answered was read as the caller to come. A pause before another station's callsign still ends the over.
        let phrase_word_is_report = w.text.get(..3).is_some_and(is_report);
        let in_de_phrase = (self.de_phrase == 1 && valid_call(&w.text) && !is_report(&w.text))
            || (self.de_phrase == 2 && phrase_word_is_report);
        // round 7, item 2 (h-wpm14, the end of the QSO: 202 `brak` against 47 in the old card): the same holds inside `CQ <CALL>`. A hand
        // keyed pause of 1,5 s to 3 s after `CQ` ended the over, and the window of the CQ closed with it (the CQ was the last word of the
        // over), so the station of the CQ was not taken. The callsign after `CQ` is the station of that `CQ`, not the next over.
        // round 10, item 1 (CRB9-1, T38.20 round 9 review): only a `CQ` that opens its over keeps the callsign after it in the same over, and only
        // with a pause under `PARAGRAPH_GAP_S`. In `TU X CQ` the `CQ` ends the over of `TU`, and a callsign after a 2 s pause is another station.
        let in_cq_phrase = self.cq_phrase
            && self.over_cq_head
            && gap < PARAGRAPH_GAP_S
            && valid_call(&w.text)
            && !is_report(&w.text);
        let boundary = Boundary {
            new_over: boundary.new_over
                && !((in_de_phrase || in_cq_phrase)
                    && !boundary.by_line_break
                    && !boundary.by_pause),
            ..boundary
        };
        // the head of the over: it starts at a `CQ` (the first word of a tracker or of a new over) and holds while its words are `CQ`,
        // `TEST`, `DE` or callsigns (round 10, item 1)
        let head_word = matches!(w.text.as_str(), "CQ" | "TEST" | "DE")
            || (valid_call(&w.text) && !is_report(&w.text));
        self.over_cq_head = if boundary.new_over || first_word {
            w.text == "CQ"
        } else {
            self.over_cq_head && head_word
        };
        self.de_phrase = match w.text.as_str() {
            "DE" => 1,
            t if self.de_phrase == 1 && valid_call(t) && !is_report(t) => 2,
            _ => 0,
        };
        self.cq_phrase = w.text == "CQ";
        if boundary.new_over {
            // round 4, item 6: the callsign in front of a `DE` and the one before a report belong to the transmission that has them
            self.last_call = None;
            self.de_lead = None;
            self.end_over(t);
            // an RTTY line break ends the window of the run station at once (T38.6b review 3), as the old tracker does; a line
            // that begins with `DE` after a plain CQ line is the sender's line and is not ended by the break (T38.6b review 3-4)
            let de_after_plain_cq_line = w.text == "DE" && self.cq_line_call != Some(true);
            let gap = if boundary.by_line_break && !de_after_plain_cq_line {
                f64::INFINITY
            } else {
                gap
            };
            self.rule.new_over_after(gap);
        }
        if boundary.new_over && boundary.by_line_break {
            self.cq_line_call = None;
        }
        if w.prosign {
            self.rule.prosign();
            self.pending_run = None;
            self.awaiting_field = false;
            return;
        }
        let text = w.text.as_str();
        // the callsign in front of `DE` (round 3, item 4): the sender rule keeps no addressee for the `DE` form, the card reads it here
        if text == "DE" {
            self.de_lead = self.last_call.take();
        } else if valid_call(text) && !is_report(text) {
            self.last_call = Some(text.to_string());
        } else {
            self.last_call = None;
        }
        // the word `TEST` between `CQ` and the station keeps the basis of the run station (`CQ TEST DL1ABC`)
        // T52.3 (RTTY): in `CQ CQ DE <call> <call> K` the callsign after `DE` is the station of the `CQ`, so `DE` keeps the basis
        let keep_for_de = rtty && text == "DE" && self.over_cq_head;
        let via_de = rtty && std::mem::replace(&mut self.cq_de, keep_for_de);
        let mut run_basis = if text == "TEST" || keep_for_de {
            self.pending_run
        } else {
            self.pending_run.take()
        };
        // a callsign after a `TEST` that begins an over opens a QSO as a `CQ` does (T38.20 A1); the rule is read before the word
        if self
            .rule
            .test_opens_qso(is_call_shaped(text), text, w.t_start)
        {
            self.apply(t, Event::Cq { call: None });
            run_basis = Some(Basis::RunCq);
        }
        let glued = (text.len() > 3 && text.is_char_boundary(3))
            .then(|| text.split_at(3))
            .filter(|(r, f)| is_report(r) && self.format.field_matches(f));
        let report_like = is_report(text) || glued.is_some();
        // T52.3 (RTTY): a `CQ` that ends a line which named its station already (`CQ TEST DL1ABC DL1ABC CQ`) repeats the call, it is not
        // another CQ: it keeps the station of the line
        let trailing_cq = rtty
            && text == "CQ"
            && self.cq_line_call == Some(true)
            && self.over_cq_head
            && !boundary.new_over
            && self.phase == Phase::RunKnown;
        // the callsign on the line of a CQ (the old tracker's `cq_line_call`)
        if text == "CQ" {
            if !trailing_cq {
                self.cq_line_call = Some(false);
            }
        } else if self.cq_line_call == Some(false) && is_call_shaped(text) {
            self.cq_line_call = Some(true);
        }
        // T52.3 (RTTY): a `73` or `SK` that is the exchange field (serial number 73, Saskatchewan in a list of states and provinces),
        // read where the field is awaited or said again, is not a farewell
        let field_word = (self.awaiting_field || self.last_field.as_deref() == Some(text))
            && self.format.field_matches(text);
        match text {
            "CQ" if trailing_cq => {}
            "CQ" => {
                self.close_pending = false;
                self.apply(t, Event::Cq { call: None });
                self.pending_run = Some(Basis::RunCq);
            }
            "TU" => {
                // the QSO closes at the end of the over: a report in the same over (`TU 5NN 15`) is the QSO's (CRB1-1)
                self.close_pending = true;
                self.over_closing = rtty;
                self.pending_run = Some(Basis::RunTu);
            }
            // T52.3 (RTTY): `73` and `SK` close the QSO at the end of the over, as `TU` does; `QSL` alone is only an acknowledgement
            "73" | "SK" if rtty && !field_word => {
                self.close_pending = true;
                self.over_closing = true;
            }
            "AGN" | "?" => self.apply(t, Event::Query),
            "R" | "QSL" => self.apply(t, Event::Ack),
            _ => {}
        }
        let runs = |rule: &SenderRule| rule.cq_station(w.t_start).map(str::to_string);
        let ran = runs(&self.rule).filter(|_| report_like);
        let att = self.rule.feed(text, w.t_start, w.t_end, report_like);
        // the report says that the station after the first `TEST` heard was only called ([`crate::roles::RunStation::report`])
        if ran.is_some() && runs(&self.rule).is_none() {
            let named = self.run.as_ref().and_then(Exch::known_call);
            if named.map(str::to_string) == ran {
                self.run = None;
                self.phase = Phase::Empty;
            }
        }
        let call_word = !report_like && valid_call(text) && !is_call_lookalike(text);
        if call_word {
            // round 10, item 2 (CRB9-2): a callsign counts once per transmission (`DL1ABC DL1ABC` in one over is one hearing)
            if !self.over_calls.iter().any(|c| c == text) {
                self.count_call(text);
            }
            self.over_calls.push(text.to_string());
            if let Some(b) = run_basis {
                // the station a `CQ` named is stamped when its word ends (the rule's window is read there)
                if via_de
                    || self
                        .rule
                        .cq_station(w.t_end)
                        .is_some_and(|c| same_station(c, text))
                {
                    self.apply(
                        t,
                        Event::RunCall {
                            call: text.to_string(),
                            basis: b,
                        },
                    );
                }
            }
        }
        if let Some(a) = att {
            self.over_report = true;
            let sender_own = a.sender.as_deref().is_some_and(|s| self.is_own(s));
            let who = match (&a.sender, a.role) {
                _ if sender_own => Who::Own,
                (None, _) => Who::Unknown,
                (Some(_), Role::Run) => Who::Run,
                (Some(_), Role::Caller) => Who::Caller,
                (Some(_), _) => Who::Unknown,
            };
            let report = glued.map_or_else(|| text.to_string(), |(r, _)| r.to_string());
            let own_report = who == Who::Own;
            // the `DE` form (`DM8H DE AK6PUN 5NN 29`): the callsign before `DE` is the addressee when the rule names none
            let de_to = self.de_lead.take().filter(|c| {
                a.evidence == Evidence::Named && a.sender.as_deref() != Some(c.as_str())
            });
            let ex = Exchange {
                sender: a.sender.clone(),
                basis: Basis::from_evidence(a.evidence),
                who,
                to: a.lead.clone().or_else(|| a.addressee.clone()).or(de_to),
                report,
                t_start: w.t_start,
                t_end: w.t_end,
            };
            self.last_field = None;
            self.apply(t, Event::Exchange(ex));
            if let Some((_, f)) = glued {
                self.apply(w.t_end, Event::Field(f.to_string()));
                self.awaiting_field = false;
                self.last_field = Some(f.to_string());
            } else {
                // the field of the operator's own over is not the station's (the old tracker's `skip_own`, CRB1-3)
                self.awaiting_field = !own_report;
            }
            return;
        }
        let any_format = matches!(self.format, ExchangeFormat::RstAny);
        let fits = self.format.field_matches(text)
            || (any_format && text.chars().all(|c| c.is_ascii_alphanumeric()));
        // round 4, item 5 (`basic-report-field-heard-twice`, `glued-report-and-field`): the same field said again at once is heard again
        let repeat = !self.awaiting_field
            && !report_like
            && self.last_field.as_deref() == Some(text)
            && self.last.is_some();
        let field = (self.awaiting_field && fits && !report_like) || repeat;
        // an exchange with two fields (T52.9): a word of the second field goes to it, and the words that follow are read as fields
        // too, so that the two fields come in any order; for any other format `second` is false and nothing here changes
        let second = field && self.format.is_second_field(text);
        if second {
            self.apply(w.t_start, Event::Field2(text.to_string()));
        } else if field {
            self.apply(w.t_start, Event::Field(text.to_string()));
        }
        self.last_field = field.then(|| text.to_string());
        self.awaiting_field = field && matches!(self.format, ExchangeFormat::AllOf(_));
    }

    /// Whether `call` is the run station or the caller on the card (a station the card already has).
    fn station_on_card(&self, call: &str) -> bool {
        [self.run.as_ref(), self.caller.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(Exch::known_call)
            .any(|k| same_station(k, call))
    }

    /// The callsign word of the current over that reads one letter off `sender` (not the same word): the reading the rule did not keep
    /// (round 11, item 2). The over's callsign words are in `over_calls` before the report that follows them.
    fn other_reading(&self, sender: &str) -> Option<String> {
        self.over_calls
            .iter()
            .find(|w| w.as_str() != sender && near_station(w, sender) && !self.is_own(w))
            .cloned()
    }

    /// A transmission ends: a transmission of callsigns only is an event of its own (the caller who sent his callsign alone).
    fn end_over(&mut self, t: f64) {
        let calls = std::mem::take(&mut self.over_calls);
        let had_report = std::mem::replace(&mut self.over_report, false);
        self.closing_over = std::mem::take(&mut self.over_closing);
        if !calls.is_empty() && !had_report {
            self.apply(t, Event::CallOnly { calls });
        }
        self.closing_over = false;
        if std::mem::take(&mut self.close_pending) {
            self.apply(t, Event::Close);
        }
    }

    /// Applies one event at stream time `t` (plan B 2.4–2.6). Public so that tests and the shadow mode can drive the machine
    /// directly; the classifier calls it for the words.
    pub fn apply(&mut self, t: f64, ev: Event) {
        self.now = self.now.max(t);
        let pending = self.bare_undo.take();
        match ev {
            Event::Cq { call } => {
                // round 4, item 3: a CQ that names the station on the card, one letter off at most, is the same station: the card keeps
                // it with its spelling (the spelling changes only by the vote of [`QsoFsm::spelling_kept`])
                let keep = self.mode != Mode::Run
                    && call
                        .as_deref()
                        .zip(self.run.as_ref().and_then(Exch::known_call))
                        .is_some_and(|(c, r)| same_station(c, r));
                // a bare CQ does not name the station yet: the one on the card is remembered for the word after it
                let was = (call.is_none() && self.mode != Mode::Run)
                    .then(|| self.run.clone().filter(|r| r.known_call().is_some()))
                    .flatten();
                self.start_qso(t, keep);
                self.qso_id += 1;
                self.cq_was = was;
                if keep {
                    self.phase = Phase::RunKnown;
                } else {
                    self.run = None;
                    self.phase = Phase::CqHeard;
                    if self.mode == Mode::Run {
                        self.set_run_own(t);
                    } else if let Some(c) = call {
                        self.run_call(t, &c, Basis::RunCq);
                        self.phase = Phase::RunKnown;
                    } else {
                        self.run = Some(Exch::unheard(t));
                    }
                }
            }
            Event::RunCall { call, basis } => {
                // in Run the operator is the run station; in S&P the operator's callsign is never the run station (plan B 2.6, I1 in (d));
                // in Listen the text decides, and the operator's own CQ names him as the run station (strong: `RunCq`)
                if self.mode == Mode::Run || (self.mode == Mode::SnP && self.is_own(&call)) {
                    return;
                }
                if self.mode == Mode::SnP && self.caller_call_is(&call) {
                    return;
                }
                // round 4, item 3: the station of a bare CQ, named again one letter off or the same, keeps its spelling on the card
                if let Some(old) = self
                    .cq_was
                    .take()
                    .and_then(|x| x.known_call().map(str::to_string))
                    .filter(|oc| same_station(oc, &call))
                {
                    if self.run.as_ref().and_then(Exch::known_call).is_none() {
                        self.run = Some(Exch::station(&old, basis, Who::Run, t));
                    }
                }
                self.begin_if_idle();
                self.run_call(t, &call, basis);
                if matches!(self.phase, Phase::Empty | Phase::CqHeard) {
                    self.phase = Phase::RunKnown;
                }
            }
            Event::CallOnly { calls } => {
                if let [c] = calls.as_slice() {
                    if self.operator_runs() && !self.is_own(c) {
                        self.caller_call(t, c, Basis::Mode);
                    }
                }
                // S&P (round 3, item 4): the operator's own callsign alone is his call (a CQ of his); a new QSO begins, and the run
                // station of the last one is not the station of this one until it is named again
                // (`TU <OWN>` in the same over is the run station's close, not the operator's call: no `close_pending`)
                // round 4, item 6: only with an exchange on the card (in an exchange or closed), not after a CQ or a run station alone
                if self.mode == Mode::SnP
                    && !self.close_pending
                    && !calls.is_empty()
                    && calls.iter().all(|c| self.is_own(c))
                    && matches!(self.phase, Phase::InExchange | Phase::Closed)
                {
                    self.start_qso(t, false);
                    self.qso_id += 1;
                    self.phase = Phase::Empty;
                }
                // round 7, item 2 (h-wpm14, the end of the QSO: `brak` 202 against 47 in the old card): the run station's own callsign alone,
                // after its `TU` (`TU CT1K TEST` with a pause before the callsign), is the rest of the closing over, not the start of the
                // next QSO; a new QSO would move its exchange to the list and leave its callsign on the card with no exchange
                // round 10, item 3 (CRB9-3): the over is the run station's alone only when every callsign in it is the run station's (`TU G1SAT
                // K1AB` with K1AB on the card is a new station with it, not the close of K1AB)
                let run = self.run.as_ref().and_then(Exch::known_call);
                let run_alone = !calls.is_empty() && calls.iter().all(|c| run == Some(c.as_str()));
                // T52.3 (RTTY): the farewell of the other station (`<RUN> DE <CALLER> 73 SK` after the run station closed) is the rest of the
                // closing, not the start of the next QSO
                let farewell = self.closing_over
                    && !calls.is_empty()
                    && calls.iter().all(|c| self.station_on_card(c));
                if self.phase == Phase::Closed && !run_alone && !farewell {
                    self.start_qso(t, true);
                    self.qso_id += 1;
                    self.phase = Phase::Empty;
                }
            }
            Event::Exchange(e) => self.exchange(t, e),
            Event::Field(f) => {
                if let Some(u) = pending {
                    if self.last == Some(u.target)
                        && u.prior_field.as_deref().is_some_and(|p| p != f)
                    {
                        self.undo_bare(u.restore);
                    }
                }
                let target = self.last;
                let slot = match target {
                    Some(Target::Run) => self.run.as_mut(),
                    Some(Target::Caller) => self.caller.as_mut(),
                    None => None,
                };
                if let Some(x) = slot {
                    if x.report.is_some() && t - x.t_last <= EXCHANGE_WINDOW_S {
                        x.vote(&f, t);
                        x.t_last = t;
                        if !weak_known(&x.call) {
                            x.heard_t = t;
                        }
                    }
                }
            }
            Event::Field2(f) => {
                let slot = match self.last {
                    Some(Target::Run) => self.run.as_mut(),
                    Some(Target::Caller) => self.caller.as_mut(),
                    None => None,
                };
                if let Some(x) = slot {
                    if x.report.is_some() && t - x.t_last <= EXCHANGE_WINDOW_S {
                        x.vote2(&f, t);
                        x.t_last = t;
                        if !weak_known(&x.call) {
                            x.heard_t = t;
                        }
                    }
                }
            }
            Event::Query => self.queried = true,
            Event::Ack => {}
            Event::Close => {
                if self.has_exchange() {
                    self.phase = Phase::Closed;
                }
            }
            Event::Retune => {
                // the areas are empty (decision 2026-12-04, item 3); the finished exchanges stay in the list, as the old card keeps them.
                // Round 11, item 1b (T38.20 round 10, the first QSO before a retune was missing from the list): the exchanges with a report
                // that the areas hold go to the list here, as the old card keeps them; a copy already in the list is not listed twice
                self.archive_run();
                let held_caller = self.caller.take();
                self.archive(held_caller);
                self.cq_was = None;
                self.last_own = false;
                self.last_call = None;
                self.de_lead = None;
                // round 10, item 10 (CRB9-10): the phrase words read before the retune do not join the words after it
                self.de_phrase = 0;
                self.cq_phrase = false;
                self.over_cq_head = false;
                self.run = None;
                self.caller = None;
                self.phase = Phase::Empty;
                self.swap_now = None;
                self.addressed = None;
                self.last = None;
                self.current = None;
                self.awaiting_field = false;
                self.pending_run = None;
                self.over_calls.clear();
                self.over_report = false;
                self.close_pending = false;
                self.cq_line_call = None;
                self.rule.reset();
                self.over.reset();
                if self.mode == Mode::Run {
                    self.set_run_own(t);
                }
            }
            Event::Swap => {
                if self.has_exchange() {
                    self.toggle_swap(t);
                }
            }
            Event::Mode(m) => {
                if m != self.mode {
                    self.cq_was = None;
                    // round 10, item 10 (CRB9-10): a new mode starts with no phrase read before it
                    self.de_phrase = 0;
                    self.cq_phrase = false;
                    self.over_cq_head = false;
                    self.mode = m;
                    self.start_qso(t, true);
                    self.run = None;
                    self.phase = Phase::Empty;
                    if self.mode == Mode::Run {
                        self.set_run_own(t);
                    }
                }
            }
            Event::OwnCall(c) => {
                self.own = normalise_own(&c);
                self.rule.set_own_call(self.own.as_deref());
                if self.mode == Mode::Run {
                    self.set_run_own(t);
                }
            }
            Event::Tick => {
                // T52.3 (RTTY): the lines of an RTTY QSO (a ragchew above all) are long, and the caller stays on the card while the QSO is open
                // or closed (its record stays until the next QSO, or until the run station is forgotten)
                let rtty_open = self.source == TextSource::Rtty
                    && matches!(self.phase, Phase::InExchange | Phase::Closed);
                if !rtty_open
                    && self
                        .caller
                        .as_ref()
                        .is_some_and(|c| t - c.t_last > EXCHANGE_WINDOW_S)
                {
                    let c = self.caller.take();
                    self.archive(c);
                }
                let own_run = self
                    .run
                    .as_ref()
                    .and_then(Exch::known_call)
                    .is_some_and(|c| self.is_own(c));
                let limit = if own_run { OWN_RUN_S } else { CQ_CALL_MEMORY_S };
                if self.mode != Mode::Run
                    && self.run.as_ref().is_some_and(|r| t - r.heard_t > limit)
                {
                    // round 12 (I3): the forgotten run station ends its QSO on the card, as a retune does (phase idle, so the next
                    // transmission begins a new QSO); otherwise a later `?` in the run area belonged to the old QSO
                    self.archive_run();
                    self.phase = Phase::Empty;
                }
            }
        }
    }

    /// Whether an exchange with a report is on the card (the swap and the close need one).
    fn has_exchange(&self) -> bool {
        self.run.as_ref().is_some_and(|x| x.report.is_some())
            || self.caller.as_ref().is_some_and(|x| x.report.is_some())
    }

    /// The caller's station on the card is `call`.
    fn caller_call_is(&self, call: &str) -> bool {
        self.caller
            .as_ref()
            .and_then(Exch::known_call)
            .is_some_and(|c| same_station(c, call))
    }

    /// The operator runs: his own callsign is the run station (plan B 2.6, Run).
    fn set_run_own(&mut self, t: f64) {
        if let Some(o) = self.own.clone() {
            if self.run.as_ref().and_then(Exch::known_call) != Some(o.as_str()) {
                self.archive_run();
                self.run = Some(Exch::station(&o, Basis::Operator, Who::Run, t));
            }
            self.phase = Phase::RunKnown;
        }
    }

    /// Puts an exchange that has a report into the list of the finished ones (a station without a report is not listed; an
    /// exchange whose copy is in the list already is not listed twice).
    fn archive(&mut self, x: Option<Exch>) {
        if let Some(x) = x.filter(|x| x.report.is_some() && !x.archived) {
            self.push_previous(x);
        }
    }

    /// Appends one exchange to the list, keeping its bound.
    fn push_previous(&mut self, x: Exch) {
        self.previous.push(x);
        if self.previous.len() > PREVIOUS_KEPT {
            self.previous.remove(0);
        }
    }

    /// The exchange that holds the area `t` goes to the list as a copy, and it stays on the card (the old card's history, when
    /// another exchange takes the current place). It is marked, so that it is not listed again when it leaves its area.
    fn archive_held(&mut self, t: Target) {
        let held = match t {
            Target::Run => self.run.as_mut(),
            Target::Caller => self.caller.as_mut(),
        };
        if let Some(h) = held.filter(|h| h.report.is_some() && !h.archived) {
            h.archived = true;
            let copy = h.clone();
            self.push_previous(copy);
        }
    }

    /// The run station's exchange goes to the list; the station stays.
    fn archive_run(&mut self) {
        let old = self.run.take();
        self.archive(old);
    }

    /// The run station on the card is `call` (named by its CQ, by `TU <CALL>`, or by the operator in S&P).
    fn run_call(&mut self, t: f64, call: &str, basis: Basis) {
        if self
            .run
            .as_ref()
            .and_then(Exch::known_call)
            .is_some_and(|c| same_station(c, call))
        {
            return;
        }
        self.archive_run();
        self.run = Some(Exch::station(call, basis, Who::Run, t));
    }

    /// The caller on the card is `call` (the operator's call to him, the one the run station addressed, or a caller in Run).
    fn caller_call(&mut self, t: f64, call: &str, basis: Basis) {
        if self.caller_call_is(call) {
            return;
        }
        let old = self.caller.take();
        self.archive(old);
        let mut station = Exch::station(call, basis, Who::Caller, t);
        // the station the run station addressed is the addressee of the area until its own report comes
        if basis == Basis::Addressed {
            station.to = Some(call.to_string());
        }
        self.caller = Some(station);
    }

    /// A QSO begins while the card is idle: its number rises (the first transmission of a QSO without a `CQ`).
    fn begin_if_idle(&mut self) {
        if self.phase == Phase::Empty {
            self.qso_id += 1;
        }
    }

    /// A new QSO starts on the card: the exchanges with reports go to the list, the callers leave the card, the run station stays
    /// when `keep_run` (its exchange leaves it). The swap ends here (plan B 2.4, I5). The number of the QSO is the caller's to raise.
    fn start_qso(&mut self, t: f64, keep_run: bool) {
        let run = self.run.take();
        let caller = self.caller.take();
        self.archive(run.clone());
        self.archive(caller);
        self.run = if keep_run {
            run.and_then(|r| {
                r.known_call()
                    .map(|c| Exch::station(c, basis_of(&r.call), Who::Run, t))
            })
        } else {
            None
        };
        self.swap_now = None;
        self.addressed = None;
        self.reads.clear();
        self.qso_calls.clear();
        self.last_own = false;
    }

    /// Counts one more reading of the callsign `s` in the current QSO (round 4, item 3, the spelling vote).
    fn count_read(&mut self, s: &str) {
        if let Some((_, n)) = self.reads.iter_mut().find(|(c, _)| c == s) {
            *n = n.saturating_add(1);
        } else if self.reads.len() < READS_KEPT {
            self.reads.push((s.to_string(), 1));
        }
    }

    /// Counts one more hearing of the callsign word `s` in the current QSO (round 5, item 4).
    fn count_call(&mut self, s: &str) {
        if let Some((_, n)) = self.qso_calls.iter_mut().find(|(c, _)| c == s) {
            *n = n.saturating_add(1);
        } else if self.qso_calls.len() < READS_KEPT {
            self.qso_calls.push((s.to_string(), 1));
        }
    }

    /// How often the callsign word `s` was heard in the current QSO (0 when never).
    fn call_count(&self, s: &str) -> u32 {
        self.qso_calls
            .iter()
            .find(|(c, _)| c == s)
            .map_or(0, |(_, n)| *n)
    }

    /// Round 5, item 4 (P1 damaged, `g-corrupted` and `g-lost`): a reading of a sender one letter off a callsign of this QSO is the
    /// clean station, damaged on the air, when that callsign was heard at least [`DAMAGE_CONFIRM`] times in the QSO and no less often
    /// than the reading (the reading itself counts). The operator's own callsign is never the clean one. Otherwise the reading stands.
    fn clean_reading(&self, s: &str) -> String {
        let heard = self.call_count(s);
        self.qso_calls
            .iter()
            .filter(|(c, n)| {
                *n >= DAMAGE_CONFIRM
                    && *n >= heard
                    && c != s
                    && c.chars().count() >= DAMAGE_MIN_LEN
                    && same_station(c, s)
                    && !self.is_own(c)
            })
            .max_by_key(|(_, n)| *n)
            .map_or_else(|| s.to_string(), |(c, _)| c.clone())
    }

    /// How often the reading `s` was heard in the current QSO (0 when never).
    fn read_count(&self, s: &str) -> u32 {
        self.reads
            .iter()
            .find(|(c, _)| c == s)
            .map_or(0, |(_, n)| *n)
    }

    /// Round 4, item 3 (P5 M3b): a strong reading one letter off the callsign the area holds keeps that callsign's spelling, unless the
    /// reading was heard at least [`SPELLING_SWITCH_MARGIN`] times more often in the QSO (the old card's rule, CRA-5). A reading
    /// without that confirmation does not change the spelling of the station on the card. `None`: the reading takes the area.
    fn spelling_kept(&self, target: Target, s: &str) -> Option<String> {
        let area = match target {
            Target::Run => self.run.as_ref(),
            Target::Caller => self.caller.as_ref(),
        }?;
        let r = area.known_call()?;
        let confirmed = self.read_count(s) >= self.read_count(r) + SPELLING_SWITCH_MARGIN;
        (r != s && near_station(r, s) && !self.is_own(r) && !self.is_own(s) && !confirmed)
            .then(|| r.to_string())
    }

    /// Whether the operator's swap is on the card now (the areas trade places).
    fn swapped(&self) -> bool {
        self.swap_now.is_some()
    }

    /// The operator's swap: on, or (a second one) off. A swap on is listed with the exchanges finished in it; taking it back takes
    /// its entry out of the list (the old card's `swap_log`, UX38c-1).
    fn toggle_swap(&mut self, t: f64) {
        if let Some(m) = self.swap_now.take() {
            if self.swap_log.last() == Some(&m) {
                self.swap_log.pop();
            }
            return;
        }
        let run = self
            .run
            .as_ref()
            .and_then(|r| r.known_call().map(|c| (c.to_string(), basis_of(&r.call))));
        let mark = SwapMark {
            qso: self.qso_id,
            from: t,
            run,
        };
        self.swap_now = Some(mark.clone());
        self.swap_log.push(mark);
        if self.swap_log.len() > SWAPS_KEPT {
            self.swap_log.remove(0);
        }
    }

    /// The run station a swap of the operator gave in QSO `qso` before an exchange that started at `t_start` (CRB2-8, the list's and the
    /// area's rule, UX38c-1): the callsign and its basis, `None` when no swap of that QSO came first.
    fn swap_run(&self, qso: u64, t_start: f64) -> Option<(String, Basis)> {
        self.swap_log
            .iter()
            .find(|m| m.qso == qso && t_start >= m.from)
            .and_then(|m| m.run.clone())
    }

    /// The view of a finished exchange of the list: inside a swap of the operator (made in its QSO, before the exchange) it shows the
    /// swap's run station as the run station, as the old card's list does (UX38c-1).
    fn listed(&self, x: &Exch) -> AreaView {
        let mut v = x.view();
        if let Some((call, evidence)) = self.swap_run(x.qso, x.t_start) {
            v.call = AreaCall::Known { call, evidence };
            v.who = Who::Run;
        }
        v
    }

    /// The operator runs the QSO on the card: the mode is Run, or the mode is Listen and the run station is his own callsign (his own
    /// CQ, round 4, item 2). In S&P he never runs (the station he works does).
    fn operator_runs(&self) -> bool {
        match self.mode {
            Mode::Run => true,
            Mode::Listen => self
                .run
                .as_ref()
                .and_then(Exch::known_call)
                .is_some_and(|c| self.is_own(c)),
            Mode::SnP => false,
        }
    }

    /// Round 4, item 1 (P3 c, P2 c, I3): in S&P a transmission with no sender named, whose callsign comes in front of the report, is the
    /// operator's own over when the run station has an exchange to his callsign in the exchange window (a), or when that callsign is
    /// the run station (b). The operator's over is then read as his over, which runs the station it names.
    fn operator_sends_to_run(&self, e: &Exchange) -> bool {
        if self.mode != Mode::SnP || e.sender.is_some() {
            return false;
        }
        let Some(x) = e.to.as_deref().filter(|x| !self.is_own(x)) else {
            return false;
        };
        let (a, b) = match self.run.as_ref() {
            // round 7, item 5 (CRB6-4): a QSO the run station closed (`TU`) is no exchange of the operator's over: the station that answers
            // after it is the caller, not the one he works
            Some(r) => (
                self.phase != Phase::Closed
                    && !self.close_pending
                    && r.to.as_deref().is_some_and(|t| self.is_own(t))
                    && e.t_start - r.t_last <= EXCHANGE_WINDOW_S,
                r.known_call().is_some_and(|c| same_station(c, x)),
            ),
            None => (false, false),
        };
        a || b
    }

    /// Round 4, item 1 (I3 = 2): in S&P a reading of the sender that is weak (`RunStale` or `Doubled`) and addressed to the run station
    /// is not the run station's over, and it does not take the run station's area: it is a caller's exchange.
    fn weak_to_run_station(&self, e: &Exchange) -> bool {
        self.mode == Mode::SnP
            && matches!(e.basis, Basis::RunStale | Basis::Doubled)
            && e.to.as_deref().is_some_and(|x| {
                self.run
                    .as_ref()
                    .and_then(Exch::known_call)
                    .is_some_and(|c| same_station(c, x))
            })
    }

    /// Round 12 (I3, the stale reading of the CQ station): in Listen, a sender that is weak by itself (`RunStale` or `Doubled`) and
    /// names another station than the run station the card holds strongly is no exchange of the run station: the run area keeps the
    /// strong station, and the reading goes to the caller's area (as [`QsoFsm::weak_to_run_station`] does in S&P). Otherwise the
    /// weak reading would take the run area as `?` (`StaleRun`), which replaces a known run station of the open QSO.
    fn weak_stale_to_other_than_run(&self, e: &Exchange) -> bool {
        let Some(sender) = e.sender.as_deref() else {
            return false;
        };
        self.mode == Mode::Listen
            && matches!(e.basis, Basis::RunStale | Basis::Doubled)
            && self.run.as_ref().is_some_and(|r| match &r.call {
                AreaCall::Known { call, evidence } => {
                    evidence.is_strong() && call != sender && !near_station(call, sender)
                }
                _ => false,
            })
    }

    /// The area a sender's exchange goes to, by the mode (plan B 2.6).
    fn target_of(&self, e: &Exchange) -> Target {
        match self.mode {
            Mode::Run => Target::Caller,
            Mode::SnP => {
                if self.weak_to_run_station(e) {
                    return Target::Caller;
                }
                let to_operator = e.to.as_deref().is_some_and(|t| self.is_own(t));
                let run_free = self
                    .run
                    .as_ref()
                    .and_then(Exch::known_call)
                    .is_none_or(|c| e.sender.as_deref().is_none_or(|s| same_station(c, s)));
                if e.who == Who::Run || (to_operator && run_free) {
                    Target::Run
                } else {
                    Target::Caller
                }
            }
            Mode::Listen => {
                // round 12 (I3): a weak reading of a station that is not the strongly known run station is no run station's exchange
                if self.weak_stale_to_other_than_run(e) {
                    return Target::Caller;
                }
                // a report with no sender while nobody is known to run is the run station's (T38.11, RU-4): the one that sent it
                // answers the callsign in front of it, which is the caller to come
                let run_unknown = self.run.as_ref().and_then(Exch::known_call).is_none();
                if e.who == Who::Run
                    || (e.sender.is_none() && run_unknown && !self.repeats_caller(e))
                {
                    Target::Run
                } else {
                    Target::Caller
                }
            }
        }
    }

    /// Whether `a` and `b` name one station for the addressee rule: the same reading, or one letter off (`near_station`).
    fn names_same(a: &str, b: &str) -> bool {
        a == b || near_station(a, b)
    }

    /// The known run station, kept under a weak reading of it (plan B 3, round 1, point 1; round 3, item 1). A reading that is not
    /// strong (a repeat after `AGN`, a stale one, a doubled or addressed one) and names the station (the same spelling, or one letter
    /// off: [`names_same`]) keeps the station on the card with the reading's own basis: the card shows the callsign of the station and
    /// the basis of this reading. The reading does not renew the station: its memory runs from [`Exch::heard_t`]. The station is
    /// not kept after the CQ memory, except by a repeat after `AGN` (`RunAgn`). Otherwise `None`.
    fn kept_run(&self, target: Target, s: &str, basis: Basis, t_start: f64) -> Option<AreaCall> {
        if target != Target::Run {
            return None;
        }
        let x = self.run.as_ref()?;
        // round 4, item 6: a one-letter-off reading keeps the station only from the readings that are not weak by themselves (a repeat
        // after `AGN`, a doubled or an addressed one); any other weak reading names the station by its spelling only
        let names = match basis {
            Basis::RunAgn | Basis::Doubled | Basis::Addressed => {
                Self::names_same as fn(&str, &str) -> bool
            }
            _ => |a: &str, b: &str| a == b,
        };
        match &x.call {
            AreaCall::Known { call, .. }
                if names(call, s)
                    && (basis == Basis::RunAgn || t_start - x.heard_t <= CQ_CALL_MEMORY_S) =>
            {
                Some(AreaCall::Known {
                    call: call.clone(),
                    evidence: basis,
                })
            }
            _ => None,
        }
    }

    /// A report with no sender that repeats the caller's report just heard (within [`CALLER_REPEAT_GAP_S`], to the same addressee or
    /// with none named) is the caller's repeat, not a new exchange of the run station (plan B 3, round 1, I1 source). The field after
    /// it decides the rest: another field is another exchange (round 2 CRB3-3, see [`BareUndo`]).
    fn repeats_caller(&self, e: &Exchange) -> bool {
        self.caller.as_ref().is_some_and(|x| {
            x.report.as_deref() == Some(e.report.as_str())
                && e.t_start - x.t_last <= CALLER_REPEAT_GAP_S
                && (x.to.is_none() || e.to.is_none() || x.to == e.to)
        })
    }

    /// The echo of the run station (round 2 CRB3-12): in `Listen`, a bare report `X 5NN 29` with the callsign `X` in front of it,
    /// which repeats the run station's last report and was addressed to the operator, within [`ECHO_GAP_S`]. It is the run
    /// station's repeat with its own callsign, not the caller `X`: `X` shows as `?` (`NeedsMode`) in the run area.
    fn echoes_run(&self, target: Target, e: &Exchange) -> bool {
        self.mode == Mode::Listen
            && target == Target::Run
            && e.sender.is_none()
            && e.to.as_deref().is_some_and(|x| !self.is_own(x))
            && self.run.as_ref().is_some_and(|x| {
                x.report.as_deref() == Some(e.report.as_str())
                    && e.t_start - x.t_last <= ECHO_GAP_S
                    && x.to.as_deref().is_some_and(|t| self.is_own(t))
            })
    }

    /// Round 7, item 1 (CRB6-1): the exchange the card heard last (in the area of the last target) has no sender, is addressed to the
    /// operator and lies within [`EXCHANGE_WINDOW_S`] of `t0`. A callsign in front of the next report is then not a sure caller: the
    /// operator's transmission to the station he answers and the run station's report to him are one QSO's exchange, and the sure caller
    /// would be the station the operator named. Checked before the exchange updates the card.
    fn last_unsigned_to_operator(&self, t0: f64) -> bool {
        let last = match self.last {
            Some(Target::Run) => self.run.as_ref(),
            Some(Target::Caller) => self.caller.as_ref(),
            None => None,
        };
        last.is_some_and(|r| {
            r.sender.is_none()
                && r.to.as_deref().is_some_and(|t| self.is_own(t))
                && t0 - r.t_last <= EXCHANGE_WINDOW_S
        })
    }

    /// Undoes a decision taken before its field was heard: the field said it was another exchange (see [`BareUndo`]).
    fn undo_bare(&mut self, restore: Restore) {
        match restore {
            Restore::Repeat { prior, fresh } => {
                self.caller = None;
                self.archive(Some(*prior));
                self.caller = Some(*fresh);
            }
            Restore::Echo {
                call,
                addressee,
                t: t0,
                caller_was_none,
                prior_to_operator,
            } => {
                if let Some(x) = self.run.as_mut() {
                    x.call = call;
                }
                // round 6, item 3 (P2 c): after the operator's X the callsign in front is no sure caller (see `exchange`); round 7, item 1
                // (CRB6-1): nor after an unsigned exchange to the operator, whose callsign in front is the one that answers it
                if caller_was_none && self.caller.is_none() && !self.swapped() && !prior_to_operator
                {
                    self.caller =
                        Some(Exch::station(&addressee, Basis::Addressed, Who::Caller, t0));
                }
            }
        }
    }

    /// The callsign an exchange shows on its area: the strong basis gives it, the rest is `?` with a reason (plan B 2.5). A report
    /// without a sender takes the station that the run station addressed (within the exchange window), or the caller of a Run
    /// card, or the run station's callsign (its mode basis, [`Basis::Mode`]).
    fn resolve(&self, target: Target, e: &Exchange) -> AreaCall {
        let addressed = self
            .addressed
            .as_ref()
            .filter(|(_, t)| e.t_start - t <= EXCHANGE_WINDOW_S)
            .map(|(a, _)| a.as_str());
        let run = self.run.as_ref().and_then(Exch::known_call);
        let caller = self.caller.as_ref().and_then(Exch::known_call);
        match e.sender.as_deref() {
            Some(raw) => {
                // round 5, item 4: a damaged reading gives way to the clean callsign of the QSO (see `clean_reading`). A caller named after
                // the run station's callsign in front of `DE` is another station, one letter off the run station (T38.20 step A2): it is
                // not taken for the run station's damaged reading
                let answers_run =
                    e.to.as_deref()
                        .zip(run)
                        .is_some_and(|(to, r)| same_station(to, r));
                // round 10, item 2 (CRB9-2): a sender named with its own report (`<to> DE <from> 5NN`, basis Named) is another station, not a
                // damaged reading of the QSO's callsign (`OK1XX DE DL1ABD 5NN 15` beside `DL1ABC`)
                let own_named = e.basis == Basis::Named;
                let clean = if answers_run || own_named {
                    raw.to_string()
                } else {
                    self.clean_reading(raw)
                };
                let s = clean.as_str();
                // the callsign tracker's reading of the sender, when it shows as this station in this area (old `shows_as`)
                let shown = self
                    .candidate
                    .as_deref()
                    .filter(|c| shows_as(c, s, role_of(e.who), run))
                    .unwrap_or(s)
                    .to_string();
                if self.mode == Mode::Listen
                    && run.is_none()
                    && e.basis == Basis::Named
                    && e.who != Who::Run
                    && addressed.is_some_and(|a| Self::names_same(a, s))
                {
                    // the station the run station addressed answers it: its role is the caller's, whatever the mode (round 2 CRB3-4)
                    AreaCall::Known {
                        call: s.to_string(),
                        evidence: Basis::Addressed,
                    }
                } else if self.mode == Mode::SnP
                    && self.own.is_none()
                    && run.is_none()
                    && e.basis == Basis::Named
                    && e.who != Who::Run
                    && e.to.is_some()
                {
                    // round 6, item 4 (P3 d, the operator's callsign not typed): `X DE Y 5NN` answers `X`, and whether `X` is the operator
                    // (then `Y` runs) or another station (then `Y` is the caller) cannot be told without his callsign. The area shows `?`
                    // with the reason `NeedsMode`, as in Słucham; the caller's area is not guessed
                    AreaCall::Unknown {
                        reason: Reason::NeedsMode,
                    }
                } else if self.mode == Mode::Listen
                    && run.is_none()
                    && e.basis == Basis::Named
                    && e.who != Who::Run
                {
                    // a named sender while nobody is known to run: whether it runs or calls depends on the operator's mode (CRB2-3,
                    // plan B 2.6 "Słucham"), so the area shows `?` with that reason, not the callsign in the caller's area. This holds
                    // for the form `X DE Y 5NN` too (round 5, the decision of 2026-12-04 after round 4: it replaces round 4's
                    // decision 1 on the P8 list, which showed Y as the caller)
                    AreaCall::Unknown {
                        reason: Reason::NeedsMode,
                    }
                } else if e.basis.is_strong() {
                    // round 4, item 3: a reading one letter off the station of the area keeps its spelling without confirmation
                    AreaCall::Known {
                        call: self.spelling_kept(target, s).unwrap_or(shown),
                        evidence: e.basis,
                    }
                } else if target == Target::Caller
                    && addressed.is_some_and(|a| Self::names_same(a, s))
                {
                    AreaCall::Known {
                        call: s.to_string(),
                        evidence: Basis::Addressed,
                    }
                } else if let Some(kept) = self.kept_run(target, s, e.basis, e.t_start) {
                    // a weak reading of the run station does not take its place (CRB2-1 / I1 source): the strong reading stays
                    kept
                } else {
                    AreaCall::Unknown {
                        reason: reason_of(e.basis),
                    }
                }
            }
            None => match (target, addressed, run, caller) {
                // the caller answering the station that addressed him, in this QSO (within the window)
                (Target::Caller, Some(a), _, _) => AreaCall::Known {
                    call: a.to_string(),
                    evidence: Basis::Addressed,
                },
                // the operator's Run: the caller of the card is still the station that called the operator
                (Target::Caller, None, _, Some(c)) if self.mode == Mode::Run => AreaCall::Known {
                    call: c.to_string(),
                    evidence: Basis::Mode,
                },
                // the run station's report keeps its callsign on the card (the mode's basis, not the CQ's evidence)
                (Target::Run, _, Some(r), _) => AreaCall::Known {
                    call: r.to_string(),
                    evidence: Basis::Mode,
                },
                _ => AreaCall::Unknown {
                    reason: if self.run.is_none() && target == Target::Run {
                        Reason::NoCallHeard
                    } else {
                        Reason::SenderNotNamed
                    },
                },
            },
        }
    }

    /// An exchange of a sender: the area takes it (a repeat of the same sender, addressee and role in the window updates it;
    /// another one starts a new one, the old one goes to the list), with the callsign by the strong-evidence rule.
    fn exchange(&mut self, t: f64, mut e: Exchange) {
        // a report with no sender and no callsign in front of it takes the callsign the callsign tracker holds for the station on the
        // card (CRB1-10, as the old card's `to`); the operator's own callsign is no addressee
        if e.sender.is_none() && e.to.is_none() {
            e.to = self.candidate.clone().filter(|c| !self.is_own(c));
        }
        // round 5, item 2b (P3 c, the run station's repeat after the operator's X): in S&P, a report with no sender and a callsign in
        // front, heard right after the operator's own over of this QSO, is the run station's own repeat (`GW1G 5NN 13` after `R 5NN 30`).
        // The operator sends his report once, so it is not his over again; the callsign in front is the sender.
        // round 5, item 2c (P3 c, the operator's bare over `5NN 27` after the run station's report): in S&P a report with no sender and no
        // callsign in front, heard right after the run station's exchange with no `AGN` between, is the operator's own report: his form
        // has no callsign of its own (`5NN zc`, `R 5NN zc`)
        if self.mode == Mode::SnP
            && e.sender.is_none()
            && e.to.is_none()
            && self.last == Some(Target::Run)
            && !self.queried
        {
            e.who = Who::Own;
        }
        let run_repeat = self.mode == Mode::SnP
            && !self.queried
            && self.last_own
            && e.sender.is_none()
            && e.to.as_deref().is_some_and(|x| !self.is_own(x));
        if run_repeat {
            // the callsign in front is the sender itself, not an addressee: it is taken out of `to` (the run station addresses no one here)
            e.sender = e.to.take();
            e.basis = Basis::Named;
            e.who = Who::Run;
        }
        // round 4, item 1: the operator's own over in S&P (his report to the station he works), read before the target
        if self.operator_sends_to_run(&e) {
            e.who = Who::Own;
        }
        if let Some(s) = e.sender.clone().filter(|_| e.who != Who::Own) {
            self.count_read(&s);
        }
        if e.who == Who::Own {
            // the operator's own over is not on the card; the station he sent it to is (S&P: the run station; Run: the caller),
            // and a field after it belongs to no station (CRB1-3)
            self.last = None;
            self.last_own = true;
            self.queried = false;
            if let Some(a) = e.to.clone().filter(|a| !self.is_own(a)) {
                match self.mode {
                    Mode::SnP => {
                        self.begin_if_idle();
                        self.run_call(t, &a, Basis::Operator);
                        if matches!(self.phase, Phase::Empty | Phase::CqHeard) {
                            self.phase = Phase::RunKnown;
                        }
                    }
                    // round 4, item 2: in Listen the operator runs when his own CQ is on the card; his over is then read as in Run
                    Mode::Run | Mode::Listen if self.operator_runs() => {
                        self.addressed = Some((a.clone(), e.t_start));
                        self.caller_call(t, &a, Basis::Operator);
                    }
                    Mode::Run | Mode::Listen => {}
                }
            }
            return;
        }
        // round 4, item 5 (D-5, `swap-tu-keeps-it-then-another-exchange-ends-it`): with the operator's swap on, a `TU` heard and a report
        // that the rule gives to the run station but that is addressed (in front) to another station the card does not hold (`OK1AA 5NN
        // 15`) is that station's exchange: it is read as the caller's, so that it begins the next QSO and ends the swap
        // (only a sender the rule reads from the run station's CQ: a station that signs its own over with `DE` is the run station)
        if self.swapped() && self.close_pending && e.who == Who::Run && e.basis == Basis::RunCq {
            if let Some(x) =
                e.to.clone()
                    .filter(|x| !self.is_own(x) && !self.station_on_card(x))
            {
                e.sender = Some(x);
                e.basis = Basis::Named;
                e.who = Who::Caller;
            }
        }
        // the first exchange after a `TU` starts the next QSO (a `TU` alone does not, the swap holds, D-5); a `TU` heard in the same
        // over closes the QSO of the station that sent it, so another station's exchange in that over starts the next one (CRB1-1)
        // the station the exchange names: its sender, or the callsign in front of an unsigned report (not the operator)
        let named = e
            .sender
            .clone()
            .or_else(|| e.to.clone().filter(|c| !self.is_own(c)));
        let other = named.as_deref().is_some_and(|s| {
            ![self.run.as_ref(), self.caller.as_ref()]
                .into_iter()
                .flatten()
                .filter_map(Exch::known_call)
                .any(|k| same_station(k, s))
        });
        if self.phase == Phase::Closed || (self.close_pending && other) {
            self.start_qso(t, true);
            self.qso_id += 1;
            self.close_pending = false;
        }
        self.begin_if_idle();
        // the run station addresses a station by its callsign: that station is the caller, in this QSO (plan B 2.5); only a
        // strongly known run station does (a weak one is not the one that addresses)
        if e.who == Who::Run && e.basis.is_strong() {
            if let Some(x) = e.to.clone().filter(|x| !self.is_own(x)) {
                self.addressed = Some((x.clone(), e.t_start));
                if self.mode != Mode::Run {
                    self.caller_call(t, &x, Basis::Addressed);
                }
            }
        }
        let target = self.target_of(&e);
        let resolved = self.resolve(target, &e);
        let prior_run_field = self.run.as_ref().and_then(Exch::field);
        // the callsign in front of a report with no sender, while nobody runs, is the caller to come (T38.11, RU-4): it is shown
        // with no exchange until its own report comes; the operator's own callsign is no caller (`? do <OWN>`, CRB1-9). The echo of
        // the run station (round 2 CRB3-12) is no caller: its callsign is `?` in the run area until the field says otherwise
        let echo = self.echoes_run(target, &e);
        let caller_was_none = self.caller.is_none();
        // round 7, item 1 (CRB6-1): decided before the card changes (see `last_unsigned_to_operator`)
        let prior_to_operator = self.last_unsigned_to_operator(e.t_start);
        let mut bare_echo = None;
        let call = if echo {
            bare_echo =
                e.to.clone()
                    .map(|x| (x, resolved.clone(), caller_was_none, prior_to_operator));
            AreaCall::Unknown {
                reason: Reason::NeedsMode,
            }
        } else {
            resolved.clone()
        };
        // round 6, item 3 (P2 c, the ceiling in S&P without a CQ): after the operator's X in this QSO the roles are swapped, and in Słucham
        // nothing says which station runs. The callsign in front is then no sure caller (`?` with its reason, as on the ceiling)
        if !echo
            && self.mode == Mode::Listen
            && target == Target::Run
            && e.sender.is_none()
            && !self.swapped()
        {
            if let Some(c) = e.to.clone().filter(|c| !self.is_own(c)) {
                // round 5, item 3 (I1 in pile-up session 260 and 436 of seed 1): the station the run station's exchange named is no caller to
                // come: the run area holds it (or its exchange), and a caller of the same station would show it in both areas
                let run_is_c = self.run.as_ref().is_some_and(|r| {
                    r.known_call().is_some_and(|k| same_station(k, &c))
                        || r.sender.as_deref().is_some_and(|s| same_station(s, &c))
                });
                if self.caller.is_none() && !run_is_c && !prior_to_operator {
                    self.caller = Some(Exch::station(&c, Basis::Addressed, Who::Caller, e.t_start));
                }
            }
        }
        // the role is the sender's (the old tracker's): a report with no sender has no role, whichever area shows it (T38.11)
        let who = match target {
            _ if e.sender.is_none() => Who::Unknown,
            Target::Run => Who::Run,
            Target::Caller => Who::Caller,
        };
        // an exchange that takes the current place: the one that held it (in the other area) goes to the list
        if let Some(cur) = self.current.filter(|c| *c != target) {
            self.archive_held(cur);
        }
        // a bare report that repeats the caller's, heard in Listen (`target_of`): it continues that exchange, sender and callsign
        // included. In Run and S&P the roles are the mode's, so a bare report is not the caller's repeat there (round 1, measured)
        let bare_caller_repeat = self.mode == Mode::Listen
            && e.sender.is_none()
            && target == Target::Caller
            && self.repeats_caller(&e);
        let slot = match target {
            Target::Run => self.run.take(),
            Target::Caller => self.caller.take(),
        };
        // the addressee: a repeat with an addressee of its own is the same exchange only when it is the same addressee; a bare repeat
        // (no addressee) continues the one it repeats (round 2 CRB3-2, "A, bare, B = two exchanges")
        let repeat = slot.as_ref().filter(|x| {
            x.report.is_some()
                && e.t_start - x.t_last <= EXCHANGE_WINDOW_S
                && (bare_caller_repeat || same_sender(x.sender.as_deref(), e.sender.as_deref()))
                && (e.to.is_none() || x.to == e.to)
                && (bare_caller_repeat || x.who == who)
        });
        // round 11, item 2 (DL1ABD, decision of the session, T38.20 round 10): a caller's exchange whose sender the rule gave as the caller
        // of the QSO, while the words of the over read one letter off that callsign (`OK1XX DE DL1ABD 5NN 15` beside `DL1ABC`). The field is
        // not known yet: it comes after the report, so the merge is undone when it differs from the field the caller had (see `BareUndo`).
        // The same field is the same station with another spelling, and the merge stays (its spelling is kept).
        let split_reading = match (repeat, bare_caller_repeat, target) {
            (Some(old), false, Target::Caller) => e
                .sender
                .as_deref()
                .and_then(|c| self.other_reading(c))
                .filter(|_| old.field().is_some())
                .map(|w| (old.clone(), w)),
            _ => None,
        };
        let undo_repeat = match (repeat, bare_caller_repeat) {
            (Some(_), false) => split_reading.map(|(old, w)| Restore::Repeat {
                prior: Box::new(old),
                fresh: Box::new(Exch {
                    call: AreaCall::Known {
                        call: w.clone(),
                        evidence: Basis::Named,
                    },
                    sender: Some(w),
                    to: e.to.clone(),
                    report: Some(e.report.clone()),
                    votes: Vec::new(),
                    votes2: Vec::new(),
                    who,
                    t_start: e.t_start,
                    t_last: e.t_end,
                    heard_t: e.t_end,
                    archived: false,
                    qso: self.qso_id,
                }),
            }),
            (Some(old), true) => Some(Restore::Repeat {
                prior: Box::new(old.clone()),
                fresh: Box::new(Exch {
                    call: resolved.clone(),
                    sender: e.sender.clone(),
                    to: e.to.clone(),
                    report: Some(e.report.clone()),
                    votes: Vec::new(),
                    votes2: Vec::new(),
                    who,
                    t_start: e.t_start,
                    t_last: e.t_end,
                    heard_t: e.t_end,
                    archived: false,
                    qso: self.qso_id,
                }),
            }),
            _ => None,
        };
        let call = match repeat {
            Some(old) if bare_caller_repeat && old.sender.is_some() => old.call.clone(),
            _ => call,
        };
        // a weak reading that keeps the station does not renew its memory (round 3, item 1): the station's `heard_t` is carried over
        let weak = weak_known(&call);
        let carried = slot.as_ref().map(|x| x.heard_t);
        let next = match repeat {
            Some(old) => {
                // round 9 (secondary cause of round 8): the `archived` mark belongs to the station whose copy went to the list. A repeat
                // that names another station (`DL1ABD 5NN 14` after the copy of `DL1ABC`) is a new exchange and is listed when it leaves
                // (the spelling is compared exactly: a station one letter off is another station here, as in the scene `cra1-*`)
                let other_station = match (old.known_call(), &call) {
                    (Some(a), AreaCall::Known { call: b, .. }) => a != b,
                    _ => false,
                };

                Exch {
                    call,
                    sender: e.sender.clone().or_else(|| old.sender.clone()),
                    to: e.to.clone().or_else(|| old.to.clone()),
                    report: Some(e.report.clone()),
                    votes: old.votes.clone(),
                    votes2: old.votes2.clone(),
                    who: if bare_caller_repeat { old.who } else { who },
                    t_start: old.t_start,
                    t_last: e.t_end,
                    heard_t: if weak { old.heard_t } else { e.t_end },
                    archived: old.archived && !other_station,
                    qso: old.qso,
                }
            }
            None => {
                self.archive(slot);
                Exch {
                    call,
                    sender: e.sender.clone(),
                    to: e.to.clone(),
                    report: Some(e.report.clone()),
                    votes: Vec::new(),
                    votes2: Vec::new(),
                    who,
                    t_start: e.t_start,
                    t_last: e.t_end,
                    heard_t: if weak {
                        carried.unwrap_or(e.t_end)
                    } else {
                        e.t_end
                    },
                    archived: false,
                    qso: self.qso_id,
                }
            }
        };
        self.cq_was = None;
        self.bare_undo = if let Some(restore) = undo_repeat {
            let prior_field = match &restore {
                Restore::Repeat { prior, .. } => prior.field(),
                Restore::Echo { .. } => None,
            };
            Some(BareUndo {
                target: Target::Caller,
                prior_field,
                restore,
            })
        } else {
            bare_echo.map(
                |(addressee, call, caller_was_none, prior_to_operator)| BareUndo {
                    target: Target::Run,
                    prior_field: prior_run_field.clone(),
                    restore: Restore::Echo {
                        call,
                        addressee,
                        t: e.t_start,
                        caller_was_none,
                        prior_to_operator,
                    },
                },
            )
        };
        match target {
            Target::Run => self.run = Some(next),
            Target::Caller => self.caller = Some(next),
        }
        self.last = Some(target);
        self.current = Some(target);
        self.phase = Phase::InExchange;
        self.last_own = false;
        self.queried = false;
    }

    /// The display order of the two areas: the swap exchanges them.
    fn displayed(&self) -> (Option<&Exch>, Option<&Exch>) {
        if self.swapped() {
            (self.caller.as_ref(), self.run.as_ref())
        } else {
            (self.run.as_ref(), self.caller.as_ref())
        }
    }

    /// Whether the card is pinned to the run station's exchange: the
    /// run station is strongly known with an exchange, so that exchange is the current one, not a later caller's. Round 9 (
    /// decision after round 8, point 1): the pin holds in an open QSO too (no `TU` yet), as the old card does (`exchtracker.rs`: the
    /// CQ station's exchange pins the card while the operator is not that station).
    fn pinned(&self) -> bool {
        matches!(self.phase, Phase::InExchange | Phase::Closed)
            && self.run.as_ref().is_some_and(|r| {
                r.report.is_some()
                    && matches!(&r.call, AreaCall::Known { evidence, .. } if evidence.is_strong())
            })
    }

    /// The whole card as the program and the page read it (plan B 2.7).
    pub fn state(&self) -> CardState {
        let (run, caller) = self.displayed();
        let run_v = run.map_or_else(AreaView::empty, Exch::view);
        let caller_v = caller.map_or_else(AreaView::empty, Exch::view);
        CardState {
            mode: self.mode,
            phase: self.phase,
            qso_id: self.qso_id,
            pinned: self.pinned(),
            line: line_of(self.mode, &run_v, &caller_v),
            run: run_v,
            caller: caller_v,
            swap: SwapView {
                swapped: self.swapped(),
                swappable: self.has_exchange(),
            },
            previous: self.list_views(),
        }
    }

    /// The areas in the old card's shape ([`Areas`], the displayed order): what the cards of both editions draw through the bank.
    pub fn areas_old(&self) -> Areas {
        let (run, caller) = self.displayed();
        Areas {
            run: to_area(run),
            caller: to_area(caller),
        }
    }

    /// The exchange now in the old card's shape: the newer of the two areas' exchanges (`None` before the first report).
    pub fn view_old(&self) -> Option<ExchangeView> {
        [self.run.as_ref(), self.caller.as_ref()]
            .into_iter()
            .flatten()
            .filter(|x| x.report.is_some())
            .max_by(|a, b| a.t_last.total_cmp(&b.t_last))
            .and_then(exchange_view)
    }

    /// The newest `n` finished exchanges in the old card's shape, oldest first; an exchange inside a swap of the operator shows the
    /// swap's roles (the old card's list, UX38c-1).
    pub fn previous_old(&self, n: usize) -> Vec<ExchangeView> {
        let skip = self.previous.len().saturating_sub(n);
        self.previous
            .iter()
            .skip(skip)
            .filter_map(|x| {
                let mut v = exchange_view(x)?;
                if let Some((call, evidence)) = self.swap_run(x.qso, x.t_start) {
                    v.call = Some(call);
                    v.role = Role::Run;
                    v.call_is_sender = true;
                    v.evidence = evidence_of(evidence);
                }
                Some(v)
            })
            .collect()
    }

    /// The swap state in the old card's shape (`swappable`: an exchange is on the card).
    pub fn swap_state_old(&self) -> SwapState {
        SwapState {
            swapped: self.swapped(),
            swappable: self.has_exchange(),
        }
    }

    /// The areas as the invariant checks read them (the same type as the old card's look, [`CardLook`]): the main card, the
    /// displayed order, the QSO number as the starts, and the swap.
    pub fn areas_view(&self) -> CardLook {
        let (run, caller) = self.displayed();
        CardLook {
            label: "main".to_string(),
            areas: Areas {
                run: to_area(run),
                caller: to_area(caller),
            },
            starts: self.qso_id,
            swapped: self.swapped(),
        }
    }
}

/// Whether the area's callsign is a weak reading of its station (a station kept under a weak reading, [`QsoFsm::kept_run`]): it does not
/// renew the station's memory (round 3, item 1).
fn weak_known(c: &AreaCall) -> bool {
    matches!(c, AreaCall::Known { evidence, .. } if !evidence.is_strong())
}

/// The basis of a station's call (the evidence it had on the card); `None` for a station that is not known.
fn basis_of(c: &AreaCall) -> Basis {
    match c {
        AreaCall::Known { evidence, .. } => *evidence,
        _ => Basis::None,
    }
}

/// The exchange of a station in the old card's shape ([`ExchangeView`]); `None` without a report.
fn exchange_view(x: &Exch) -> Option<ExchangeView> {
    let report = x.report.as_ref()?;
    Some(ExchangeView {
        call: x.known_call().map(str::to_string),
        report: Some(report.clone()),
        field: x.field(),
        field_seen: x.field_seen(),
        // the frozen automaton does not count transmissions
        field_again: x.field_seen() > 1,
        field_alts: x.field_alts(),
        field2: x.field2(),
        field2_seen: most_heard(&x.votes2).map_or(0, |v| v.1),
        field2_alts: alt_readings(&x.votes2),
        t_last: x.t_last,
        t_start: x.t_start,
        t_first: x.t_start,
        call_is_sender: x.known_call().is_some(),
        role: role_of(x.who),
        evidence: evidence_of_call(&x.call),
        lead: x.to.clone(),
        ..Default::default()
    })
}

/// An area in the old card's shape: the callsign (`?` when unknown), the addressee and the newest exchange.
fn to_area(x: Option<&Exch>) -> Area {
    let Some(x) = x else {
        return Area::default();
    };
    let call = match &x.call {
        AreaCall::Known { call, .. } => Some(call.clone()),
        AreaCall::Unknown { .. } => Some("?".to_string()),
        AreaCall::Empty => None,
    };
    Area {
        call,
        to: x.to.clone(),
        exchange: exchange_view(x),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    fn fsm(mode: Mode) -> QsoFsm {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(mode);
        f
    }

    /// Feeds `text` on `ch` as characters of 0.1 s each from `t` (the runner's stamping of a row without `wpm`).
    fn say(f: &mut QsoFsm, ch: u32, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(ch, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    fn exch(sender: Option<&str>, basis: Basis, who: Who, report: &str, t: f64) -> Event {
        Event::Exchange(Exchange {
            sender: sender.map(str::to_string),
            basis,
            who,
            to: None,
            report: report.to_string(),
            t_start: t,
            t_end: t + 0.3,
        })
    }

    fn known(c: &str, b: Basis) -> AreaCall {
        AreaCall::Known {
            call: c.to_string(),
            evidence: b,
        }
    }

    #[test]
    fn an_empty_card_has_no_areas_and_no_phase() {
        let f = QsoFsm::new(ExchangeFormat::RstZone, "");
        let s = f.state();
        assert_eq!(s.phase, Phase::Empty);
        assert_eq!(s.run.call, AreaCall::Empty);
        assert_eq!(s.caller.call, AreaCall::Empty);
        assert!(s.previous.is_empty());
        assert_eq!(f.own_call(), None);
    }

    #[test]
    fn a_cq_heard_then_the_run_station_named() {
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, Event::Cq { call: None });
        assert_eq!(f.phase(), Phase::CqHeard);
        assert_eq!(f.qso_id(), 1);
        f.apply(
            1.5,
            Event::RunCall {
                call: "DL1ABC".into(),
                basis: Basis::RunCq,
            },
        );
        assert_eq!(f.phase(), Phase::RunKnown);
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::RunCq));
    }

    #[test]
    fn a_report_moves_the_qso_to_in_exchange_and_a_tu_closes_it() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 3.0),
        );
        assert_eq!(f.phase(), Phase::InExchange);
        f.apply(5.0, Event::Close);
        assert_eq!(f.phase(), Phase::Closed);
        // the record stays on the card until the next QSO is transmitted
        assert_eq!(f.state().run.report.as_deref(), Some("5NN"));
    }

    #[test]
    fn the_first_transmission_of_the_next_qso_moves_the_closed_record_to_previous() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(5.0, Event::Close);
        f.apply(
            9.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 9.0),
        );
        let s = f.state();
        assert_eq!(s.phase, Phase::InExchange);
        assert_eq!(s.caller.call, known("OK1ABC", Basis::Named));
        assert_eq!(s.previous.len(), 1);
        assert_eq!(s.previous[0].call, known("S52AB", Basis::Named));
    }

    #[test]
    fn a_cq_starts_a_new_qso_and_clears_the_caller() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(
            5.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        let s = f.state();
        assert_eq!(s.qso_id, 2);
        assert_eq!(s.caller.call, AreaCall::Empty);
        assert_eq!(s.previous.len(), 1);
    }

    #[test]
    fn a_callsign_only_transmission_is_a_call_only_event_and_closed_qso_starts_with_it() {
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, Event::Cq { call: None });
        f.apply(2.0, Event::Close);
        assert_eq!(
            f.phase(),
            Phase::CqHeard,
            "a close without an exchange changes nothing"
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(4.0, Event::Close);
        assert_eq!(f.phase(), Phase::Closed);
        f.apply(
            5.0,
            Event::CallOnly {
                calls: vec!["OK1ABC".into()],
            },
        );
        assert_eq!(f.phase(), Phase::Empty);
        assert_eq!(f.state().previous.len(), 1);
    }

    #[test]
    fn strong_evidence_names_the_station_and_weak_evidence_gives_a_question_mark() {
        for strong in [Basis::Named, Basis::RunCq, Basis::RunTu] {
            let mut f = fsm(Mode::Listen);
            f.apply(1.0, exch(Some("DL1ABC"), strong, Who::Run, "5NN", 1.0));
            assert_eq!(f.state().run.call, known("DL1ABC", strong), "{strong:?}");
        }
        for weak in [Basis::Doubled, Basis::AddresseeOnce, Basis::RunAgn] {
            let mut f = fsm(Mode::Listen);
            f.apply(1.0, exch(Some("S52AB"), weak, Who::Caller, "5NN", 1.0));
            assert_eq!(
                f.state().caller.call,
                AreaCall::Unknown {
                    reason: Reason::WeakEvidence { basis: weak }
                },
                "{weak:?}"
            );
        }
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunStale, Who::Run, "5NN", 1.0),
        );
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::StaleRun
            }
        );
    }

    #[test]
    fn a_report_with_no_sender_is_a_question_mark_with_the_reason() {
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, exch(None, Basis::None, Who::Unknown, "5NN", 1.0));
        // nobody is known to run: the report is the run station's `?` (T38.11, RU-4), with the reason that no callsign was heard
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::NoCallHeard
            }
        );
        assert_eq!(f.state().caller.call, AreaCall::Empty);
    }

    #[test]
    fn a_run_station_addressing_a_caller_makes_it_known_in_this_qso() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        let ex = Exchange {
            sender: Some("DL1ABC".into()),
            basis: Basis::RunCq,
            who: Who::Run,
            to: Some("S52AB".into()),
            report: "5NN".into(),
            t_start: 3.0,
            t_end: 3.3,
        };
        f.apply(3.0, Event::Exchange(ex));
        assert_eq!(f.state().caller.call, known("S52AB", Basis::Addressed));
        // the caller's report without a name is his, in this QSO
        f.apply(6.0, exch(None, Basis::None, Who::Unknown, "5NN", 6.0));
        assert_eq!(f.state().caller.call, known("S52AB", Basis::Addressed));
    }

    #[test]
    fn the_operator_run_mode_shows_his_own_callsign_and_every_other_station_is_a_caller() {
        let mut f = fsm(Mode::Run);
        assert_eq!(f.state().run.call, known("SP9XYZ", Basis::Operator));
        f.apply(
            2.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 2.0),
        );
        assert_eq!(f.state().caller.call, known("S52AB", Basis::Named));
        assert_eq!(f.state().run.call, known("SP9XYZ", Basis::Operator));
    }

    #[test]
    fn the_operator_s_own_call_to_a_station_makes_it_the_run_station_in_snp() {
        let mut f = fsm(Mode::SnP);
        let own = Exchange {
            sender: Some("SP9XYZ".into()),
            basis: Basis::Named,
            who: Who::Own,
            to: Some("DL1ABC".into()),
            report: "5NN".into(),
            t_start: 2.0,
            t_end: 2.3,
        };
        f.apply(2.0, Event::Exchange(own));
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::Operator));
        assert_eq!(f.state().caller.call, AreaCall::Empty);
    }

    #[test]
    fn a_retune_leaves_the_card_empty() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(4.0, Event::Close);
        f.apply(
            6.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 6.0),
        );
        f.tick(8.0);
        f.retune();
        let s = f.state();
        assert_eq!(s.phase, Phase::Empty);
        assert_eq!(s.run.call, AreaCall::Empty);
        assert_eq!(s.caller.call, AreaCall::Empty);
        // round 11, item 1b: the exchange the caller area held at the retune goes to the list too, as a change of mode does (`start_qso`)
        // and as the old card lists it; the finished one was listed before
        assert_eq!(
            s.previous.len(),
            2,
            "the finished exchange and the one the area held stay in the list"
        );
        assert_eq!(s.previous[0].call, known("S52AB", Basis::Named));
        assert_eq!(s.previous[1].call, known("OK1ABC", Basis::Named));
        assert!(!s.swap.swappable);
    }

    #[test]
    fn a_swap_holds_until_the_next_qso_is_transmitted_and_a_tu_does_not_end_it() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(4.0, Event::Swap);
        let s = f.state();
        assert!(s.swap.swapped);
        assert_eq!(
            s.run.call,
            known("S52AB", Basis::Named),
            "swapped: the caller's area is first"
        );
        assert_eq!(s.caller.call, known("DL1ABC", Basis::RunCq));
        f.apply(5.0, Event::Close);
        assert!(f.state().swap.swapped, "a TU does not end the swap");
        f.apply(
            7.0,
            Event::Cq {
                call: Some("OK1ABC".into()),
            },
        );
        assert!(!f.state().swap.swapped, "the next CQ ends it");
    }

    #[test]
    fn a_swap_does_nothing_without_an_exchange() {
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, Event::Swap);
        assert!(!f.state().swap.swapped);
        assert!(!f.state().swap.swappable);
    }

    #[test]
    fn a_change_of_mode_ends_the_qso_on_the_card() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.set_mode(Mode::SnP);
        let s = f.state();
        assert_eq!(s.mode, Mode::SnP);
        assert_eq!(s.phase, Phase::Empty);
        assert_eq!(s.caller.call, AreaCall::Empty);
        assert_eq!(s.previous.len(), 1);
    }

    #[test]
    fn the_word_feed_reads_a_cq_a_station_and_its_report_and_field() {
        let mut f = fsm(Mode::Listen);
        say(&mut f, 0, 1.0, "CQ TEST DL1ABC TEST ");
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::RunCq));
        // the run station sends the report to S52AB: the report is the run station's, S52AB is the station it addressed
        say(&mut f, 0, 8.0, "S52AB 5NN 14 ");
        let s = f.state();
        assert_eq!(s.run.report.as_deref(), Some("5NN"));
        assert_eq!(s.run.field.as_deref(), Some("14"));
        assert_eq!(s.caller.call, known("S52AB", Basis::Addressed));
        assert_eq!(s.caller.report, None);
    }

    #[test]
    fn the_word_feed_is_deterministic() {
        let run = || {
            let mut f = fsm(Mode::Listen);
            say(&mut f, 0, 1.0, "CQ TEST DL1ABC TEST ");
            say(&mut f, 0, 6.0, "OK1ABC 5NN 14 ");
            say(&mut f, 0, 12.0, "TU 5NN 15 ");
            f.state()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn the_invariant_view_has_the_displayed_order_and_the_qso_number() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        f.apply(4.0, Event::Swap);
        let look = f.areas_view();
        assert!(look.swapped);
        assert_eq!(look.starts, 1);
        assert_eq!(look.areas.run.call.as_deref(), Some("S52AB"));
        assert_eq!(look.areas.caller.call.as_deref(), Some("DL1ABC"));
        let ex = look
            .areas
            .run
            .exchange
            .expect("the caller's exchange is shown first");
        assert_eq!(ex.report.as_deref(), Some("5NN"));
        assert_eq!(ex.role, Role::Caller);
        assert_eq!(ex.evidence, Evidence::Named);
    }

    #[test]
    fn the_card_serializes_to_the_shape_of_the_card_state() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        let json = serde_json::to_value(f.state()).unwrap();
        assert_eq!(json["phase"], "run_known");
        assert_eq!(json["mode"], "listen");
        assert_eq!(json["run"]["call"]["state"], "known");
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t`, 0.1 s per character, and lets the overs end (the runner's stamping).
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    fn run_mode(own: &str) -> QsoFsm {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, own);
        f.set_mode(Mode::Run);
        f
    }

    #[test]
    fn run_mode_the_operator_s_own_call_with_a_report_is_the_callers_exchange() {
        // Run: `<OWN> 5NN 15` is the report of the caller who answers the operator (T38.11 (a), lifted in Run)
        let mut f = run_mode("SP9XYZ");
        say(&mut f, 1.0, "SP9XYZ 5NN 15 ");
        let s = f.state();
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "SP9XYZ".into(),
                evidence: Basis::Operator
            }
        );
        assert_eq!(s.caller.report.as_deref(), Some("5NN"));
        assert_eq!(s.caller.field.as_deref(), Some("15"));
    }

    #[test]
    fn run_mode_the_operator_s_own_free_cq_is_recognised() {
        // Run: the operator's own CQ (`CQ TEST <OWN> TEST`) keeps the operator as the run station
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Run);
        say(&mut f, 1.0, "CQ TEST SP9XYZ TEST ");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "SP9XYZ".into(),
                evidence: Basis::Operator
            }
        );
        assert_eq!(f.phase(), Phase::RunKnown);
    }

    #[test]
    fn snp_the_callsign_before_de_is_the_addressee_and_the_sender_answers_the_operator() {
        // round 3, item 4: `DM8H DE AK6PUN 5NN 29` is the run station's answer to the operator's call (S&P): the sender rule keeps no
        // addressee for the `DE` form, so the card reads the callsign before `DE` (the addressee), and the station is the run station
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "DM8H");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "DM8H DE AK6PUN 5NN 29 ");
        f.tick(10.0);
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "AK6PUN".into(),
                evidence: Basis::Named
            }
        );
    }

    #[test]
    fn snp_the_operators_own_call_alone_begins_a_new_qso_and_forgets_the_run_station() {
        // round 3, item 4: the operator's own callsign alone is his call in S&P; a new QSO begins, and the run station of the last one is
        // not the station of this one (the old run station was shown for the next station's bare report: a confident error)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "DM8H");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "DM8H DE AK6PUN 5NN 29 ");
        say(&mut f, 6.0, "TU AK6PUN ");
        f.tick(10.0);
        let before = f.qso_starts();
        say(&mut f, 20.0, "DM8H ");
        f.tick(30.0);
        assert_eq!(
            f.qso_starts(),
            before + 1,
            "the operator's call began a QSO"
        );
        assert_eq!(
            f.state().run.call,
            AreaCall::Empty,
            "no run station is known in it yet"
        );
    }

    #[test]
    fn snp_a_tu_with_the_operators_call_is_not_a_new_qso() {
        // the run station's close `TU <OWN>` (the same over) does not begin a QSO of the operator's (the test below)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "CQ TEST DL1ABC TEST ");
        let before = f.qso_starts();
        say(&mut f, 8.0, "TU SP9XYZ ");
        f.tick(20.0);
        assert_eq!(f.qso_starts(), before);
    }

    #[test]
    fn snp_a_tu_with_the_operator_s_call_does_not_make_the_operator_the_run_station() {
        // S&P: the card follows the CQ station; `TU <OWN>` is not the operator's run (I1 in (d))
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "CQ TEST DL1ABC TEST ");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            }
        );
        say(&mut f, 8.0, "TU SP9XYZ ");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            }
        );
    }

    #[test]
    fn listen_a_report_to_the_operator_is_a_question_mark_with_the_addressee() {
        // Listen (T38.11): `? do <OWN>`, the sender is not known and the report is to the operator
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "SP9XYZ 5NN 14 ");
        // the run area shows the `?` and the operator as the addressee; the caller area stays empty (CRB1-9: no caller to come)
        let s = f.state();
        assert_eq!(
            s.run.call,
            AreaCall::Unknown {
                reason: Reason::NoCallHeard
            }
        );
        assert_eq!(s.run.to.as_deref(), Some("SP9XYZ"));
        assert_eq!(s.run.report.as_deref(), Some("5NN"));
        assert_eq!(s.caller.call, AreaCall::Empty);
    }

    #[test]
    fn a_tu_then_another_station_in_its_over_starts_the_next_qso_and_ends_the_swap() {
        // CRB1-1, D-5: the TU closes the QSO of the station that sent it; another station's exchange in that over is the next QSO,
        // and the swap of the QSO before ends with it; the station of the TU's own QSO does not start one
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ DL1ABC ");
        say(&mut f, 3.0, "DL1ABC 5NN 14 ");
        f.apply(5.0, Event::Swap);
        assert!(f.state().swap.swapped);
        let qso = f.qso_id();
        // the run station's own TU over (its report in the same over) stays in its QSO
        say(&mut f, 7.0, "OK1AA DE DL1ABC TU 5NN 15 ");
        assert_eq!(f.qso_id(), qso, "the run station's TU keeps its QSO");
        assert!(f.state().swap.swapped);
        // another station in the over of a TU: the next QSO, the swap is off
        say(&mut f, 12.0, "TU ");
        say(&mut f, 13.0, "OK2XYZ DE OK1AA 5NN 15 ");
        assert_eq!(f.qso_id(), qso + 1);
        assert!(!f.state().swap.swapped);
    }

    #[test]
    fn the_helpers_of_the_old_card_read_the_same_stations() {
        // CRB1-12: role_of, zone_sign_is_strong, field_alts, flush_channel and Default
        let d = QsoFsm::default();
        assert_eq!(d.mode(), Mode::Listen);
        assert_eq!(d.phase(), Phase::Empty);
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ DL1ABC ");
        say(&mut f, 3.0, "OK1AA DE DL1ABC 5NN 15 ");
        assert_eq!(f.role_of("SP9XYZ", 4.0), Who::Own);
        assert_eq!(f.role_of("DL1ABC", 4.0), Who::Run);
        assert_eq!(f.role_of("OK1AA", 4.0), Who::Unknown);
        // the exchange of DL1ABC is named by its own `DE`: strong; OK1AA is no sender of the card
        assert!(f.zone_sign_is_strong("DL1ABC", 3.0, 4.0));
        assert!(!f.zone_sign_is_strong("OK1AA", 3.0, 4.0));
        f.flush_channel(0);
        assert_eq!(
            f.phase(),
            Phase::InExchange,
            "a flushed channel keeps the card"
        );
    }

    #[test]
    fn the_other_readings_of_a_field_are_the_ones_heard_less_often() {
        let mut x = Exch::station("DL1ABC", Basis::Named, Who::Run, 1.0);
        x.report = Some("5NN".into());
        x.vote("15", 2.0);
        x.vote("15", 3.0);
        x.vote("14", 4.0);
        x.vote("16", 5.0);
        x.vote("17", 6.0);
        assert_eq!(x.field().as_deref(), Some("15"));
        // the shown one is the most heard; of the others the newer reading of an equal count comes first (as the old card)
        assert_eq!(x.field_alts(), ["17", "16"]);
    }

    #[test]
    fn listen_after_the_operators_own_cq_the_station_he_answers_is_the_caller() {
        // round 4, item 2 (P3, the `j` situation): after his own CQ the operator runs, so his over `YV1ISL 5NN 39` is read as in Run:
        // the station he answers is the caller, and its `R 5NN 12` is that caller's report.
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ TEST SP9XYZ TEST ");
        say(&mut f, 9.0, "YV1ISL 5NN 39 ");
        say(&mut f, 17.0, "R 5NN 12 ");
        let s = f.state();
        assert_eq!(
            s.caller.call,
            AreaCall::Known {
                call: "YV1ISL".into(),
                evidence: Basis::Addressed
            }
        );
        assert_eq!(s.caller.field.as_deref(), Some("12"));
    }

    #[test]
    fn a_reading_one_letter_off_the_run_station_keeps_its_spelling_until_it_is_confirmed() {
        // round 4, item 3 (P5 M3b): a strong reading `DL1ABX` of the run station `DL1ABC` does not change the spelling on the card; it does
        // once it was heard the margin's times more often in the QSO (the old card's rule, CRA-5)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ DL1ABC ");
        say(&mut f, 3.0, "OK1AA DE DL1ABX 5NN 14 ");
        assert!(
            matches!(&f.state().run.call, AreaCall::Known { call, .. } if call == "DL1ABC"),
            "one reading does not change the spelling"
        );
        say(&mut f, 8.0, "OK1AA DE DL1ABX 5NN 14 ");
        say(&mut f, 13.0, "OK1AA DE DL1ABX 5NN 14 ");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "DL1ABX".into(),
                evidence: Basis::Named
            },
            "two more readings confirm the spelling"
        );
    }

    #[test]
    fn a_cq_naming_the_run_station_one_letter_off_keeps_the_card() {
        // round 4, item 3: `Event::Cq` does not clear the run station when the CQ names it one letter off; the QSO still begins
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ DL1ABC ");
        let n = f.qso_id();
        say(&mut f, 9.0, "CQ DL1ABX ");
        assert_eq!(f.qso_id(), n + 1, "a CQ begins a QSO");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            }
        );
    }

    #[test]
    fn snp_the_operators_over_to_the_run_station_that_answered_him_runs_the_station_it_names() {
        // round 4, item 1 (a): the run station's report to the operator (`SP9XYZ DE DL1ABC 5NN 15`) is in the exchange window; the
        // operator's next over, `OK1AA 5NN 14` with no sender, is his over to OK1AA, so OK1AA runs (his call, Operator). Without the
        // run station's report to him, the same words are no over of his.
        let over = |to: &str, t: f64| {
            Event::Exchange(Exchange {
                sender: None,
                basis: Basis::None,
                who: Who::Unknown,
                to: Some(to.into()),
                report: "5NN".into(),
                t_start: t,
                t_end: t + 0.2,
            })
        };
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "CQ TEST DL1ABC TEST ");
        f.apply(
            3.0,
            Event::Exchange(Exchange {
                sender: Some("DL1ABC".into()),
                basis: Basis::Named,
                who: Who::Run,
                to: Some("SP9XYZ".into()),
                report: "5NN".into(),
                t_start: 3.0,
                t_end: 3.2,
            }),
        );
        f.apply(5.0, over("OK1AA", 5.0));
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "OK1AA".into(),
                evidence: Basis::Operator
            }
        );
        let mut g = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        g.set_mode(Mode::SnP);
        say(&mut g, 1.0, "CQ TEST DL1ABC TEST ");
        g.apply(5.0, over("OK1AA", 5.0));
        assert_eq!(
            g.state().run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            },
            "no run station's report to the operator: not his over"
        );
    }

    #[test]
    fn snp_the_operators_own_call_alone_begins_a_qso_only_with_an_exchange_on_the_card() {
        // round 4, item 6: after a CQ (no exchange yet) the operator's own call alone is not a new QSO
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "CQ TEST DL1ABC TEST ");
        let before = f.qso_starts();
        say(&mut f, 8.0, "SP9XYZ ");
        assert_eq!(f.qso_starts(), before, "a CQ with no exchange: no new QSO");
    }

    #[test]
    fn after_the_qso_closed_the_card_is_pinned_to_the_run_station_and_the_caller_is_listed() {
        // round 4, decision 2 (P8 list): after the QSO closed, the run station's exchange is the current one when the station is
        // strongly known; the caller's exchange goes to the list (the old card's `pinned`)
        let ex = |sender: &str, basis: Basis, who: Who, t: f64| {
            Event::Exchange(Exchange {
                sender: Some(sender.into()),
                basis,
                who,
                to: None,
                report: "5NN".into(),
                t_start: t,
                t_end: t + 0.2,
            })
        };
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(3.0, ex("DL1ABC", Basis::RunCq, Who::Run, 3.0));
        f.apply(6.0, ex("OK1AA", Basis::Named, Who::Caller, 6.0));
        // round 9: the pin holds in the open QSO too, as the old card does
        assert!(f.state().pinned, "the pin holds in an open QSO");
        f.apply(9.0, Event::Close);
        let s = f.state();
        assert!(s.pinned);
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            }
        );
        assert!(
            matches!(s.previous.last(), Some(v) if matches!(&v.call, AreaCall::Known { call, .. } if call == "OK1AA")),
            "the caller's exchange is the list's newest entry"
        );
    }

    #[test]
    fn a_field_said_twice_at_once_is_heard_twice() {
        // round 4, item 5 (`15 15` in one exchange): the field counts twice, the bare report keeps one
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ DL1ABC ");
        say(&mut f, 3.0, "S52AB 5NN 15 15 ");
        let s = f.state();
        let area = [&s.run, &s.caller]
            .into_iter()
            .find(|a| a.report.is_some())
            .expect("the exchange is on a card area");
        assert_eq!(area.field.as_deref(), Some("15"));
        assert_eq!(area.field_seen, 2);
    }

    #[test]
    fn listen_a_named_sender_after_de_is_a_question_mark_with_the_mode_reason() {
        // round 5, the decision of 2026-12-04 (after round 4): `X DE Y 5NN` with no known run station is `?`
        // with `NeedsMode` in Słucham (the callsign in front of `DE` does not make Y the caller); in S&P the operator's mode decides it
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "W1AW DE DL1XYZ 5NN 14 ");
        assert_eq!(
            f.state().caller.call,
            AreaCall::Unknown {
                reason: Reason::NeedsMode
            }
        );
        let mut snp = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        snp.set_mode(Mode::SnP);
        say(&mut snp, 1.0, "W1AW DE DL1XYZ 5NN 14 ");
        assert_eq!(
            snp.state().caller.call,
            AreaCall::Known {
                call: "DL1XYZ".into(),
                evidence: Basis::Named
            }
        );
    }

    #[test]
    fn listen_an_own_cq_is_read_from_the_text_as_the_run_station() {
        // Listen: the text decides (strong evidence of a CQ); the operator's own CQ names him as the run station
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        say(&mut f, 1.0, "CQ TEST SP9XYZ TEST ");
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "SP9XYZ".into(),
                evidence: Basis::RunCq
            }
        );
    }

    #[test]
    fn a_new_mode_keeps_the_mode_and_the_qso_number() {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        let n = f.qso_id();
        f.set_mode(Mode::SnP);
        assert_eq!(f.qso_id(), n, "the same mode changes nothing");
        assert_eq!(f.mode(), Mode::SnP);
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t` with no pause after it (the words are one over unless the stamps say otherwise).
    fn push_text(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
    }

    fn known(c: &str, b: Basis) -> AreaCall {
        AreaCall::Known {
            call: c.to_string(),
            evidence: b,
        }
    }

    fn exch(sender: Option<&str>, basis: Basis, who: Who, report: &str, t: f64) -> Event {
        Event::Exchange(Exchange {
            sender: sender.map(str::to_string),
            basis,
            who,
            to: None,
            report: report.to_string(),
            t_start: t,
            t_end: t + 0.3,
        })
    }

    #[test]
    fn a_report_in_the_over_of_a_tu_belongs_to_the_qso_the_tu_closes() {
        // CRB1-1: `TU 5NN 15` in one over: the report is the caller's answer, and the TU closes the QSO after it
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        push_text(&mut f, 1.0, "CQ TEST DL1ABC TEST ");
        f.tick(6.0);
        push_text(&mut f, 6.0, "S52AB ");
        f.tick(9.0);
        push_text(&mut f, 9.0, "S52AB 5NN 14 TU 5NN 15 ");
        f.tick(20.0);
        let s = f.state();
        // the caller is the station the run station addressed (the report is its answer in the same over)
        assert_eq!(s.caller.call, known("S52AB", Basis::Addressed), "{s:?}");
        assert_eq!(s.caller.field.as_deref(), Some("15"));
        assert_eq!(s.phase, Phase::Closed);
    }

    #[test]
    fn a_field_of_the_operators_own_over_is_not_the_stations_field() {
        // CRB1-3: after the operator's own report the next bare word is not a field of the run station
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            2.0,
            Event::Exchange(Exchange {
                sender: Some("SP9XYZ".into()),
                basis: Basis::Named,
                who: Who::Own,
                to: None,
                report: "5NN".into(),
                t_start: 2.0,
                t_end: 2.3,
            }),
        );
        assert_eq!(f.last, None);
        assert!(!f.awaiting_field);
    }

    #[test]
    fn in_run_a_station_that_sent_only_its_callsign_is_the_caller_by_the_mode() {
        // CRB1-2: the Run card: a single callsign in an over is the caller (basis Mode, not text evidence)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Run);
        f.apply(
            1.0,
            Event::CallOnly {
                calls: vec!["OK1ABC".into()],
            },
        );
        assert_eq!(f.state().caller.call, known("OK1ABC", Basis::Mode));
    }

    #[test]
    fn in_run_a_retune_gives_the_operator_back_the_run_station() {
        // CRB1-2: after a retune the run station of the Run card is the operator's own callsign again
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Run);
        f.tick(3.0);
        f.retune();
        assert_eq!(f.state().run.call, known("SP9XYZ", Basis::Operator));
        assert_eq!(f.phase(), Phase::RunKnown);
    }

    #[test]
    fn a_caller_addressed_by_the_run_station_is_known_only_within_the_window() {
        // CRB1-4: the addressee is kept for the exchange window; a later report without a sender is `?`
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            2.0,
            Event::Exchange(Exchange {
                sender: Some("DL1ABC".into()),
                basis: Basis::RunCq,
                who: Who::Run,
                to: Some("S52AB".into()),
                report: "5NN".into(),
                t_start: 2.0,
                t_end: 2.3,
            }),
        );
        f.apply(100.0, exch(None, Basis::None, Who::Unknown, "5NN", 100.0));
        assert_eq!(
            f.state().caller.call,
            AreaCall::Unknown {
                reason: Reason::SenderNotNamed
            }
        );
    }

    #[test]
    fn a_swap_is_listed_with_the_exchanges_finished_inside_it_and_taking_it_back_undoes_it() {
        // CRB1-11c, UX38c-1: the swap is an attribute of its QSO; the exchanges that started inside it are listed with the swap's
        // run station; a second swap takes the listing back
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            2.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 2.0),
        );
        f.apply(3.0, Event::Swap);
        assert!(f.state().swap.swapped);
        // OK1ABC starts inside the swap and is finished by the next caller; S52AB started before it and is listed as heard
        f.apply(
            4.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 4.0),
        );
        f.apply(
            6.0,
            exch(Some("EA3XYZ"), Basis::Named, Who::Caller, "5NN", 6.0),
        );
        let listed = f.previous(10);
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0].who, Who::Caller);
        assert_eq!(
            listed[1].call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::RunCq
            }
        );
        assert_eq!(listed[1].who, Who::Run);
        f.apply(7.0, Event::Swap);
        assert!(!f.state().swap.swapped);
        let back = f.previous(10);
        assert_eq!(back[1].who, Who::Caller, "{back:?}");
        assert_eq!(
            back[1].call,
            AreaCall::Known {
                call: "OK1ABC".into(),
                evidence: Basis::Named
            }
        );
    }

    #[test]
    fn a_card_with_a_cq_and_no_callsign_shows_a_question_mark_with_the_reason() {
        // CRB1-11b: `CqHeard` without a callsign shows `?` (NoCallHeard)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.apply(1.0, Event::Cq { call: None });
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::NoCallHeard
            }
        );
        assert_eq!(f.phase(), Phase::CqHeard);
    }

    #[test]
    fn a_held_exchange_is_listed_once_when_it_leaves_its_area() {
        // CRB1-7: the run station's report becomes a list entry when the caller takes the card; it is not listed again later
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        f.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 3.0),
        );
        f.apply(
            4.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 4.0),
        );
        f.apply(
            6.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 6.0),
        );
        f.apply(
            8.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 8.0),
        );
        // round 9 (the pin in an open QSO): the run station's exchange is on the card (pinned), so its copy is not listed; the list
        // holds the caller S52AB (archived when OK1ABC took the area) and the newest caller OK1ABC, once each
        let state = f.state();
        assert!(state.pinned);
        let listed: Vec<_> = state.previous.iter().map(|a| a.call.clone()).collect();
        assert_eq!(
            listed,
            vec![known("S52AB", Basis::Named), known("OK1ABC", Basis::Named)]
        );
    }

    #[test]
    fn a_caller_is_gone_thirty_seconds_after_its_last_word() {
        // CRB1-11d: the caller's area expires (30 s), and the exchange goes to the list
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        f.tick(20.0);
        assert!(f.state().caller.report.is_some());
        f.tick(40.0);
        assert_eq!(f.state().caller.call, AreaCall::Empty);
        assert_eq!(f.state().previous.len(), 1);
    }

    #[test]
    fn closing_a_channel_reads_its_last_word() {
        // the last word of a channel (no pause after it) is read when the channel closes
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        push_text(&mut f, 1.0, "CQ TEST DL1ABC");
        f.end_channel(0);
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::RunCq));
    }

    #[test]
    fn a_new_format_keeps_the_callsign_and_the_mode() {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        f.set_format(ExchangeFormat::RstSerial);
        assert_eq!(f.own_call(), Some("SP9XYZ"));
        assert_eq!(f.mode(), Mode::SnP);
        assert_eq!(f.fresh().mode(), Mode::SnP);
    }

    fn fsm(mode: Mode) -> QsoFsm {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(mode);
        f
    }

    /// An exchange with an addressee and no sender (`<to> 5NN`, the report of the run station to the caller).
    fn to_exch(to: Option<&str>, report: &str, t: f64) -> Event {
        Event::Exchange(Exchange {
            sender: None,
            basis: Basis::None,
            who: Who::Unknown,
            to: to.map(str::to_string),
            report: report.to_string(),
            t_start: t,
            t_end: t + 0.3,
        })
    }

    #[test]
    fn a_weak_reading_of_the_strong_run_station_does_not_take_its_place() {
        // the run station is known by its CQ (strong), a later repeat after `AGN` keeps the strong one (plan B3, round 1; round 2 CRB3-1:
        // a stale reading is not in this loop, see `a_run_station_remembered_too_long_is_not_kept`)
        {
            let weak = Basis::RunAgn;
            let mut f = fsm(Mode::Listen);
            f.apply(
                1.0,
                exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
            );
            f.apply(3.0, exch(Some("DL1ABC"), weak, Who::Run, "5NN", 3.0));
            // round 3, item 1: the station stays with the spelling of the run station, shown with the reading's basis
            assert_eq!(f.state().run.call, known("DL1ABC", weak), "{weak:?}");
        }
    }

    #[test]
    fn a_weak_reading_of_another_station_still_gives_a_question_mark() {
        let mut f = fsm(Mode::SnP);
        f.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
        );
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::RunAgn, Who::Run, "5NN", 3.0),
        );
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::WeakEvidence {
                    basis: Basis::RunAgn
                }
            }
        );
    }

    #[test]
    fn a_named_sender_with_no_known_run_station_is_a_question_mark_in_listen_only() {
        // the role of a named sender depends on the mode while nobody is known to run
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        assert_eq!(
            f.state().caller.call,
            AreaCall::Unknown {
                reason: Reason::NeedsMode
            }
        );
        let mut run = fsm(Mode::Run);
        run.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        assert_eq!(run.state().caller.call, known("S52AB", Basis::Named));
    }

    #[test]
    fn a_bare_repeat_after_an_addressed_report_is_the_same_exchange() {
        // `JH0CO 5NN` then `5NN` with no addressee is the repeat of it (CRB2-2): the exchange keeps its start, no new one is listed
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, to_exch(Some("JH0CO"), "5NN", 1.0));
        f.apply(2.0, to_exch(None, "5NN", 2.0));
        let run = f.state().run;
        assert_eq!(
            run.t_start, 1.0,
            "the repeat continues the exchange of the first report"
        );
        assert!(run.t_last > 2.0, "its last word is the repeat's");
        assert!(
            f.state().previous.is_empty(),
            "no second exchange was listed"
        );
    }

    #[test]
    fn a_bare_repeat_of_a_caller_report_is_not_a_second_report_of_the_run_station() {
        // a named caller reported in Listen (its role is open: `?`), then the same report with no sender: the caller's repeat, not the
        // run station's exchange in the other area (I1 source, round 1)
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        f.apply(2.0, exch(None, Basis::None, Who::Unknown, "5NN", 2.0));
        assert!(
            f.state().run.report.is_none(),
            "the run area takes no repeat"
        );
        assert_eq!(f.state().caller.report.as_deref(), Some("5NN"));
        assert_eq!(
            f.state().caller.t_start,
            1.0,
            "the caller's exchange is the one repeated"
        );
    }

    #[test]
    fn a_stale_reading_keeps_the_run_station_within_the_memory_and_does_not_renew_it() {
        // round 3, item 1 (the row `zone-near-miss-callsign-does-not-renew-the-run-station`): a stale reading (the sender rule's verdict)
        // shows the run station with its spelling and the stale basis, within the CQ memory; it does not renew the memory, so the station
        // is no longer the run station's after the memory (round 2 CRB3-1 kept this part: after the memory the reading is `?`)
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
        );
        f.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::RunStale, Who::Run, "5NN", 3.0),
        );
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::RunStale));
        assert_eq!(
            f.role_of("DL1ABC", 1.0 + CQ_CALL_MEMORY_S),
            Who::Run,
            "still remembered from the CQ"
        );
        assert_eq!(
            f.role_of("DL1ABC", 1.0 + CQ_CALL_MEMORY_S + 1.0),
            Who::Unknown,
            "the stale reading did not renew the memory"
        );
        let mut late = fsm(Mode::Listen);
        late.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
        );
        late.apply(
            1.0 + CQ_CALL_MEMORY_S + 10.0,
            exch(
                Some("DL1ABC"),
                Basis::RunStale,
                Who::Run,
                "5NN",
                1.0 + CQ_CALL_MEMORY_S + 10.0,
            ),
        );
        assert_eq!(
            late.state().run.call,
            AreaCall::Unknown {
                reason: Reason::StaleRun
            },
            "after the memory the reading is a question mark"
        );
    }

    #[test]
    fn a_one_letter_stale_reading_is_no_run_station_and_the_exact_one_keeps_it() {
        // round 4, item 6 (narrows round 3, item 1): a stale reading (`RunStale`) keeps the run station only with its exact spelling; a
        // one-letter reading of it does not keep it (the station is `?` with the stale reason), and does not take its place
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
        );
        f.apply(
            3.0,
            exch(Some("DL1ABD"), Basis::RunStale, Who::Run, "5NN", 3.0),
        );
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::StaleRun
            }
        );
        let mut g = fsm(Mode::Listen);
        g.apply(
            1.0,
            exch(Some("DL1ABC"), Basis::RunCq, Who::Run, "5NN", 1.0),
        );
        g.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::RunStale, Who::Run, "5NN", 3.0),
        );
        assert_eq!(g.state().run.call, known("DL1ABC", Basis::RunStale));
    }

    #[test]
    fn a_bare_report_between_two_addressed_ones_is_two_exchanges() {
        // round 2 CRB3-2: `A`, a bare repeat, then `B`: the bare one keeps the addressee of `A`, so `B` is another exchange
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, to_exch(Some("JH0CO"), "5NN", 1.0));
        f.apply(2.0, to_exch(None, "5NN", 2.0));
        f.apply(4.0, to_exch(Some("OK1XX"), "5NN", 4.0));
        assert_eq!(
            f.state().previous.len(),
            1,
            "the first exchange (with its bare repeat) is listed once"
        );
        assert_eq!(f.state().previous[0].to.as_deref(), Some("JH0CO"));
        assert_eq!(f.state().run.to.as_deref(), Some("OK1XX"));
    }

    #[test]
    fn a_bare_repeat_with_another_field_is_another_exchange() {
        // round 2 CRB3-3: the bare `5NN` repeats the caller's `5NN 14` only when its field is the same; `5NN 20` is another exchange
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        f.apply(1.5, Event::Field("14".to_string()));
        f.apply(3.0, exch(None, Basis::None, Who::Unknown, "5NN", 3.0));
        f.apply(3.5, Event::Field("20".to_string()));
        assert_eq!(f.state().previous.len(), 1, "the `14` exchange is listed");
        assert_eq!(f.state().caller.field.as_deref(), Some("20"));
    }

    #[test]
    fn a_bare_repeat_with_the_same_field_is_the_same_exchange() {
        // round 2 CRB3-3: the same field continues the exchange (no second one is listed)
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 1.0),
        );
        f.apply(1.5, Event::Field("14".to_string()));
        f.apply(3.0, exch(None, Basis::None, Who::Unknown, "5NN", 3.0));
        f.apply(3.5, Event::Field("14".to_string()));
        assert!(f.state().previous.is_empty());
        assert_eq!(f.state().caller.report.as_deref(), Some("5NN"));
    }

    #[test]
    fn a_named_sender_addressed_by_the_run_station_is_the_caller_not_a_question_mark() {
        // round 2 CRB3-4: the run station addressed `S52AB`, its run station's reading is weak now, and `S52AB` answers it: the mode
        // does not make him a question mark, the addressing does
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Exchange(Exchange {
                sender: Some("DL1ABC".to_string()),
                basis: Basis::Named,
                who: Who::Run,
                to: Some("S52AB".to_string()),
                report: "5NN".to_string(),
                t_start: 1.0,
                t_end: 1.3,
            }),
        );
        f.apply(
            2.0,
            Event::Exchange(Exchange {
                sender: Some("DL1ABD".to_string()),
                basis: Basis::RunAgn,
                who: Who::Run,
                to: None,
                report: "5NN".to_string(),
                t_start: 2.0,
                t_end: 2.3,
            }),
        );
        // round 3, item 1: a one-letter reading of the run station shows the station (with the reading's basis), it does not take
        // its place; the caller is the addressed station, as below
        assert_eq!(f.state().run.call, known("DL1ABC", Basis::RunAgn));
        f.apply(
            3.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        // round 3, item 1: the run station is known now, so the named sender is the caller by its own strong basis (`Named`)
        assert_eq!(
            f.state().caller.call,
            known("S52AB", Basis::Named),
            "the named sender is the caller"
        );
    }

    #[test]
    fn the_echo_of_the_run_station_with_its_own_callsign_is_a_question_mark_in_the_run_area() {
        // round 2 CRB3-12: `DM8H 5NN 29` to the operator, then the bare `5Z3MW 5NN 29` repeats it: `5Z3MW` is `?` (NeedsMode) in the run
        // area and no caller is taken from it; a different field gives the caller back (the undo)
        let own_report = |t: f64| {
            Event::Exchange(Exchange {
                sender: Some("DM8H".to_string()),
                basis: Basis::RunAgn,
                who: Who::Run,
                to: Some("SP9XYZ".to_string()),
                report: "5NN".to_string(),
                t_start: t,
                t_end: t + 0.3,
            })
        };
        let mut f = fsm(Mode::Listen);
        f.apply(1.0, own_report(1.0));
        f.apply(1.5, Event::Field("29".to_string()));
        f.apply(2.0, to_exch(Some("5Z3MW"), "5NN", 2.0));
        f.apply(2.5, Event::Field("29".to_string()));
        assert_eq!(
            f.state().run.call,
            AreaCall::Unknown {
                reason: Reason::NeedsMode
            }
        );
        assert!(f.state().caller.report.is_none(), "no caller is taken");

        let mut g = fsm(Mode::Listen);
        g.apply(1.0, own_report(1.0));
        g.apply(1.5, Event::Field("29".to_string()));
        g.apply(2.0, to_exch(Some("5Z3MW"), "5NN", 2.0));
        g.apply(2.5, Event::Field("30".to_string()));
        assert_eq!(
            g.state().caller.call,
            known("5Z3MW", Basis::Addressed),
            "another field: the callsign is the caller to come again"
        );
    }

    #[test]
    fn qso_starts_counts_two_cqs_as_two() {
        // round 2 CRB3-11: two CQs are two QSO starts, the count is exact
        let mut f = fsm(Mode::Listen);
        assert_eq!(f.qso_starts(), 0);
        f.apply(1.0, Event::Cq { call: None });
        f.apply(5.0, Event::Cq { call: None });
        assert_eq!(f.qso_starts(), 2);
    }
}

#[cfg(test)]
mod round5_tests {
    //! Round 5 of T38.20 B3: the rules of the operator's over in S&P, the `DE` phrase and the clean
    //! reading of a damaged callsign. Each test feeds words with their stream times, as the classifier does.
    use super::*;

    fn word(f: &mut QsoFsm, text: &str, t0: f64, t1: f64) {
        f.push_word(&Word {
            text: text.to_string(),
            t_start: t0,
            t_end: t1,
            min_conf: 0.9,
            masked: text.to_string(),
            prosign: false,
        });
    }

    #[test]
    fn a_pause_inside_a_de_phrase_does_not_take_the_sender_away() {
        // session 1064 of seed 2 (hand keying, 14 WPM): the pauses after `DE` and after its callsign are 1,56 s and 1,61 s, over the
        // over gap, so the sender of `ZK7CE DE P8G 5NN 40` was forgotten and P8G became the caller to come; the run station `TU P8G`
        // then named it as the run station too (I1). The phrase is one transmission: no caller `P8G` appears
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "ZK7CE");
        word(&mut f, "ZK7CE", 17.25, 21.54);
        word(&mut f, "DE", 22.91, 23.34);
        word(&mut f, "P8G", 24.95, 27.79);
        word(&mut f, "5NN", 29.35, 30.89);
        word(&mut f, "40", 32.47, 34.62);
        let s = f.state();
        assert_eq!(
            s.caller.call,
            AreaCall::Unknown {
                reason: Reason::NeedsMode
            }
        );
        assert_eq!(s.caller.report.as_deref(), Some("5NN"));
        assert_eq!(s.caller.field.as_deref(), Some("40"));
        // the sender is not the caller to come: `TU P8G` names the run station, and P8G is in one area only (I1)
        word(&mut f, "TU", 46.41, 47.28);
        word(&mut f, "P8G", 48.65, 51.06);
        let s = f.state();
        let caller_is_p8g = matches!(&s.caller.call, AreaCall::Known { call, .. } if call == "P8G");
        assert!(!caller_is_p8g, "P8G stands in both areas");
    }

    #[test]
    fn a_pause_before_another_station_still_ends_the_over() {
        // the pause that is not inside a `DE` phrase keeps its meaning: a callsign after a long pause is another over
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        word(&mut f, "SP9XYZ", 1.0, 1.4);
        word(&mut f, "DE", 1.6, 1.9);
        word(&mut f, "DL1ABC", 2.1, 2.5);
        word(&mut f, "5NN", 2.7, 3.1);
        word(&mut f, "14", 3.3, 3.6);
        word(&mut f, "OK1AA", 8.0, 8.4);
        word(&mut f, "5NN", 8.6, 9.0);
        word(&mut f, "15", 9.2, 9.5);
        let s = f.state();
        // the pause after `14` is an over: `OK1AA 5NN 15` is the operator's over to OK1AA (rule round 4, item 1), and its field `15` is
        // not the field of DL1ABC's exchange
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "OK1AA".into(),
                evidence: Basis::Operator
            }
        );
        assert_eq!(s.run.field.as_deref(), None);
        let prev: Vec<_> = s
            .previous
            .iter()
            .filter(|a| a.field.as_deref() == Some("14"))
            .collect();
        assert_eq!(
            prev.len(),
            1,
            "DL1ABC's exchange keeps its own field in the list"
        );
    }

    #[test]
    fn in_snp_the_run_stations_repeat_after_the_operators_over_is_the_run_stations() {
        // round 5, item 2b (P3 c, the swap): the run station answers `SP9XYZ 5NN 14`, the operator sends `DL1ABC 5NN 15` (his report to
        // the station he works), and the run station repeats its report with its callsign, `DL1ABC 5NN 13`. The repeat is the run
        // station's exchange, not a second over of the operator
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        word(&mut f, "SP9XYZ", 1.0, 1.4);
        word(&mut f, "5NN", 1.6, 2.0);
        word(&mut f, "14", 2.2, 2.5);
        word(&mut f, "DL1ABC", 4.5, 4.9);
        word(&mut f, "5NN", 5.1, 5.5);
        word(&mut f, "15", 5.7, 6.0);
        word(&mut f, "DL1ABC", 8.5, 8.9);
        word(&mut f, "5NN", 9.1, 9.5);
        word(&mut f, "13", 9.7, 10.0);
        let s = f.state();
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::Named
            }
        );
        assert_eq!(s.run.report.as_deref(), Some("5NN"));
        assert_eq!(s.run.field.as_deref(), Some("13"));
    }

    #[test]
    fn in_snp_a_bare_report_after_the_run_station_is_the_operators_own_over() {
        // round 5, item 2c (P3 c): the operator's report `5NN 27` has no callsign; right after the run station's report it is the
        // operator's own over, and it is not listed as a caller's exchange
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::SnP);
        word(&mut f, "SP9XYZ", 1.0, 1.4);
        word(&mut f, "DE", 1.6, 1.9);
        word(&mut f, "DL1ABC", 2.1, 2.5);
        word(&mut f, "5NN", 2.7, 3.1);
        word(&mut f, "14", 3.3, 3.6);
        word(&mut f, "5NN", 6.0, 6.4);
        word(&mut f, "27", 6.6, 6.9);
        let s = f.state();
        assert_ne!(
            s.caller.report.as_deref(),
            Some("5NN"),
            "the operator's bare over is no caller's exchange"
        );
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::Named
            }
        );
    }

    #[test]
    fn a_damaged_reading_gives_way_to_the_clean_callsign_heard_in_the_qso() {
        // round 5, item 4 (P1): the QSO's CQ names DL1ABC and the clean callsign is heard again (confirmed twice); the sender of the report
        // is heard one letter off (`DL1ABD`): the card keeps the clean callsign, heard no less often in the QSO than the reading
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "TEST", 1.5, 1.9);
        word(&mut f, "DL1ABC", 2.1, 2.6);
        word(&mut f, "DL1ABC", 3.0, 3.5);
        word(&mut f, "SP9XYZ", 4.5, 4.9);
        word(&mut f, "DE", 5.1, 5.3);
        word(&mut f, "DL1ABD", 5.5, 5.9);
        word(&mut f, "5NN", 6.1, 6.5);
        word(&mut f, "14", 6.7, 7.0);
        let s = f.state();
        let shows = |a: &AreaCall| matches!(a, AreaCall::Known { call, .. } if call == "DL1ABD");
        assert!(
            !shows(&s.run.call) && !shows(&s.caller.call),
            "the damaged reading stands on the card"
        );
    }

    #[test]
    fn a_callsign_of_the_qso_one_letter_off_is_the_clean_one_only_when_no_less_often() {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "TEST", 1.5, 1.9);
        word(&mut f, "DL1ABC", 2.1, 2.6);
        word(&mut f, "DL1ABD", 4.0, 4.5);
        // round 10, item 2 (CRB9-2): the second hearing is in another transmission (a pause over OVER_GAP_S)
        word(&mut f, "DL1ABD", 7.0, 7.5);
        // DL1ABD (heard in two transmissions) stands; DL1ABC (heard once) is the one letter off, and the reading heard more often is the clean one
        assert_eq!(f.clean_reading("DL1ABD"), "DL1ABD");
        assert_eq!(f.clean_reading("DL1ABC"), "DL1ABD");
        // round 10, item 2 (CRB9-2): two hearings in one transmission (`DL1ABD DL1ABD`, one over) are one hearing: not confirmed
        let mut h = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        word(&mut h, "CQ", 1.0, 1.3);
        word(&mut h, "TEST", 1.5, 1.9);
        word(&mut h, "DL1ABC", 2.1, 2.6);
        word(&mut h, "DL1ABD", 4.0, 4.5);
        word(&mut h, "DL1ABD", 4.8, 5.3);
        assert_eq!(h.clean_reading("DL1ABC"), "DL1ABC");
        // a callsign heard once is not confirmed: the caller one letter off the run station stays a caller
        let mut g = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        word(&mut g, "CQ", 1.0, 1.3);
        word(&mut g, "TEST", 1.5, 1.9);
        word(&mut g, "DL1ABC", 2.1, 2.6);
        assert_eq!(g.clean_reading("DL1ABD"), "DL1ABD");
    }
}

#[cfg(test)]
mod round6_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t` (the runner's stamping) and lets the over end.
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    #[test]
    fn listen_after_the_operator_s_x_a_callsign_in_front_is_no_sure_caller() {
        // round 6, item 3 (P2 c): S&P, the run station answers the operator, the operator presses X, then his own report to the
        // station (`YU8JMC 5NN 25`). Słucham cannot tell who runs, so no station is shown as the sure caller of the pair
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "AI4NOD");
        say(&mut f, 170.0, "AI4NOD 5NN 22 ");
        f.swap();
        say(&mut f, 181.9, "YU8JMC 5NN 25 ");
        let s = f.state();
        assert!(
            !matches!(&s.run.call, AreaCall::Known { call, .. } if call == "YU8JMC"),
            "run area: {:?}",
            s.run.call
        );
        assert!(
            !matches!(&s.caller.call, AreaCall::Known { call, .. } if call == "YU8JMC"),
            "caller area: {:?}",
            s.caller.call
        );
    }

    #[test]
    fn snp_without_the_operator_s_call_a_station_that_answers_the_operator_is_a_question_mark() {
        // round 6, item 4 (P3 d): the operator's callsign is not typed, so `UA6K DE Z3VGY 5NN 4` cannot tell whether `UA6K` is the
        // operator (then `Z3VGY` runs) or another station (then `Z3VGY` calls): the area shows `?` with the reason `NeedsMode`
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "UA6K DE Z3VGY 5NN 4 ");
        let s = f.state();
        let shown = [&s.run.call, &s.caller.call];
        assert!(
            shown
                .iter()
                .all(|c| !matches!(c, AreaCall::Known { call, .. } if call == "Z3VGY")),
            "no sure callsign: {shown:?}"
        );
        assert!(shown.iter().any(|c| matches!(
            c,
            AreaCall::Unknown {
                reason: Reason::NeedsMode
            }
        )));
    }

    #[test]
    fn snp_with_the_operator_s_call_typed_a_named_station_after_de_keeps_its_role() {
        // the rule of round 6 item 4 is for an unknown operator's call only: with his call typed the old reading stays
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "AI4NOD");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "AI4NOD DE Z3VGY 5NN 4 ");
        let s = f.state();
        assert!(
            !matches!(
                &s.run.call,
                AreaCall::Unknown {
                    reason: Reason::NeedsMode
                }
            ),
            "run area: {:?}",
            s.run.call
        );
    }
}

#[cfg(test)]
mod round7_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t` (the runner's stamping: 0,1 s per character) without ticking: the pauses are the test's own.
    /// Returns the time the text ends.
    fn feed(f: &mut QsoFsm, t: f64, text: &str) -> f64 {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        t + 0.1 * text.len() as f64
    }

    /// Feeds `text` and lets the over end (a tick five seconds later, as the runner does).
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let end = feed(f, t, text);
        f.tick(end + 5.0);
    }

    #[test]
    fn listen_the_echo_of_a_run_station_that_was_unsigned_to_the_operator_is_no_sure_caller() {
        // round 7, item 1: the operator's own call alone, the run station's unsigned report to him, then the
        // callsign in front of the next report: `G1SAT` answers the operator (who is `AI4NOD`) and is no sure caller of the pair; at the
        // end of the QSO it is not on the caller area with its sure callsign
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "AI4NOD");
        f.set_mode(Mode::Listen);
        say(&mut f, 1.0, "AI4NOD AI4NOD ");
        say(&mut f, 10.0, "AI4NOD 5NN 6 6 ");
        say(&mut f, 20.0, "G1SAT 5NN 25 ");
        say(&mut f, 30.0, "TU G1SAT TEST ");
        let s = f.state();
        assert!(
            !matches!(&s.caller.call, AreaCall::Known { call, .. } if call == "G1SAT"),
            "caller area at the end of the QSO: {:?}",
            s.caller.call
        );
    }

    #[test]
    fn listen_a_callsign_in_front_after_an_unsigned_report_to_the_operator_is_no_sure_caller_outside_the_echo_gap(
    ) {
        // round 7, item 1 (CRB6-1, the operator's exchange and the run station's report, not an echo): the same pair `AI4NOD 5NN 6 6`
        // then `G1SAT 5NN 25`, twenty-three seconds apart, is no echo (`ECHO_GAP_S`), but it is within the exchange window: `G1SAT` is no
        // sure caller of the pair (the rule of RU-4 is the one that is read here)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "AI4NOD");
        f.set_mode(Mode::Listen);
        say(&mut f, 1.0, "AI4NOD AI4NOD ");
        say(&mut f, 10.0, "AI4NOD 5NN 6 6 ");
        say(&mut f, 35.0, "G1SAT 5NN 25 ");
        let s = f.state();
        assert!(
            !matches!(&s.caller.call, AreaCall::Known { call, .. } if call == "G1SAT"),
            "caller area: {:?}",
            s.caller.call
        );
    }

    #[test]
    fn listen_a_cq_then_a_pause_then_the_callsign_is_the_cq_station() {
        // round 7, item 2 (the end of the QSO in h-wpm14): a hand keyed pause of 1,6 s between `CQ` and its callsign is inside the
        // over of the CQ; the window of the CQ stays open and `CT1K` is the run station of the CQ
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "M9OQY");
        f.set_mode(Mode::Listen);
        let end = feed(&mut f, 1.0, "CQ ");
        let end = feed(&mut f, end + 1.6, "CT1K TEST ");
        f.tick(end + 5.0);
        assert_eq!(
            f.state().run.call,
            AreaCall::Known {
                call: "CT1K".to_string(),
                evidence: Basis::RunCq
            }
        );
    }

    #[test]
    fn listen_a_tu_split_by_a_pause_does_not_take_the_exchange_of_the_run_station_at_the_end() {
        // round 7, item 2 (h-wpm14, the end of the QSO): `TU` and the run station's callsign are one over, split by a pause of more than
        // 1,5 s. At the end of the QSO the callsign alone is the rest of that over: it does not start a new QSO and its report stays
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        say(&mut f, 1.0, "CQ G1SAT TEST ");
        say(&mut f, 10.0, "SP9XYZ 5NN 25 ");
        let end = feed(&mut f, 20.0, "TU ");
        let end = feed(&mut f, end + 1.9, "G1SAT TEST ");
        f.tick(end + 5.0);
        let s = f.state();
        assert_eq!(
            s.run.call,
            AreaCall::Known {
                call: "G1SAT".to_string(),
                evidence: Basis::RunCq
            },
            "run area: {:?}",
            s.run
        );
        assert_eq!(
            s.run.report.as_deref(),
            Some("5NN"),
            "the exchange of the run station stays"
        );
        assert_eq!(
            s.run.field.as_deref(),
            Some("25"),
            "the exchange of the run station stays"
        );
    }

    #[test]
    fn two_stations_one_letter_apart_in_one_qso_are_not_merged_by_a_damaged_reading() {
        // round 7, item 4 (CRB6-3): W1AW (heard twice in the QSO) and W1AX (one letter apart, heard once) are two stations; the reading
        // W1AX is not the damaged W1AW. A callsign of five characters or more is still cleaned the same way (DL1ABC and DL1ABD)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.qso_calls = vec![("W1AW".to_string(), 2)];
        assert_eq!(f.clean_reading("W1AX"), "W1AX");
        f.qso_calls = vec![("DL1ABC".to_string(), 2)];
        assert_eq!(f.clean_reading("DL1ABD"), "DL1ABC");
    }

    #[test]
    fn snp_after_a_tu_and_a_pause_a_station_that_answers_is_the_caller_not_the_run_station() {
        // round 7, item 5 (CRB6-4): after the run station's `TU`, the QSO is closed; the operator's over rule (a) (the run station sent
        // him an exchange in the window) does not take a station that answers eight seconds later as the one he works
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "AI4NOD");
        f.set_mode(Mode::SnP);
        say(&mut f, 1.0, "AI4NOD DE G1SAT 5NN 25 ");
        say(&mut f, 10.0, "TU G1SAT TEST ");
        say(&mut f, 20.0, "OK1AA 5NN 15 ");
        let s = f.state();
        assert!(
            !matches!(&s.run.call, AreaCall::Known { call, .. } if call == "OK1AA"),
            "run area: {:?}",
            s.run.call
        );
        // the answer is the caller's exchange (report 5NN, field 15) and no sure callsign is taken from an unsigned report
        assert_eq!(
            s.caller.report.as_deref(),
            Some("5NN"),
            "caller area: {:?}",
            s.caller
        );
        assert_eq!(
            s.caller.field.as_deref(),
            Some("15"),
            "caller area: {:?}",
            s.caller
        );
    }
}

#[cfg(test)]
mod round9_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t` (0,1 s per character) and lets the over end, as the runner does.
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    fn known(s: &AreaView) -> Option<&str> {
        match &s.call {
            AreaCall::Known { call, .. } => Some(call),
            _ => None,
        }
    }

    #[test]
    fn the_pin_holds_in_an_open_qso_and_the_caller_is_listed_without_a_tu() {
        // round 9, item 1 (`cra1-*-no-tu`): the run station's exchange stays on the card while the QSO is open (no `TU`), and the caller's
        // exchange is the list's newest entry, as after a closed QSO
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        say(&mut f, 1.0, "CQ TEST OK1XX TEST ");
        say(&mut f, 6.0, "OK1XX DE K1AB 5NN 14 ");
        say(&mut f, 10.0, "K6AB 5NN 14 ");
        say(&mut f, 13.0, "5NN 15 ");
        let s = f.state();
        assert_eq!(s.phase, Phase::InExchange);
        assert!(
            s.pinned,
            "the card is pinned to the run station in an open QSO"
        );
        assert_eq!(known(&s.run), Some("OK1XX"));
        assert_eq!(s.run.field.as_deref(), Some("14"));
        assert_eq!(known(&s.caller), Some("K6AB"));
        assert_eq!(
            s.previous.len(),
            2,
            "the K1AB exchange and the K6AB caller: {:?}",
            s.previous
        );
        assert_eq!(known(&s.previous[0]), Some("K1AB"));
        assert_eq!(known(&s.previous[1]), Some("K6AB"));
    }

    #[test]
    fn a_repeat_that_names_another_station_is_not_the_archived_copy_of_the_first() {
        // round 9, secondary cause of round 8: the `archived` mark of the copy in the list belonged to DL1ABC; the bare report after
        // `DL1ABD 5NN 14` is DL1ABD's exchange, which goes to the list when it leaves the card (it is not marked as archived)
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        say(&mut f, 1.0, "CQ TEST OK1XX TEST ");
        say(&mut f, 6.0, "OK1XX DE DL1ABC 5NN 14 ");
        say(&mut f, 10.0, "DL1ABD 5NN 14 ");
        say(&mut f, 13.0, "5NN 15 ");
        let s = f.state();
        assert!(s.pinned);
        assert_eq!(
            known(&s.caller),
            Some("DL1ABD"),
            "caller area: {:?}",
            s.caller
        );
        let listed: Vec<&str> = s.previous.iter().filter_map(known).collect();
        assert!(
            listed.contains(&"DL1ABD"),
            "the caller DL1ABD is listed, not archived by DL1ABC's copy: {listed:?}"
        );
        assert!(
            listed.contains(&"DL1ABC"),
            "the first copy stays listed: {listed:?}"
        );
    }
}

#[cfg(test)]
mod round10_tests {
    use super::*;

    /// One finished word, read at `t0`..`t1` (the words of the test are given with their own times, as the word feed gives them).
    fn word(f: &mut QsoFsm, text: &str, t0: f64, t1: f64) {
        f.push_word(&Word {
            text: text.to_string(),
            t_start: t0,
            t_end: t1,
            min_conf: 0.9,
            masked: text.to_string(),
            prosign: false,
        });
    }

    fn known(s: &AreaView) -> Option<&str> {
        match &s.call {
            AreaCall::Known { call, .. } => Some(call),
            _ => None,
        }
    }

    #[test]
    fn a_callsign_after_a_tu_cq_and_a_pause_of_2_s_is_not_the_cq_station() {
        // round 10, item 1 (CRB9-1): `TU DL1ABC CQ`, a pause of 2,0 s, `K1AB`: the CQ does not open this over, so K1AB begins its own over
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "TU", 5.0, 5.3);
        word(&mut f, "DL1ABC", 5.5, 5.9);
        word(&mut f, "CQ", 6.1, 6.4);
        word(&mut f, "K1AB", 8.4, 8.8);
        f.tick(20.0);
        let s = f.state();
        assert_ne!(
            known(&s.run),
            Some("K1AB"),
            "K1AB is not the sure station of the CQ: {:?}",
            s.run
        );
    }

    #[test]
    fn a_callsign_after_a_cq_that_opens_the_over_and_a_pause_of_2_s_is_the_cq_station() {
        // the h-wpm14 case stays (round 7, item 2): `CQ`, a pause of 2,0 s, `K1AB` in the same over is the station of the CQ
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "K1AB", 3.3, 3.8);
        f.tick(20.0);
        assert_eq!(known(&f.state().run), Some("K1AB"));
    }

    #[test]
    fn a_cq_that_opens_the_over_and_a_pause_of_3_s_does_not_join_the_callsign() {
        // a pause of 3 s (`PARAGRAPH_GAP_S`) or more after `CQ` is not the phrase: the callsign begins its own over
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "K1AB", 4.3, 4.8);
        f.tick(20.0);
        assert_ne!(known(&f.state().run), Some("K1AB"));
    }

    #[test]
    fn a_callsign_word_after_a_tu_run_station_is_a_new_over_not_the_cq_phrase() {
        // the head of the over is kept across callsigns only (`CQ TEST DL1ABC`): a report in the over ends the head
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "TEST", 1.5, 1.9);
        word(&mut f, "DL1ABC", 2.1, 2.6);
        assert!(f.over_cq_head, "CQ TEST DL1ABC is the CQ phrase");
        word(&mut f, "5NN", 2.8, 3.2);
        assert!(!f.over_cq_head, "a report ends the CQ phrase");
    }

    #[test]
    fn a_tu_with_another_station_in_its_over_is_not_run_alone() {
        // round 10, item 3 (CRB9-3): `TU G1SAT OK1XX` with OK1XX on the card is a new station with it: a new QSO begins, the id rises
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "TEST", 1.5, 1.9);
        word(&mut f, "OK1XX", 2.1, 2.6);
        word(&mut f, "OK1XX", 2.8, 3.3);
        word(&mut f, "DE", 3.5, 3.7);
        word(&mut f, "K1AB", 3.9, 4.3);
        word(&mut f, "5NN", 4.5, 4.9);
        word(&mut f, "14", 5.1, 5.4);
        f.tick(8.0);
        assert_eq!(f.state().phase, Phase::InExchange);
        let before = f.state().qso_id;
        // the close is the over of `TU`; the callsigns of the next over are read with the QSO closed
        word(&mut f, "TU", 9.0, 9.3);
        f.tick(12.0);
        word(&mut f, "G1SAT", 13.0, 13.4);
        word(&mut f, "OK1XX", 13.6, 14.1);
        f.tick(20.0);
        assert!(
            f.state().qso_id > before,
            "G1SAT is not the run station's alone: a new QSO begins"
        );
    }

    #[test]
    fn a_tu_with_the_run_station_alone_is_the_close_of_its_qso() {
        // the same over with the run station's callsign alone is the rest of the closing over (round 7, item 2): no new QSO
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "TEST", 1.5, 1.9);
        word(&mut f, "OK1XX", 2.1, 2.6);
        word(&mut f, "OK1XX", 2.8, 3.3);
        word(&mut f, "DE", 3.5, 3.7);
        word(&mut f, "K1AB", 3.9, 4.3);
        word(&mut f, "5NN", 4.5, 4.9);
        word(&mut f, "14", 5.1, 5.4);
        f.tick(8.0);
        let before = f.state().qso_id;
        word(&mut f, "TU", 9.0, 9.3);
        f.tick(12.0);
        word(&mut f, "OK1XX", 13.0, 13.5);
        f.tick(20.0);
        assert_eq!(
            f.state().qso_id,
            before,
            "the run station alone keeps the QSO"
        );
    }

    #[test]
    fn a_retune_and_a_mode_change_clear_the_phrase_words() {
        // round 10, item 10 (CRB9-10): the phrase state read before a retune or a mode change does not carry on after it
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        word(&mut f, "CQ", 1.0, 1.3);
        word(&mut f, "DE", 1.5, 1.7);
        assert!(f.cq_phrase || f.de_phrase != 0 || f.over_cq_head);
        f.retune();
        assert!(!f.cq_phrase && f.de_phrase == 0 && !f.over_cq_head);
        word(&mut f, "CQ", 5.0, 5.3);
        word(&mut f, "DE", 5.5, 5.7);
        f.set_mode(Mode::SnP);
        assert!(!f.cq_phrase && f.de_phrase == 0 && !f.over_cq_head);
    }

    fn exch(sender: Option<&str>, basis: Basis, who: Who, report: &str, t: f64) -> Event {
        Event::Exchange(Exchange {
            sender: sender.map(str::to_string),
            basis,
            who,
            to: None,
            report: report.to_string(),
            t_start: t,
            t_end: t + 0.5,
        })
    }

    #[test]
    fn pinned_needs_a_strong_run_station_with_its_report() {
        // round 10, item 7 (CRB9-7): a weak run station (`Doubled`) with its report does not pin the card, and a run station without a report
        // does not either (RunKnown and CqHeard)
        let mut weak = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        weak.set_mode(Mode::Listen);
        weak.apply(1.0, Event::Cq { call: None });
        weak.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::Doubled, Who::Run, "5NN", 3.0),
        );
        weak.apply(
            6.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 6.0),
        );
        assert!(
            !weak.state().pinned,
            "a weak run station does not pin the card"
        );

        let mut known = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        known.set_mode(Mode::Listen);
        known.apply(
            1.0,
            Event::Cq {
                call: Some("DL1ABC".into()),
            },
        );
        assert_eq!(known.phase(), Phase::RunKnown);
        assert!(
            !known.state().pinned,
            "a run station with no report does not pin"
        );

        let mut heard = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        heard.set_mode(Mode::Listen);
        heard.apply(1.0, Event::Cq { call: None });
        assert_eq!(heard.phase(), Phase::CqHeard);
        assert!(
            !heard.state().pinned,
            "a CQ heard with no station does not pin"
        );
    }

    #[test]
    fn a_weak_run_station_is_listed_once_when_it_leaves_the_card() {
        // round 10, item 7 (CRB9-7, the variant of CRB1-7 with a weak run station): not pinned, so its exchange is not copied to the list
        // while on the card. A weak reading is `?` with its reason (plan B 2.5); its exchange is listed once, by its start time
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Listen);
        f.apply(1.0, Event::Cq { call: None });
        f.apply(
            3.0,
            exch(Some("DL1ABC"), Basis::Doubled, Who::Run, "5NN", 3.0),
        );
        f.apply(
            4.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 4.0),
        );
        f.apply(
            6.0,
            exch(Some("OK1ABC"), Basis::Named, Who::Caller, "5NN", 6.0),
        );
        let state = f.state();
        assert!(!state.pinned);
        let starts: Vec<f64> = state.previous.iter().map(|a| a.t_start).collect();
        let mut unique = starts.clone();
        unique.dedup_by(|a, b| a == b);
        assert_eq!(
            starts.len(),
            unique.len(),
            "no exchange is listed twice: {starts:?}"
        );
        assert_eq!(
            starts.iter().filter(|t| **t == 3.0).count(),
            1,
            "the weak run exchange is listed once: {starts:?}"
        );
        assert!(
            matches!(&state.previous[0].call, AreaCall::Unknown { .. }),
            "a weak run station is `?` in the list: {:?}",
            state.previous[0].call
        );
    }

    #[test]
    fn the_operators_own_run_is_not_pinned_as_a_station() {
        // round 10, item 7 (CRB9-7, Run with the operator): the operator runs, and his own callsign is the run station; a caller's report is
        // the caller's and is not the operator's pinned exchange
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        f.set_mode(Mode::Run);
        f.apply(
            1.0,
            exch(Some("S52AB"), Basis::Named, Who::Caller, "5NN", 3.0),
        );
        let s = f.state();
        assert_ne!(
            s.run.call,
            AreaCall::Known {
                call: "S52AB".to_string(),
                evidence: Basis::Named
            },
            "the caller is not the run station in Run"
        );
        assert!(
            !matches!(&s.run.call, AreaCall::Known { call, .. } if call == "S52AB"),
            "{s:?}"
        );
    }
}

#[cfg(test)]
mod round11_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t`, 0.1 s per character, and lets the overs end (as the scenario runner stamps them).
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    fn fsm(mode: Mode) -> QsoFsm {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "OK1XX");
        f.set_mode(mode);
        f
    }

    /// The scene of the test: the operator's CQ, DL1ABC answers, and the report of the caller with the field `second` after it.
    fn scene(mode: Mode, second_field: &str) -> QsoFsm {
        let mut f = fsm(mode);
        say(&mut f, 1.0, "CQ TEST OK1XX TEST ");
        say(&mut f, 6.0, "DL1ABC DL1ABC ");
        say(&mut f, 11.0, "OK1XX DE DL1ABC 5NN 14 ");
        say(
            &mut f,
            16.0,
            &format!("OK1XX DE DL1ABD 5NN {second_field} "),
        );
        f
    }

    /// Round 11, item 1b (the first QSO before a retune was missing from the list): the exchanges the areas hold at a retune are finished
    /// and go to the list; the areas are empty after it.
    #[test]
    fn a_retune_lists_the_exchange_the_areas_hold() {
        let mut f = fsm(Mode::Listen);
        // no CQ of the operator: a callsign and a bare report, one exchange in the run area that is never named
        say(&mut f, 1.0, "EA9XC ");
        say(&mut f, 6.0, "R 5NN 6 ");
        assert!(
            f.state().previous.is_empty(),
            "the exchange is on the card, not in the list yet"
        );
        f.retune();
        let s = f.state();
        assert_eq!(
            s.run.call,
            AreaCall::Empty,
            "the run area is empty after the retune"
        );
        assert_eq!(
            s.caller.call,
            AreaCall::Empty,
            "the caller area is empty after the retune"
        );
        assert_eq!(
            s.previous.len(),
            1,
            "the exchange with its report is listed once"
        );
        assert_eq!(s.previous[0].report.as_deref(), Some("5NN"));
        assert_eq!(s.previous[0].field.as_deref(), Some("6"));
        // a second retune with nothing on the card lists nothing more
        f.retune();
        assert_eq!(
            f.state().previous.len(),
            1,
            "the same exchange is not listed twice"
        );
    }

    /// Round 11, item 1b, the caller area: a caller with a report on the card at the retune goes to the list (the pile-up's case).
    #[test]
    fn a_caller_on_the_card_at_a_retune_is_listed_once() {
        let mut f = scene(Mode::Listen, "14");
        // the second report repeats the field: one station, one exchange on the card
        assert_eq!(f.state().previous.len(), 0);
        f.retune();
        let s = f.state();
        assert_eq!(s.caller.call, AreaCall::Empty);
        assert_eq!(s.previous.len(), 1, "DL1ABC with its report is listed once");
        assert_eq!(s.previous[0].field.as_deref(), Some("14"));
    }

    /// Round 11, item 2 (DL1ABD, decision of the session): a reading one letter off the caller, with a field different from the one the
    /// caller gave, is another station: its own exchange; the caller's exchange goes to the list with its own field.
    #[test]
    fn a_reading_one_letter_off_the_caller_with_another_field_is_another_station() {
        for mode in [Mode::Listen, Mode::Run] {
            let f = scene(mode, "15");
            let s = f.state();
            assert_eq!(
                s.caller.call,
                AreaCall::Known {
                    call: "DL1ABD".into(),
                    evidence: Basis::Named
                },
                "{mode:?}: the station of the field 15 is DL1ABD"
            );
            assert_eq!(s.caller.field.as_deref(), Some("15"), "{mode:?}");
            assert_eq!(
                s.previous.len(),
                1,
                "{mode:?}: DL1ABC with field 14 is listed"
            );
            assert_eq!(
                s.previous[0].call,
                AreaCall::Known {
                    call: "DL1ABC".into(),
                    evidence: Basis::Named
                },
                "{mode:?}"
            );
            assert_eq!(s.previous[0].field.as_deref(), Some("14"), "{mode:?}");
        }
    }

    /// Round 11, item 2, the other half of the rule: the same field is the same station with a wrong spelling, and the spelling heard
    /// first is kept (the row `a2-caller-spelling-of-the-qso-holds` in its scene form).
    #[test]
    fn a_reading_one_letter_off_the_caller_with_the_same_field_keeps_the_spelling() {
        let f = scene(Mode::Listen, "14");
        let s = f.state();
        assert_eq!(
            s.caller.call,
            AreaCall::Known {
                call: "DL1ABC".into(),
                evidence: Basis::Named
            },
            "the spelling heard first stays"
        );
        assert_eq!(s.caller.field.as_deref(), Some("14"));
        assert!(s.previous.is_empty(), "one station, nothing listed");
    }
}

#[cfg(test)]
mod round12_tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    /// Feeds `text` on channel 0 from `t`, 0.1 s per character, and lets the overs end (as the round-11 tests do).
    fn say(f: &mut QsoFsm, t: f64, text: &str) {
        let mut toks = encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(SPACE);
        }
        for (i, tok) in toks.into_iter().enumerate() {
            f.push(0, &DecodedChar::new(tok, t + 0.1 * i as f64, 0.9));
        }
        f.tick(t + 0.1 * text.len() as f64 + 5.0);
    }

    fn fsm(mode: Mode) -> QsoFsm {
        let mut f = QsoFsm::new(ExchangeFormat::RstZone, "OK1XX");
        f.set_mode(mode);
        f
    }

    /// Round 12, cause 1 (I3, the synthetic scale run: 1 638 of 1 640 onsets): the run station that the clock forgets after
    /// [`CQ_CALL_MEMORY_S`] leaves the run area empty, but the automaton stayed in the same QSO (the phase and the QSO number did not
    /// change). The next unsigned report then took the run area as `?` (RU-4), inside the QSO the invariant still held the run station
    /// of. The forgotten station ends its QSO on the card: the phase is idle, and the next transmission begins a new QSO.
    #[test]
    fn a_run_station_forgotten_by_the_clock_ends_its_qso_on_the_card() {
        let mut f = fsm(Mode::Listen);
        say(&mut f, 1.0, "CQ CQ DL1ABC DL1ABC ");
        say(&mut f, 6.0, "OK1AA DE DL1ABC 5NN 14 ");
        assert!(matches!(&f.state().run.call, AreaCall::Known { call, .. } if call == "DL1ABC"));
        f.tick(200.0);
        assert_eq!(
            f.state().run.call,
            AreaCall::Empty,
            "the run station is forgotten after the CQ memory"
        );
        assert_eq!(
            f.phase(),
            Phase::Empty,
            "a run station forgotten by the clock leaves the card idle, as a retune does"
        );
        let before = f.qso_starts();
        say(&mut f, 205.0, "G8BW 5NN 16 ");
        assert!(
            f.qso_starts() > before,
            "the transmission after the forgetting begins a new QSO (the number changes)"
        );
    }

    /// Round 12, cause 2 (I3, the synthetic scale run: 2 onsets): a weak reading of the CQ station (`RunStale`), one spelling away from
    /// the run station the card holds strongly (`F6AV`, its own exchange, against the CQ's `F6AS`), took the run area as `?` (`StaleRun`):
    /// a known run station of the open QSO was replaced by `?`. In Listen such a reading is a caller's exchange (as in S&P, round 4
    /// item 1), and the run station stays. The events are those the sender rule gave on the synthetic run (`ON0BZ 5NN 29` after the
    /// exchange of `F6AV`).
    #[test]
    fn a_weak_reading_of_another_station_does_not_replace_the_strong_run_station() {
        let mut f = fsm(Mode::Listen);
        f.apply(
            1.0,
            Event::Cq {
                call: Some("F6AS".into()),
            },
        );
        f.apply(
            6.0,
            Event::Exchange(Exchange {
                sender: Some("F6AV".into()),
                basis: Basis::Named,
                who: Who::Run,
                to: Some("G5UV".into()),
                report: "5NN".into(),
                t_start: 6.0,
                t_end: 6.3,
            }),
        );
        assert!(
            matches!(&f.state().run.call, AreaCall::Known { call, .. } if call == "F6AV"),
            "the strong exchange names the run station"
        );
        f.apply(
            11.0,
            Event::Exchange(Exchange {
                sender: Some("F6AS".into()),
                basis: Basis::RunStale,
                who: Who::Run,
                to: Some("ON0BZ".into()),
                report: "5NN".into(),
                t_start: 11.0,
                t_end: 11.3,
            }),
        );
        assert!(
            matches!(&f.state().run.call, AreaCall::Known { call, .. } if call == "F6AV"),
            "the weak reading of F6AS does not take the run area: {:?}",
            f.state().run.call
        );
    }
}
