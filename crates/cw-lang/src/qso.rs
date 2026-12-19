//! The one door to what the program knows about the QSO on the card: who sent the exchange, its report and field, how often the
//! field was heard, and whether the zone fits the sender's country. The cards of both editions (the program's `AppState`, the
//! page's `cw_web::Cards`) and the scenario table of the tests talk to this type only; the tracker behind it
//! ([`crate::exchtracker`]) and the sender rule ([`crate::sender`]) are not part of the public surface.
//!
//! The plan of the steps and the fixes that followed are in the project's private development notes.

use crate::card::{CardState, Mode};
use crate::cty::CtyTable;
use crate::exchange::ExchangeFormat;
use crate::exchtracker::{ExchangeTracker, ExchangeView};
use crate::qsofsm::{QsoFsm, TextSource};
use crate::roles::Role;
use cw_core::decoder::DecodedChar;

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

/// The two fixed areas of the exchange card: the run station (CQ / run) and the caller (the station
/// worked). A station whose role is not known is shown as `?` in the area of the caller; nothing is guessed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Areas {
    /// The station that runs.
    pub run: Area,
    /// The station worked.
    pub caller: Area,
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
        }
    }

    /// A model with nothing heard, for the same format and operator (Clear: the operator stays the operator, L7-5).
    pub fn fresh(&self) -> Self {
        Self::new(
            self.tracker.format().clone(),
            self.tracker.own_call().unwrap_or(""),
        )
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

    /// The operator's callsign (upper case, empty = none): his own overs are not on the card.
    pub fn set_own_call(&mut self, call: &str) {
        self.tracker.set_own_call(call);
    }

    /// The operator's callsign, if any.
    pub fn own_call(&self) -> Option<&str> {
        self.tracker.own_call()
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
        let caller_x = all
            .iter()
            .rev()
            .find(|v| {
                v.role != Role::Run
                    && (v.report.is_some() || v.call.is_some())
                    && !answer(v)
                    && !to_operator(v)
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
        match zones {
            Some(t) => list.map(|v| self.tracker.check_view(v, t)).collect(),
            None => list.collect(),
        }
    }

    /// `v` with the roles of a swap of the operator applied (UX38c-1): the caller is the run station of the swap, the zone of the
    /// exchange is not checked against the old caller (the checks run after this).
    fn swapped_view(&self, mut v: ExchangeView) -> ExchangeView {
        if let Some(run) = self.swap_of(v.t_start).and_then(|m| m.run.clone()) {
            v.call = Some(run);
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
#[derive(Clone, Debug, Default)]
pub struct QsoBank {
    main: QsoModel,
    per_channel: bool,
    /// The models of the channels are fed (the multi mode) whether or not they are drawn: switching the cards per channel on in
    /// the middle of a contest shows the run stations already heard (RU5-6).
    collect: bool,
    channels: std::collections::BTreeMap<u32, QsoModel>,
    freqs: std::collections::BTreeMap<u32, f64>,
    /// The channels that closed and when (stream time): their cards stay for [`CLOSED_KEEP_S`] seconds, dimmed, and a callsign
    /// no longer goes to them (RC-4).
    closed: std::collections::BTreeMap<u32, f64>,
    /// A channel that took over the card of one that closed (its station came back on a new channel id): old id to new id, so that a
    /// selection or a callsign that still names the old id finds the card.
    aliases: std::collections::BTreeMap<u32, u32>,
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

impl std::ops::Deref for QsoBank {
    type Target = QsoModel;
    fn deref(&self) -> &QsoModel {
        &self.main
    }
}

impl std::ops::DerefMut for QsoBank {
    fn deref_mut(&mut self) -> &mut QsoModel {
        &mut self.main
    }
}

impl QsoBank {
    /// A bank for `format` and the operator `own_call`, one model, the switch off.
    pub fn new(format: ExchangeFormat, own_call: &str) -> Self {
        QsoBank {
            main: QsoModel::new(format, own_call),
            ..QsoBank::default()
        }
    }

    /// A bank with nothing heard, for the same format and operator (Clear, a new file); the switch keeps its position.
    pub fn fresh(&self) -> Self {
        QsoBank {
            main: self.main.fresh(),
            per_channel: self.per_channel,
            collect: self.collect,
            channels: std::collections::BTreeMap::new(),
            freqs: self.freqs.clone(),
            closed: std::collections::BTreeMap::new(),
            aliases: std::collections::BTreeMap::new(),
            now_s: self.now_s,
            engine: self.engine,
            mode: self.mode,
            auto: self.auto.as_ref().map(QsoFsm::fresh),
            auto_channels: std::collections::BTreeMap::new(),
            source: self.source,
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

    /// Feeds the models of the channels (the multi mode) whatever is drawn; off forgets them unless the cards per channel are on.
    pub fn set_collect_channels(&mut self, on: bool) {
        if self.collect && !on && !self.per_channel {
            self.channels.clear();
            self.auto_channels.clear();
            self.closed.clear();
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
    }

    /// Starts over with another format (all models).
    pub fn set_format(&mut self, format: ExchangeFormat) {
        self.main.set_format(format.clone());
        for m in self.channels.values_mut() {
            m.set_format(format.clone());
        }
        if let Some(a) = self.auto.as_mut() {
            a.set_format(format.clone());
        }
        for a in self.auto_channels.values_mut() {
            a.set_format(format.clone());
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
        self.main.push(channel, ch);
        if let Some(a) = self.auto.as_mut() {
            a.push(channel, ch);
        }
        if self.per_channel || self.collect {
            if !self.channels.contains_key(&channel) {
                // a station that came back on its frequency after its track was dropped keeps its card (RC-4)
                let inherited = self.freqs.get(&channel).copied().and_then(|f| {
                    self.closed
                        .iter()
                        .filter(|(c, _)| **c != channel)
                        .filter_map(|(c, _)| Some((*c, (self.freqs.get(c).copied()? - f).abs())))
                        .filter(|(c, d)| *d <= REOPEN_HZ && self.channels.contains_key(c))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(c, _)| c)
                });
                if let Some(old) = inherited {
                    if let Some(m) = self.channels.remove(&old) {
                        self.channels.insert(channel, m);
                    }
                    if let Some(a) = self.auto_channels.remove(&old) {
                        self.auto_channels.insert(channel, a);
                    }
                    self.closed.remove(&old);
                    self.freqs.remove(&old);
                    self.aliases.insert(old, channel);
                }
            }
            let main = &self.main;
            self.channels
                .entry(channel)
                .or_insert_with(|| main.fresh())
                .push(channel, ch);
            if let Some(a) = self.auto.as_ref() {
                self.auto_channels
                    .entry(channel)
                    .or_insert_with(|| a.fresh())
                    .push(channel, ch);
            }
            self.closed.remove(&channel);
        }
    }

    /// The key silence of `channel` in every model of the bank (T38.6, [`QsoModel::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.main.set_key_silence(channel, silence_s);
        for m in self.channels.values_mut() {
            m.set_key_silence(channel, silence_s);
        }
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
        self.main.tick(now_s);
        for m in self.channels.values_mut() {
            m.tick(now_s);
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
            self.closed.remove(&c);
            self.channels.remove(&c);
            self.auto_channels.remove(&c);
            self.freqs.remove(&c);
            self.aliases.retain(|old, new| *old != c && *new != c);
        }
    }

    /// How long ago (stream seconds) the channel closed, `None` while it is open or unknown: the card of a closed channel is
    /// drawn dimmed with its age.
    pub fn closed_for(&self, channel: u32) -> Option<f64> {
        self.closed.get(&channel).map(|t| (self.now_s - t).max(0.0))
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        self.main.end_channel(channel);
        if let Some(a) = self.auto.as_mut() {
            a.end_channel(channel);
        }
        if let Some(m) = self.channels.get_mut(&channel) {
            // the card of the channel keeps its station until it goes (the same station may come back on a new channel)
            m.flush_channel(channel);
            if let Some(a) = self.auto_channels.get_mut(&channel) {
                a.flush_channel(channel);
            }
            self.closed.insert(channel, self.now_s);
        }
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

    /// Forgets the CQ station, the addressee and the sender the text named (all models).
    pub fn forget_station(&mut self) {
        self.main.forget_station();
        for m in self.channels.values_mut() {
            m.forget_station();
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
    pub fn set_call_for(&mut self, call: &str, channel: u32) {
        self.main.set_call(call);
        if let Some(a) = self.auto.as_mut() {
            a.set_call_candidate(call);
        }
        if !self.per_channel && !self.collect {
            return;
        }
        let id = self.resolve(channel);
        if let Some(m) = self.channels.get_mut(&id) {
            m.set_call(call);
        }
        if let Some(a) = self.auto_channels.get_mut(&id) {
            a.set_call_candidate(call);
        }
    }

    /// The cards of the channels, in the order of their frequency (the lower channel first on equal frequencies). Empty while the
    /// switch is off.
    pub fn channel_cards(&self, zones: Option<&CtyTable>) -> Vec<ChannelCard> {
        if !self.per_channel {
            return Vec::new();
        }
        let automaton = self.engine == CardEngine::Automaton;
        let mut v: Vec<ChannelCard> = self
            .channels
            .iter()
            .map(|(c, m)| {
                let areas = match self.auto_channels.get(c) {
                    Some(a) if automaton => a.areas_old(),
                    _ => m.areas(zones),
                };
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

    /// The swap state of the main card, whichever engine is shown (the automaton's on `Automaton`, the old card's otherwise).
    fn main_swap(&self) -> SwapState {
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
        let cards = self.channel_cards(None);
        let c = self.selected_channel(&cards, chosen);
        match c.and_then(|c| self.auto_channels.get(&c)) {
            Some(a) if automaton => a.swap_state_old(),
            _ => c
                .and_then(|c| self.channels.get(&c))
                .map(QsoModel::swap_state)
                .unwrap_or_default(),
        }
    }

    /// Swaps the roles of the exchange of the card that is drawn (T38.19): the main model, or with the cards per channel the card
    /// of the channel the card shows (`chosen` is the operator's pick, `None` = the one that spoke last, as [`selected_channel`]).
    ///
    /// [`selected_channel`]: QsoBank::selected_channel
    pub fn swap_roles(&mut self, chosen: Option<u32>) {
        if !self.per_channel {
            self.main.swap_roles();
            if let Some(a) = self.auto.as_mut() {
                a.swap();
            }
            return;
        }
        let cards = self.channel_cards(None);
        if let Some(c) = self.selected_channel(&cards, chosen) {
            if let Some(m) = self.channels.get_mut(&c) {
                m.swap_roles();
            }
            if let Some(a) = self.auto_channels.get_mut(&c) {
                a.swap();
            }
        }
    }

    /// The two areas of the card that is shown: the old card's, or on the `Automaton` engine the automaton's (the same shape). The zone
    /// check is the old card's and is not applied to the automaton's areas (its zone notes come in B5).
    pub fn areas(&self, zones: Option<&CtyTable>) -> Areas {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.areas_old(),
            _ => self.main.areas(zones),
        }
    }

    /// The exchange now of the card that is shown (`None` before the first report); on the `Automaton` engine the automaton's.
    pub fn view(&self, zones: Option<&CtyTable>) -> Option<ExchangeView> {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.view_old(),
            _ => self.main.view(zones),
        }
    }

    /// The newest `n` finished exchanges of the card that is shown, oldest first; on the `Automaton` engine the automaton's list.
    pub fn previous(&self, n: usize, zones: Option<&CtyTable>) -> Vec<ExchangeView> {
        match (self.engine, self.auto.as_ref()) {
            (CardEngine::Automaton, Some(a)) => a.previous_old(n),
            _ => self.main.previous(n, zones),
        }
    }

    /// The newest `n` exchanges of one channel's card, oldest first (the list under the card follows the card, RU-7). The
    /// card of a channel that has none: the list is empty.
    pub fn channel_previous(
        &self,
        channel: u32,
        n: usize,
        zones: Option<&CtyTable>,
    ) -> Vec<ExchangeView> {
        if let (CardEngine::Automaton, Some(_)) = (self.engine, self.auto.as_ref()) {
            return self
                .auto_channels
                .get(&self.resolve(channel))
                .map(|a| a.previous_old(n))
                .unwrap_or_default();
        }
        self.channels
            .get(&self.resolve(channel))
            .map(|m| m.previous(n, zones))
            .unwrap_or_default()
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
        assert!(b.closed_for(1).is_some_and(|a| a < 5.0));
        b.tick(41.0 + CLOSED_KEEP_S + 1.0);
        assert!(b.channel_cards(None).is_empty());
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
}
