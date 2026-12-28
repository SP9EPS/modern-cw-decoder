//! Smart S&P and the queue "Next Best Station" (M50, T50.3 and T50.4): which station of the Radar to call first, in the order of the
//! operator's own preference, with the reasons for the order, and the three best proposals kept steady while the operator decides.
//!
//! The module reads the rows of the Radar ([`RadarRow`]) and nothing else: it changes nothing of the decoder, the cards, the log or the
//! radio, and sends nothing anywhere. The rules, the weights and the thresholds were written before the code in `docs/QUESTIONS.md`
//! (entry "T50.3 i T50.4: pomiar bazowy, wagi, reguły kolejki i progi przed kodem"); the rules of the page and of the program are this
//! code, so both editions agree.
//!
//! What the score is and is not:
//! - the points express the **preference of the operator** (own speed, strategy), not the chance of a contact;
//! - a fact (what the words said, what was measured) is kept apart from a supposition (a probable end is never a window);
//! - what is not measured gives no points and lowers the coverage; under [`MIN_COVERAGE`] there are no points at all (a weak conclusion is
//!   no conclusion);
//! - nothing here knows which stations were worked or which multipliers they give (T50.6 is struck out of M50).

use crate::radar::{Freshness, PhaseKind, RadarCall, RadarMode, RadarRow};
use crate::sender::without_portable_suffix;
use crate::station_grade::{S10_DB, S5_DB};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The version of the profile (weights and rules); it is in the JSON.
pub const VERSION: &str = "sap-1";
/// A finished CQ is a window to call in this long after its end (seconds). The measurement: the median of the gap from the end of a CQ to
/// the next transmission of the same station is 6,3 s, and another station answers after 1,7 s (`docs/QUESTIONS.md`).
pub const WINDOW_S: f64 = 8.0;
/// A station is a proposal while its newest reading is at most this old (seconds): the radar's "recent".
pub const PREPARE_S: f64 = crate::radar::RECENT_S;
/// A CQ that ended longer ago than this (seconds) and was not repeated is no proposal any more: in the measurement 99 % of the stations
/// that go on transmit again within 21,2 s of the end of a CQ (`docs/QUESTIONS.md`).
pub const CQ_STALE_S: f64 = 20.0;
/// Below this share of the weights with a measure no points are shown.
pub const MIN_COVERAGE: f32 = 0.4;
/// The queue shows this many proposals (apart from the pinned station).
pub const QUEUE_LEN: usize = 3;
/// The order of the queue may change at most once in this many seconds (a removal is not a change of order; a fill of an empty place starts the hold).
pub const HOLD_S: f64 = 4.0;
/// A station takes a place of the queue from another only with this many points more (or a better group).
pub const SWITCH_MARGIN: u32 = 10;
/// After an action of the operator the order of the queue stands still this many seconds.
pub const ACTION_FREEZE_S: f64 = 3.0;
/// A pinned station that is gone is shown as lost this many seconds.
pub const LOST_SHOW_S: f64 = 10.0;
/// The range of the own speed (WPM), as the limits of the Learn area.
pub const OWN_WPM_RANGE: (f32, f32) = (5.0, 60.0);
/// The default own speed: the middle level of M49.
pub const DEFAULT_OWN_WPM: f32 = 18.0;

/// What the operator wants from the proposals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// An easy contact: the speed close to the own one counts most after the phase (the default).
    Easy,
    /// A fast contact: the phase counts most.
    Fast,
    /// Little competition: a CQ repeated with no answer heard counts most.
    Quiet,
}

impl Strategy {
    /// The strategies in the order of the choice.
    pub const ALL: [Strategy; 3] = [Strategy::Easy, Strategy::Fast, Strategy::Quiet];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Easy => "easy",
            Strategy::Fast => "fast",
            Strategy::Quiet => "quiet",
        }
    }

    /// Parses a stored name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Strategy> {
        Strategy::ALL.into_iter().find(|x| x.as_str() == s)
    }

    /// The weights of the five components `(phase, tempo, quality, cq repeats, callsign)`.
    fn weights(self) -> [f32; 5] {
        match self {
            Strategy::Easy => [30.0, 20.0, 15.0, 15.0, 10.0],
            Strategy::Fast => [45.0, 15.0, 15.0, 5.0, 10.0],
            Strategy::Quiet => [25.0, 15.0, 15.0, 30.0, 10.0],
        }
    }
}

/// The preferences of the operator.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Profile {
    /// The own speed, WPM ([`OWN_WPM_RANGE`]).
    pub own_wpm: f32,
    /// The strategy.
    pub strategy: Strategy,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            own_wpm: DEFAULT_OWN_WPM,
            strategy: Strategy::Easy,
        }
    }
}

impl Profile {
    /// The profile with a speed that is not a number replaced by the default and the rest put into [`OWN_WPM_RANGE`].
    pub fn sanitized(self) -> Profile {
        let w = if self.own_wpm.is_finite() {
            self.own_wpm.clamp(OWN_WPM_RANGE.0, OWN_WPM_RANGE.1)
        } else {
            DEFAULT_OWN_WPM
        };
        Profile {
            own_wpm: w,
            strategy: self.strategy,
        }
    }
}

/// The group of a proposal: what the operator can do with the station now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// A CQ ended at most [`WINDOW_S`] ago (a fact): call now.
    Window,
    /// The CQ goes on or ended a little earlier, or the contact probably ends (a supposition): get ready.
    Prepare,
    /// An exchange, a request to repeat, no phase: watch.
    Watch,
}

impl Group {
    /// The shape that goes with the colour of the group in every place it is drawn (M66, T66.2): the colour is never the only carrier.
    /// A filled circle for the window, a half-filled one for the preparation, an empty one for watching.
    pub const fn glyph(self) -> char {
        match self {
            Group::Window => '\u{25CF}',
            Group::Prepare => '\u{25D0}',
            Group::Watch => '\u{25CB}',
        }
    }
}

/// The shape of a station that is outside the scoring (a closed channel, no evidence): a dash, so that it is not taken for a group.
pub const OUTSIDE_GLYPH: char = '\u{2013}';

/// The five components of the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Component {
    /// The phase of the newest transmission.
    Phase,
    /// The speed against the own one (CW).
    Tempo,
    /// The level of the signal and how doubtful the text is.
    Quality,
    /// The CQ repeated.
    CqRepeat,
    /// How sure the callsign is.
    Call,
}

/// One component that applies: its weight and its value (0 to 1), `None` when there is no measure of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Part {
    /// Which.
    pub component: Component,
    /// The weight of the strategy.
    pub weight: f32,
    /// The value, `None` without a measure.
    pub value: Option<f32>,
}

/// What a reason says; the words are the languages' (`sap_r_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    /// The CQ has just ended (a fact).
    CqEnded,
    /// The CQ goes on now (a fact).
    CqGoing,
    /// The contact probably ends (a supposition).
    Ending,
    /// An exchange is going on (a fact).
    Exchange,
    /// The station asks for a repeat (a fact).
    Repeat,
    /// The speed is close to the own one (value: WPM).
    TempoOk,
    /// The speed is above the own one (value: WPM).
    TempoFast,
    /// The speed is well below the own one (value: WPM).
    TempoSlow,
    /// A strong signal (value: dB).
    Strong,
    /// A weak signal (value: dB).
    Weak,
    /// The text reads clean (RTTY has no level).
    TextClean,
    /// The CQ was repeated (value: how many times) and no exchange was heard.
    CqRepeat,
    /// The callsign is sure.
    CallSure,
    /// The callsign is not sure.
    CallUnsure,
    /// No callsign yet.
    CallNone,
    /// A part of the text is doubtful (value: how many signs).
    Doubt,
    /// Too few measures for points.
    NoData,
}

/// A reason with its number and whether it is a fact (a measure or what the words said) or a supposition.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Reason {
    /// What it says.
    pub kind: ReasonKind,
    /// The number it carries, if any.
    pub value: Option<f32>,
    /// A fact (`true`) or a supposition.
    pub fact: bool,
}

/// Why a row is outside the scoring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outside {
    /// Worked already on this band in this mode (N1MM, FUNC2.4).
    Worked,
    /// It is the operator's own callsign (T67.46a).
    Own,
    /// The channel closed.
    Closed,
    /// The newest reading is older than [`PREPARE_S`].
    Old,
    /// No session is receiving.
    Stopped,
}

/// The score of one row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Score {
    /// The channel of the row.
    pub channel: u32,
    /// Why the row is not scored, `None` when it is.
    pub outside: Option<Outside>,
    /// The group.
    pub group: Group,
    /// While the group is [`Group::Window`]: the whole seconds left of the window ([`WINDOW_S`] less the age of the reading, rounded up, at
    /// least 1); `None` in the other groups (T50.10, P1: the time is shown, the window itself is the measurement and is not changed).
    pub window_left_s: Option<u32>,
    /// Whether the station can be called, in the words of the card of the next stations (FUNC2.9).
    pub free: crate::chase::Free,
    /// The points 0 to 100, `None` outside the scoring or under [`MIN_COVERAGE`].
    pub points: Option<u32>,
    /// The share of the weights with a measure, 0 to 1.
    pub coverage: f32,
    /// The components that apply with their values.
    pub parts: Vec<Part>,
    /// The two reasons with the largest contribution.
    pub reasons: Vec<Reason>,
    /// What to keep in mind: the doubts and the facts that speak against.
    pub caveats: Vec<Reason>,
}

impl Score {
    /// Whether the station can be a proposal of the queue: scored, with points, and in the group window or prepare.
    pub fn is_candidate(&self) -> bool {
        self.outside.is_none() && self.points.is_some() && self.group != Group::Watch
    }
}

/// The value of the speed `r` against the own speed `w` (0 to 1): full from 0,8 w to 1,1 w, down to nothing at 1,4 w and at 0,5 w.
pub fn tempo_value(r: f32, w: f32) -> f32 {
    let x = r / w.max(1.0);
    if (0.8..=1.1).contains(&x) {
        1.0
    } else if x > 1.1 {
        ((1.4 - x) / 0.3).clamp(0.0, 1.0)
    } else {
        ((x - 0.5) / 0.3).clamp(0.0, 1.0)
    }
}

/// The value of the level `snr` (dB, the radar's first measure): 1 from [`S5_DB`], 0,7 from [`S10_DB`], down to nothing at 4 dB.
pub fn level_value(snr: f32) -> f32 {
    if snr >= S5_DB {
        1.0
    } else if snr >= S10_DB {
        0.7
    } else {
        (0.7 * (snr - 4.0) / (S10_DB - 4.0)).clamp(0.0, 0.7)
    }
}

/// Whether the own speed is a setting that matters now (T50.10, P4): the speed counts for CW rows only, so with the RTTY receiver on and no
/// CW row in the list ("Band" mode mixes them) the card does not ask for it.
pub fn own_tempo_applies(rows: &[RadarRow], rtty_receiver: bool) -> bool {
    !rtty_receiver || rows.iter().any(|r| r.mode == RadarMode::Cw)
}

/// The group of a row (its phase and the time since the newest reading).
fn group_of(row: &RadarRow) -> Group {
    let Some(p) = &row.phase else {
        return Group::Watch;
    };
    let age = row.age_s.unwrap_or(f64::INFINITY);
    match p.kind {
        PhaseKind::Cq if p.ongoing => Group::Prepare,
        PhaseKind::Cq if age <= WINDOW_S => Group::Window,
        PhaseKind::Cq if age <= CQ_STALE_S => Group::Prepare,
        PhaseKind::Closing if age <= CQ_STALE_S => Group::Prepare,
        _ => Group::Watch,
    }
}

/// The whole seconds left of the window to call of a row in `group` (`None` outside [`Group::Window`]).
fn window_left(row: &RadarRow, group: Group) -> Option<u32> {
    if group != Group::Window {
        return None;
    }
    let age = row.age_s.unwrap_or(WINDOW_S);
    Some((WINDOW_S - age).ceil().max(1.0) as u32)
}

/// Scores one row for a profile.
pub fn score_row(row: &RadarRow, profile: &Profile) -> Score {
    let profile = profile.sanitized();
    let w = profile.strategy.weights();
    let group = group_of(row);
    let outside = if row.closed_for_s.is_some() {
        Some(Outside::Closed)
    } else {
        match row.freshness {
            Freshness::Live | Freshness::Recent => None,
            Freshness::Old => Some(Outside::Old),
            Freshness::Stopped => Some(Outside::Stopped),
        }
    };
    let mut score = Score {
        channel: row.channel,
        outside,
        group,
        window_left_s: window_left(row, group),
        free: free_of_row(row),
        points: None,
        coverage: 0.0,
        parts: Vec::new(),
        reasons: Vec::new(),
        caveats: Vec::new(),
    };
    if outside.is_some() {
        return score;
    }
    let cq = row.phase.as_ref().is_some_and(|p| p.kind == PhaseKind::Cq);
    // the phase
    let phase_v = row.phase.as_ref().map(|p| match p.kind {
        PhaseKind::Cq if p.ongoing => 0.5,
        PhaseKind::Cq if group == Group::Window => 1.0,
        PhaseKind::Cq => 0.3,
        PhaseKind::Closing if p.ongoing => 0.6,
        PhaseKind::Closing => 0.8,
        PhaseKind::Repeat => 0.2,
        PhaseKind::Exchange => 0.0,
    });
    score.parts.push(Part {
        component: Component::Phase,
        weight: w[0],
        value: phase_v,
    });
    // the speed (CW only: the RTTY receiver is one, with the baud rate and the shift of the settings)
    if row.mode == RadarMode::Cw {
        score.parts.push(Part {
            component: Component::Tempo,
            weight: w[1],
            value: speed_of(row).map(|r| tempo_value(r, profile.own_wpm)),
        });
    }
    // the quality: the level (CW) times how clean the text is
    let clean = row
        .doubt
        .map(|d| 1.0 - d.unsure as f32 / (d.of.max(1)) as f32);
    let level = match row.mode {
        RadarMode::Cw => row.snr_db.map(level_value),
        RadarMode::Rtty => None,
    };
    let quality = match (level, clean) {
        (Some(l), Some(c)) => Some(l * c),
        (Some(l), None) => Some(l),
        (None, Some(c)) if row.mode == RadarMode::Rtty => Some(c),
        _ => None,
    };
    score.parts.push(Part {
        component: Component::Quality,
        weight: w[2],
        value: quality,
    });
    // the repeated CQ (only while the newest transmission is a CQ)
    if cq {
        score.parts.push(Part {
            component: Component::CqRepeat,
            weight: w[3],
            value: Some(row.cq_count.min(4) as f32 / 4.0),
        });
    }
    // the callsign
    score.parts.push(Part {
        component: Component::Call,
        weight: w[4],
        value: Some(match &row.call {
            Some(c) if !c.uncertain && c.in_book => 1.0,
            Some(c) if !c.uncertain => 0.8,
            Some(_) => 0.3,
            None => 0.0,
        }),
    });
    let total: f32 = score.parts.iter().map(|p| p.weight).sum();
    let measured: f32 = score
        .parts
        .iter()
        .filter(|p| p.value.is_some())
        .map(|p| p.weight)
        .sum();
    let sum: f32 = score
        .parts
        .iter()
        .map(|p| p.weight * p.value.unwrap_or(0.0))
        .sum();
    score.coverage = if total > 0.0 { measured / total } else { 0.0 };
    if total > 0.0 && score.coverage >= MIN_COVERAGE {
        score.points = Some((100.0 * sum / total).round() as u32);
    }
    // the reasons: the two components that gave most (a value from 0,5)
    let mut ranked: Vec<(f32, &Part)> = score
        .parts
        .iter()
        .filter_map(|p| p.value.filter(|v| *v >= 0.5).map(|v| (p.weight * v, p)))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, p) in ranked.iter().take(2) {
        if let Some(r) = reason_of(p.component, row, group) {
            score.reasons.push(r);
        }
    }
    score.caveats = caveats_of(row, &score, &profile);
    score
}

/// Whether the station of a row can be called now: the phase of its newest transmission against its age.
fn free_of_row(row: &RadarRow) -> crate::chase::Free {
    let phase = row.phase.as_ref().map(|p| crate::chase::PhaseSeen {
        kind: p.kind,
        ongoing: p.ongoing,
        age_s: row.age_s.unwrap_or(f64::INFINITY),
        cq_count: row.cq_count,
    });
    crate::chase::free_of(phase.as_ref())
}

/// The positive reason of a component.
fn reason_of(c: Component, row: &RadarRow, group: Group) -> Option<Reason> {
    let fact = |kind, value| {
        Some(Reason {
            kind,
            value,
            fact: true,
        })
    };
    match c {
        Component::Phase => match row.phase.as_ref()?.kind {
            PhaseKind::Cq if group == Group::Window => fact(ReasonKind::CqEnded, None),
            PhaseKind::Cq => fact(ReasonKind::CqGoing, None),
            PhaseKind::Closing => Some(Reason {
                kind: ReasonKind::Ending,
                value: None,
                fact: false,
            }),
            _ => None,
        },
        Component::Tempo => fact(ReasonKind::TempoOk, speed_of(row)),
        Component::Quality => match row.snr_db {
            Some(s) if row.mode == RadarMode::Cw => fact(ReasonKind::Strong, Some(s)),
            _ => fact(ReasonKind::TextClean, None),
        },
        Component::CqRepeat => fact(ReasonKind::CqRepeat, Some(row.cq_count as f32)),
        // the second opinion may read another one
        Component::Call if row.first_call => None,
        Component::Call => fact(ReasonKind::CallSure, None),
    }
}

/// The speed the points count: the one there is, or the last one there was, so that a station does not leave the queue for the moment in which its
/// letters do not fit its keying (T67.33f).
fn speed_of(row: &RadarRow) -> Option<f32> {
    row.wpm.or(row.last_wpm)
}

/// What speaks against the station or leaves it open.
fn caveats_of(row: &RadarRow, score: &Score, profile: &Profile) -> Vec<Reason> {
    let mut out = Vec::new();
    let mut push = |kind, value: Option<f32>| {
        out.push(Reason {
            kind,
            value,
            fact: true,
        })
    };
    match row.phase.as_ref().map(|p| p.kind) {
        Some(PhaseKind::Exchange) => push(ReasonKind::Exchange, None),
        Some(PhaseKind::Repeat) => push(ReasonKind::Repeat, None),
        _ => {}
    }
    if row.mode == RadarMode::Cw {
        if let Some(r) = speed_of(row) {
            let x = r / profile.own_wpm.max(1.0);
            if x > 1.25 {
                push(ReasonKind::TempoFast, Some(r));
            } else if x < 0.65 {
                push(ReasonKind::TempoSlow, Some(r));
            }
        }
        if row.snr_db.is_some_and(|s| s < S10_DB) {
            push(ReasonKind::Weak, row.snr_db);
        }
    }
    // a transmission that is still being keyed may be keying its callsign right now: the quote of the row already shows the word the tracker
    // reads one pause later, and "no callsign" next to a quote that holds one is wrong in the eye of the operator (T57.6)
    let keying = row.phase.as_ref().is_some_and(|p| p.ongoing);
    match &row.call {
        None if keying => {}
        None => push(ReasonKind::CallNone, None),
        Some(c) if c.uncertain => push(ReasonKind::CallUnsure, None),
        _ => {}
    }
    if let Some(d) = row.doubt.filter(|d| d.unsure > 0) {
        push(ReasonKind::Doubt, Some(d.unsure as f32));
    }
    if score.points.is_none() {
        push(ReasonKind::NoData, None);
    }
    out
}

/// The scores of the rows (in the order of the rows).
pub fn score_rows(rows: &[RadarRow], profile: &Profile) -> Vec<Score> {
    rows.iter().map(|r| score_row(r, profile)).collect()
}

/// A track this near the tone of the station the radio is on (Hz) is that station.
pub const HERE_HZ: f64 = 50.0;
/// A station that was not where it should be comes back with a CQ that ends later than this after the radio left (seconds): the one that is
/// on now is of the station that is there instead.
pub const GONE_CQ_S: f64 = 10.0;
/// A station the radio left comes back after this time, seconds.
pub const POSTPONE_S: f64 = crate::chase::POSTPONE_S;

/// Keys from here up are not channels of the Radar: they are of stations another receiver hears (the SDR in the background, FUNC2.12), so a new
/// epoch of the Radar does not end them.
pub const LASTING_KEYS: u32 = 0x8000_0000;

/// A station that goes over between the Radar and the other receiver, or gets a new key there, is known by its callsign for this long
/// (seconds): the pin and the skip go with it.
pub const CROSS_KEEP_S: f64 = 10.0;

/// The two receivers date the end of the same CQ this far apart (seconds): it does not bring a skipped station back.
const CROSS_CQ_S: f64 = 2.0;

/// Whether the key outlives an epoch of the Radar (see [`LASTING_KEYS`]).
pub fn is_lasting(key: u32) -> bool {
    key >= LASTING_KEYS
}

/// One station as the queue sees it: the queue knows nothing of where the order comes from (the rows of the Radar here, the targets of
/// [`crate::chase`] there), so both have the same places, the same hold and the same actions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueueItem {
    /// The key of the station: the channel of the Radar row, or the number of the target.
    pub channel: u32,
    /// The class of the proposal, the smaller the better; the points decide only within a class.
    pub tier: u8,
    /// The points, more is better.
    pub points: u32,
    /// Whether the station is a proposal now.
    pub candidate: bool,
    /// The time written down when the operator leaves the station out (`None`: the time of the action).
    pub skip_t: Option<f64>,
    /// The station left out comes back when this time is later than the one written down (a new CQ, a new spot).
    pub wake_t: Option<f64>,
}

/// The sort key of a candidate: the better class first, then the points.
fn key(s: &QueueItem) -> (u8, std::cmp::Reverse<u32>) {
    (s.tier, std::cmp::Reverse(s.points))
}

/// Whether `a` is a proposal that beats `b` by the margin of the queue: a better class or [`SWITCH_MARGIN`] points more.
fn beats(a: &QueueItem, b: &QueueItem) -> bool {
    a.tier < b.tier || (a.tier == b.tier && a.points >= b.points + SWITCH_MARGIN)
}

/// What an action of the operator asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// The next place of the queue becomes the choice.
    Next,
    /// Pin the station, or let it go when it is pinned.
    TogglePin,
    /// Leave the station out until its next CQ.
    Skip,
    /// Undoes the last choice: the station skipped just now comes back, else the previous choice, when it is still a proposal.
    Back,
    /// The station is the one to listen to (the caller tunes the sound).
    Listen,
    /// The station is chosen (a click on its place).
    Select,
    /// A station that was left out may come back (a click on it).
    Restore,
}

/// An action with the key of the row it was meant for, taken when the key was pressed (the epoch and the channel): it is done to that
/// station or not at all. `channel: None` is the current choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    /// What.
    pub kind: ActionKind,
    /// The epoch of the radar the key was taken in.
    pub epoch: u32,
    /// The station, `None` for the current choice.
    pub channel: Option<u32>,
}

/// What came of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Done.
    Applied,
    /// Not done: the key is old (another epoch, the station is not a proposal any more) or there is nothing to do.
    Cancelled,
    /// Done, and the caller is to tune the sound to this channel.
    Listen(u32),
}

/// The queue as the pages and the program draw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct QueueView {
    /// The epoch of the radar.
    pub epoch: u32,
    /// The pinned station.
    pub pinned: Option<u32>,
    /// The pinned station that is gone, shown for [`LOST_SHOW_S`] seconds.
    pub lost: Option<u32>,
    /// The proposals, best first (at most [`QUEUE_LEN`]), without the pinned one.
    pub slots: Vec<u32>,
    /// The current choice (the pinned station, a proposal or none).
    pub selected: Option<u32>,
    /// A previous choice can be returned to, or a station that was left out.
    pub can_back: bool,
    /// The stations left out for a while, the newest last (FUNC2.9).
    pub away: Vec<AwayView>,
    /// The station the radio was tuned to from the queue: no proposal while the radio is on it (FUNC2.9; the program only).
    pub here: Option<u32>,
}

/// A station that was left out, as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AwayView {
    /// Its key.
    pub channel: u32,
    /// The whole seconds until it comes back; `None`: with its next CQ.
    pub left_s: Option<u32>,
}

/// A station left out of the queue.
#[derive(Clone, Debug, PartialEq)]
struct Away {
    /// Its track; `None` while it has none in this epoch of the radar.
    channel: Option<u32>,
    /// Its callsign, empty when it is not known: a station that comes back as a new track is found by it.
    call: String,
    back: Back,
    /// It was left out until its next CQ under a key it does not have any more: since when (it waits [`CROSS_KEEP_S`] for another one).
    gone_s: Option<f64>,
}

/// The station the radio is on.
#[derive(Clone, Debug, PartialEq)]
struct Here {
    /// Its track; `None` in another epoch of the radar.
    channel: Option<u32>,
    /// The tone it is heard at, Hz.
    tone_hz: f64,
    /// Its callsign, empty when it is not known.
    call: String,
}

/// What brings a station back that was left out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Back {
    /// A CQ that ends after this time.
    Cq(f64),
    /// This time.
    At(f64),
}

impl QueueView {
    /// The mark of a station in the queue: `P` for the pinned one, `1`..`3` for a place (`None`: not in the queue).
    pub fn tag(&self, channel: u32) -> Option<String> {
        if self.pinned == Some(channel) {
            return Some("P".to_string());
        }
        self.slots
            .iter()
            .position(|&c| c == channel)
            .map(|i| (i + 1).to_string())
    }

    /// The place of a station in the lists of the Radar card: the pinned one, the places 1 to 3, then all the others (`queueRank` of
    /// `web/radar.js` is the twin).
    pub fn rank(&self, channel: u32) -> usize {
        if self.pinned == Some(channel) {
            return 0;
        }
        self.slots
            .iter()
            .position(|&c| c == channel)
            .map_or(usize::MAX, |i| i + 1)
    }

    /// The station the compact bar names as the next one (T50.10, P5): the current choice, else the pinned station, else the first
    /// proposal; `None` while the queue is empty.
    pub fn next_station(&self) -> Option<u32> {
        self.selected
            .or(self.pinned)
            .or(self.slots.first().copied())
    }
}

/// The queue of the best stations: three places, a pinned station apart, rules that keep the order steady.
#[derive(Clone, Debug, Default)]
pub struct NextQueue {
    epoch: u32,
    slots: Vec<u32>,
    changed_at: f64,
    freeze_until: f64,
    pinned: Option<u32>,
    lost: Option<(u32, f64)>,
    /// The key, the callsign and the last time of the pinned station, for its change of the receiver ([`CROSS_KEEP_S`]).
    pin_call: Option<(u32, String, f64)>,
    selected: Option<u32>,
    previous: Option<u32>,
    /// The station the last action skipped: `Back` undoes that first.
    skipped: Option<u32>,
    /// The stations left out, the newest last.
    away: Vec<Away>,
    /// The station the radio is on.
    here: Option<Here>,
    /// The time of the last update.
    now_s: f64,
    /// The stations of the last update and the time a skip of each writes down.
    alive: BTreeMap<u32, Option<f64>>,
    /// The channels that are proposals right now (candidates of the last update).
    candidates: BTreeSet<u32>,
    /// The stations that would be proposals if they were not left out: `Back` brings only these back.
    ready: BTreeSet<u32>,
}

impl NextQueue {
    /// An empty queue.
    pub fn new() -> Self {
        NextQueue::default()
    }

    /// Works the queue out again for the rows and scores at stream time `now_s` in `epoch` of the radar.
    pub fn update(&mut self, now_s: f64, epoch: u32, rows: &[RadarRow], scores: &[Score]) {
        let by: BTreeMap<u32, &Score> = scores.iter().map(|s| (s.channel, s)).collect();
        let items: Vec<QueueItem> = rows
            .iter()
            .map(|r| {
                let s = by.get(&r.channel);
                let phase = r.phase.as_ref();
                QueueItem {
                    channel: r.channel,
                    tier: s.map_or(Group::Watch, |s| s.group) as u8,
                    points: s.and_then(|s| s.points).unwrap_or(0),
                    candidate: s.is_some_and(|s| s.is_candidate()),
                    skip_t: phase.map(|p| p.t_end),
                    wake_t: phase.filter(|p| p.kind == PhaseKind::Cq).map(|p| p.t_end),
                }
            })
            .collect();
        self.enter(now_s, epoch);
        // a pin is not kept on a station that was worked
        let worked = |c: u32| {
            by.get(&c)
                .is_some_and(|s| s.outside == Some(Outside::Worked))
        };
        if self.pinned.is_some_and(worked) {
            self.pinned = None;
            self.pin_call = None;
        }
        self.follow(rows);
        self.cross(now_s, rows);
        // the station the radio is on can come back as a new track
        let mut items = items;
        if let Some(h) = &self.here {
            // right after a tuning the rows still have the tones from before it: another station could stand at this tone
            let row = rows.iter().find(|r| Some(r.channel) == h.channel);
            let moved = row.is_none_or(|r| {
                r.closed_for_s.is_some() || (r.freq_hz - h.tone_hz).abs() <= HERE_HZ
            });
            for (i, r) in items.iter_mut().zip(rows) {
                i.candidate &= !moved || (r.freq_hz - h.tone_hz).abs() > HERE_HZ;
            }
        }
        self.update_items(now_s, epoch, &items);
    }

    /// A new epoch of the radar starts the queue over. The radio has not moved for that: where it is and who was left out for a time stay
    /// known by the callsign, unless the time of the stream went back (another reception).
    fn enter(&mut self, now_s: f64, epoch: u32) {
        if epoch == self.epoch {
            return;
        }
        let old = std::mem::take(self);
        self.epoch = epoch;
        if now_s < old.now_s {
            return;
        }
        let stays = |c: &u32| is_lasting(*c);
        self.here = old.here.map(|h| Here {
            channel: h.channel.filter(stays),
            ..h
        });
        self.slots = old.slots;
        self.slots.retain(stays);
        if !self.slots.is_empty() {
            // the order is held on, too
            self.changed_at = old.changed_at;
            self.freeze_until = old.freeze_until;
        }
        self.pin_call = old.pin_call.filter(|p| is_lasting(p.0));
        self.pinned = old.pinned.filter(stays);
        self.selected = old.selected.filter(stays);
        self.away = old.away;
        self.away.retain(|a| {
            a.channel.is_some_and(is_lasting) || matches!(a.back, Back::At(_)) && !a.call.is_empty()
        });
        for a in &mut self.away {
            a.channel = a.channel.filter(stays);
        }
    }

    /// Finds the stations that the radio is on or was on among the rows again: a track that closed and opened anew has another key.
    fn follow(&mut self, rows: &[RadarRow]) {
        let open = |c: Option<u32>| {
            rows.iter()
                .any(|r| Some(r.channel) == c && r.closed_for_s.is_none())
        };
        if let Some(h) = &mut self.here {
            let row = rows.iter().find(|r| Some(r.channel) == h.channel);
            if let (true, Some(c)) = (h.call.is_empty(), row.and_then(|r| r.call.as_ref())) {
                h.call = c.text.clone();
            }
        }
        for a in &mut self.away {
            if a.call.is_empty() || !matches!(a.back, Back::At(_)) || open(a.channel) {
                continue;
            }
            let same = |r: &&RadarRow| {
                r.closed_for_s.is_none() && r.call.as_ref().is_some_and(|c| c.text == a.call)
            };
            if let Some(r) = rows.iter().find(same) {
                a.channel = Some(r.channel);
            }
        }
    }

    /// A pinned or skipped station that one receiver lost and the other one hears, or that has a new key there, is still that station: the
    /// pin and the skip go to its new row. Without a second receiver no key is lasting and nothing happens here.
    fn cross(&mut self, now_s: f64, rows: &[RadarRow]) {
        let open = |c: u32| {
            rows.iter()
                .any(|r| r.channel == c && r.closed_for_s.is_none())
        };
        let other = |c: u32, call: &str| {
            rows.iter()
                .find(|r| {
                    r.channel != c
                        && (is_lasting(r.channel) || is_lasting(c))
                        && r.closed_for_s.is_none()
                        && r.call.as_ref().is_some_and(|x| x.text == call)
                })
                .map(|r| r.channel)
        };
        if let Some(p) = self.pinned {
            let row = rows.iter().find(|r| r.channel == p);
            if let Some(c) = row.and_then(|r| r.call.as_ref()) {
                self.pin_call = Some((p, c.text.clone(), now_s));
            } else if self.pin_call.as_ref().is_some_and(|x| x.0 != p) {
                self.pin_call = None;
            }
        }
        if let Some((c, call, t)) = self.pin_call.clone() {
            let mine = self.pinned == Some(c) || self.pinned.is_none();
            if !mine || now_s - t > CROSS_KEEP_S {
                self.pin_call = None;
            } else if !open(c) {
                if let Some(n) = other(c, &call) {
                    if self.selected == self.pinned {
                        self.selected = None;
                    }
                    self.slots.retain(|x| *x != n);
                    self.pinned = Some(n);
                    self.lost = None;
                    self.pin_call = Some((n, call, now_s));
                }
            }
        }
        for a in &mut self.away {
            let (Back::Cq(t), Some(c)) = (a.back, a.channel) else {
                continue;
            };
            if let Some(x) = rows
                .iter()
                .find(|r| r.channel == c)
                .and_then(|r| r.call.as_ref())
            {
                a.call.clone_from(&x.text);
            }
            if a.call.is_empty() || open(c) {
                continue;
            }
            if let Some(n) = other(c, &a.call) {
                a.channel = Some(n);
                if self.skipped == Some(c) {
                    self.skipped = Some(n);
                }
                a.back = Back::Cq(t + CROSS_CQ_S);
            }
        }
    }

    /// Works the queue out again for any list of stations (one entry per key) at time `now_s` in `epoch`.
    pub fn update_items(&mut self, now_s: f64, epoch: u32, items: &[QueueItem]) {
        self.enter(now_s, epoch);
        self.alive = items.iter().map(|i| (i.channel, i.skip_t)).collect();
        let by: BTreeMap<u32, &QueueItem> = items.iter().map(|i| (i.channel, i)).collect();
        // a station left out comes back with its next CQ
        self.now_s = now_s;
        self.away.retain_mut(|a| match a.back {
            Back::Cq(t_skip) => match a.channel.and_then(|c| by.get(&c)) {
                Some(i) => {
                    a.gone_s = None;
                    !i.wake_t.is_some_and(|t| t > t_skip)
                }
                // a station of the other receiver can come back under another key
                None => {
                    !a.call.is_empty()
                        && a.channel.is_some_and(is_lasting)
                        && now_s - *a.gone_s.get_or_insert(now_s) <= CROSS_KEEP_S
                }
            },
            // it keeps its time also while it has no row: a closed track goes before that
            Back::At(t) => now_s < t,
        });
        // the pinned station that is gone is shown as lost for a while
        if let Some(p) = self.pinned {
            if !self.alive.contains_key(&p) {
                self.lost = Some((p, now_s));
                self.pinned = None;
            }
        }
        if self.lost.is_some_and(|(_, t)| now_s - t > LOST_SHOW_S) {
            self.lost = None;
        }
        self.candidates = items
            .iter()
            .filter(|s| {
                s.candidate
                    && Some(s.channel) != self.pinned
                    && !self.is_away(s.channel)
                    && self.here_channel() != Some(s.channel)
            })
            .map(|s| s.channel)
            .collect();
        self.ready = items
            .iter()
            .filter(|s| s.candidate)
            .map(|s| s.channel)
            .collect();
        // what no longer is a proposal goes at once
        let keep: Vec<u32> = self
            .slots
            .iter()
            .copied()
            .filter(|c| self.candidates.contains(c))
            .collect();
        self.slots = keep;
        // an empty place is filled at once, best first
        let mut free: Vec<&QueueItem> = items
            .iter()
            .filter(|s| self.candidates.contains(&s.channel) && !self.slots.contains(&s.channel))
            .collect();
        free.sort_by(|a, b| key(a).cmp(&key(b)).then(a.channel.cmp(&b.channel)));
        for s in &free {
            if self.slots.len() < QUEUE_LEN {
                self.slots.push(s.channel);
                // what has just come in is not moved at once either
                self.changed_at = now_s;
            }
        }
        // a change of the order or of the places only after the hold, and not just after an action
        if now_s >= self.freeze_until {
            let mut changed = false;
            // an outsider that beats the weakest place by the margin takes it
            let mut outsiders: Vec<&QueueItem> = free
                .iter()
                .copied()
                .filter(|s| !self.slots.contains(&s.channel))
                .collect();
            outsiders.sort_by(|a, b| key(a).cmp(&key(b)).then(a.channel.cmp(&b.channel)));
            if let Some(o) = outsiders.first() {
                let worst = self
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| by.get(c).map(|s| (i, *s)))
                    .max_by(|a, b| key(a.1).cmp(&key(b.1)));
                if let Some((i, w)) = worst {
                    if self.slots.len() >= QUEUE_LEN && beats(o, w) {
                        self.slots[i] = o.channel;
                        changed = true;
                    }
                }
            }
            // a neighbour that beats the one before it by the margin goes up, but only after the hold
            if now_s - self.changed_at >= HOLD_S {
                for i in 1..self.slots.len() {
                    if let (Some(a), Some(b)) = (by.get(&self.slots[i - 1]), by.get(&self.slots[i]))
                    {
                        if beats(b, a) {
                            self.slots.swap(i - 1, i);
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                self.changed_at = now_s;
            }
        }
        if self.selected.is_some_and(|c| !self.in_queue(c)) {
            self.selected = None;
        }
        if self.previous.is_some_and(|c| !self.alive.contains_key(&c)) {
            self.previous = None;
        }
    }

    fn is_away(&self, c: u32) -> bool {
        self.away.iter().any(|a| a.channel == Some(c))
    }

    fn here_channel(&self) -> Option<u32> {
        self.here.as_ref().and_then(|h| h.channel)
    }

    /// Takes a station out of its place and writes down what brings it back.
    fn send_away(&mut self, channel: Option<u32>, call: String, back: Back) {
        if channel.is_none() && call.is_empty() {
            return;
        }
        self.away
            .retain(|a| channel.is_none() || a.channel != channel);
        self.away.push(Away {
            channel,
            call,
            back,
            gone_s: None,
        });
        self.slots.retain(|x| Some(*x) != channel);
        if self.selected.is_some() && self.selected == channel {
            self.selected = None;
        }
    }

    /// Gives a station that was left out a place again, the last one when all are taken: a click that nothing follows looks like a fault. The
    /// rules of the queue go on from there.
    fn bring_back(&mut self, c: u32) {
        self.away.retain(|x| x.channel != Some(c));
        if self.in_queue(c) {
            return;
        }
        if self.slots.len() >= QUEUE_LEN {
            let at = self.slots.iter().rposition(|x| Some(*x) != self.selected);
            if let Some(i) = at {
                self.slots.remove(i);
            }
        }
        self.slots.push(c);
    }

    /// The radio was tuned to a station from the queue and hears it at `tone_hz`: it is no proposal any more, a pinned one neither, so that
    /// the next press of the key goes on (FUNC2.9). `call` is its callsign, empty without one. The channel of another epoch says nothing: then
    /// the tone alone keeps it out.
    pub fn set_here(&mut self, epoch: u32, channel: u32, tone_hz: f64, call: &str) {
        let call = call.to_string();
        // the operator went on: the skip is not the last step any more
        self.skipped = None;
        self.away
            .retain(|a| call.is_empty() || a.call != call || matches!(a.back, Back::Cq(_)));
        if epoch != self.epoch && !is_lasting(channel) {
            self.here = Some(Here {
                channel: None,
                tone_hz,
                call,
            });
            return;
        }
        self.here = Some(Here {
            channel: Some(channel),
            tone_hz,
            call,
        });
        self.away.retain(|a| a.channel != Some(channel));
        self.slots.retain(|x| *x != channel);
        for x in [&mut self.pinned, &mut self.selected, &mut self.previous] {
            if *x == Some(channel) {
                *x = None;
            }
        }
    }

    /// The radio left the station it was on: left out for a while, else two unworked multipliers would send the key to and fro. `gone` when
    /// the check did not find it there: it comes back with a CQ that ends later than now by [`GONE_CQ_S`], not after [`POSTPONE_S`].
    pub fn leave_here(&mut self, now_s: f64, gone: bool) {
        if let Some(h) = self.here.take() {
            let back = if gone {
                Back::Cq(now_s + GONE_CQ_S)
            } else {
                Back::At(now_s + POSTPONE_S)
            };
            self.send_away(h.channel, h.call, back);
        }
    }

    /// Nothing is known any more of where the radio is (the reception stopped): nobody is left out for it.
    pub fn forget_here(&mut self) {
        self.here = None;
    }

    /// Takes back the queue from before a new epoch, with that epoch: its places, its choice and who was left out. What the operator chose or pinned since
    /// then stays, and so does where the radio is.
    fn take_back(&mut self, old: NextQueue) {
        let since = std::mem::replace(self, old);
        self.now_s = self.now_s.max(since.now_s);
        self.freeze_until = self.freeze_until.max(since.freeze_until);
        self.selected = since.selected.or(self.selected);
        if since.pinned.is_some() {
            (self.pinned, self.pin_call) = (since.pinned, since.pin_call);
        }
        let same = |a: &Here, b: &Here| a.tone_hz == b.tone_hz && a.call == b.call;
        let stays = since.here.as_ref().zip(self.here.as_ref());
        if !stays.is_some_and(|(a, b)| same(a, b)) {
            self.here = since.here;
        }
        for a in since.away {
            if !self
                .away
                .iter()
                .any(|b| a.back == b.back && a.call == b.call)
            {
                self.away.push(a);
            }
        }
        let here = self.here_channel();
        for x in [&mut self.pinned, &mut self.selected, &mut self.previous] {
            x.take_if(|c| here == Some(*c));
        }
        let pinned = self.pinned;
        self.slots
            .retain(|c| Some(*c) != here && Some(*c) != pinned);
    }

    fn in_queue(&self, c: u32) -> bool {
        self.pinned == Some(c) || self.slots.contains(&c)
    }

    /// The current choice: the one made, or the pinned station, or the first proposal.
    fn current(&self) -> Option<u32> {
        self.selected
            .or(self.pinned)
            .or(self.slots.first().copied())
    }

    /// The previous choice, when going back to it changes something.
    fn back_to(&self) -> Option<u32> {
        let now = self.current();
        self.previous
            .filter(|p| self.in_queue(*p) && Some(*p) != now)
    }

    /// The places in the order `next` goes through them: the pinned station, then the proposals.
    fn sequence(&self) -> Vec<u32> {
        self.pinned
            .into_iter()
            .chain(self.slots.iter().copied())
            .collect()
    }

    /// Does an action of the operator. An action that carries the key of another epoch, or a station that is not in the queue, is
    /// cancelled and changes nothing.
    pub fn act(&mut self, a: Action, now_s: f64) -> Outcome {
        if a.epoch != self.epoch {
            return Outcome::Cancelled;
        }
        let target = a.channel.or_else(|| self.current());
        if let Some(c) = a.channel {
            // a key that names a station that is no proposal now does nothing (it left while the key was down)
            if !self.in_queue(c) && !matches!(a.kind, ActionKind::Back | ActionKind::Restore) {
                return Outcome::Cancelled;
            }
        }
        let before = self.current();
        let out = match a.kind {
            ActionKind::Next => {
                let seq = self.sequence();
                if seq.is_empty() {
                    return Outcome::Cancelled;
                }
                let i = before.and_then(|c| seq.iter().position(|x| *x == c));
                let next = seq[i.map_or(0, |i| (i + 1) % seq.len())];
                self.previous = before.filter(|c| *c != next);
                self.selected = Some(next);
                Outcome::Applied
            }
            ActionKind::Select | ActionKind::Listen => {
                let Some(c) = target.filter(|c| self.in_queue(*c)) else {
                    return Outcome::Cancelled;
                };
                if before != Some(c) {
                    self.previous = before;
                }
                self.selected = Some(c);
                if a.kind == ActionKind::Listen {
                    Outcome::Listen(c)
                } else {
                    Outcome::Applied
                }
            }
            ActionKind::TogglePin => {
                let Some(c) = target.filter(|c| self.in_queue(*c)) else {
                    return Outcome::Cancelled;
                };
                self.pin_call = None;
                if self.pinned == Some(c) {
                    self.pinned = None;
                } else {
                    // the old pin goes back to the queue's ordinary places by the next update
                    self.slots.retain(|x| *x != c);
                    self.pinned = Some(c);
                    self.previous = before.filter(|b| *b != c);
                    self.selected = Some(c);
                }
                Outcome::Applied
            }
            ActionKind::Skip => {
                let Some(c) = target.filter(|c| self.slots.contains(c)) else {
                    return Outcome::Cancelled;
                };
                let t = self.alive.get(&c).copied().flatten().unwrap_or(now_s);
                self.send_away(Some(c), String::new(), Back::Cq(t));
                self.skipped = Some(c);
                self.freeze_until = now_s + ACTION_FREEZE_S;
                return Outcome::Applied;
            }
            ActionKind::Restore => {
                let Some(c) = a.channel.filter(|c| self.is_away(*c)) else {
                    return Outcome::Cancelled;
                };
                self.bring_back(c);
                Outcome::Applied
            }
            ActionKind::Back => {
                // the last step first: the station that was skipped just now is there again, and chosen
                let undone = self.skipped.filter(|c| self.can_return(*c));
                let Some(p) = self.back_to().filter(|_| undone.is_none()) else {
                    // no earlier choice: the station left out last that can be proposed now; the others wait where they are
                    let Some(c) = undone.or_else(|| self.last_to_return()) else {
                        return Outcome::Cancelled;
                    };
                    self.bring_back(c);
                    self.selected = Some(c);
                    self.skipped = None;
                    self.freeze_until = now_s + ACTION_FREEZE_S;
                    return Outcome::Applied;
                };
                self.previous = before.filter(|b| *b != p);
                self.selected = Some(p);
                Outcome::Applied
            }
        };
        // an action that did something ends the right of the skip to be undone first; one that was cancelled does not get here
        self.skipped = None;
        self.freeze_until = now_s + ACTION_FREEZE_S;
        out
    }

    /// Who is left out and has a row: the others cannot be shown or brought back, they only wait for their time.
    fn away_shown(&self) -> impl DoubleEndedIterator<Item = &Away> {
        self.away
            .iter()
            .filter(|a| a.channel.is_some_and(|c| self.alive.contains_key(&c)))
    }

    /// Whether a station is left out and would keep a place in the queue now. One in the middle of a contact would lose it at once and be in
    /// neither list.
    fn can_return(&self, c: u32) -> bool {
        self.ready.contains(&c) && self.away_shown().any(|a| a.channel == Some(c))
    }

    /// The station left out last of those that can return.
    fn last_to_return(&self) -> Option<u32> {
        self.away_shown()
            .rev()
            .filter_map(|a| a.channel)
            .find(|c| self.ready.contains(c))
    }

    /// The queue as it is drawn.
    pub fn view(&self) -> QueueView {
        QueueView {
            epoch: self.epoch,
            pinned: self.pinned,
            lost: self.lost.map(|(c, _)| c),
            slots: self.slots.clone(),
            selected: self.current(),
            can_back: self.back_to().is_some() || self.last_to_return().is_some(),
            away: self
                .away_shown()
                .filter_map(|a| {
                    Some(AwayView {
                        channel: a.channel?,
                        left_s: match a.back {
                            Back::Cq(_) => None,
                            Back::At(t) => Some((t - self.now_s).max(0.0).ceil() as u32),
                        },
                    })
                })
                .collect(),
            here: self.here_channel(),
        }
    }

    /// The channels that are proposals right now (for the tests of the measurement).
    pub fn candidates(&self) -> &BTreeSet<u32> {
        &self.candidates
    }
}

/// Everything the two editions draw for Smart S&P and the queue.
#[derive(Clone, Debug, Serialize)]
pub struct SapView {
    /// The version of the profile.
    pub version: &'static str,
    /// The profile the scores are for.
    pub profile: Profile,
    /// The scores of the rows of the Radar.
    pub scores: Vec<Score>,
    /// The queue.
    pub queue: QueueView,
}

/// The profile and the queue together: one call per frame (or per list of the session) gives the view.
#[derive(Clone, Debug, Default)]
pub struct SapBoard {
    profile: Profile,
    queue: NextQueue,
    /// The callsign of the operator without a portable suffix, empty when it is not known.
    own: String,
}

impl SapBoard {
    /// A board with the default profile.
    pub fn new() -> Self {
        SapBoard::default()
    }

    /// Sets the preferences of the operator.
    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = profile.sanitized();
    }

    /// Sets the callsign of the operator, who is never a station of the queue (`""`: not known).
    pub fn set_own_call(&mut self, call: &str) {
        self.own = without_portable_suffix(&call.trim().to_uppercase()).to_string();
    }

    /// Whether the row has the callsign of the operator, a `?` for any letter of it. A callsign with another letter is another station.
    fn is_own(&self, row: &RadarRow) -> bool {
        let same = |c: &RadarCall| {
            let heard = without_portable_suffix(&c.text);
            let mut letters = heard.bytes().zip(self.own.bytes());
            heard.len() == self.own.len() && letters.all(|(a, b)| a == b || a == b'?')
        };
        !self.own.is_empty() && row.call.as_ref().is_some_and(same)
    }

    /// The preferences.
    pub fn profile(&self) -> Profile {
        self.profile
    }

    /// Scores the rows and works the queue out (at stream time `now_s`, in `epoch` of the radar); the view is what is drawn.
    pub fn update(&mut self, now_s: f64, epoch: u32, rows: &[RadarRow]) -> SapView {
        self.update_with(now_s, epoch, rows, &|_| false)
    }

    /// The same with the stations that `worked` names left out: they are neither scored nor proposed.
    pub fn update_with(
        &mut self,
        now_s: f64,
        epoch: u32,
        rows: &[RadarRow],
        worked: &dyn Fn(&RadarRow) -> bool,
    ) -> SapView {
        let mut scores = score_rows(rows, &self.profile);
        for (s, r) in scores.iter_mut().zip(rows) {
            if s.outside.is_none() && (self.is_own(r) || worked(r)) {
                s.outside = Some(match self.is_own(r) {
                    true => Outside::Own,
                    false => Outside::Worked,
                });
                s.group = Group::Watch;
            }
        }
        self.queue.update(now_s, epoch, rows, &scores);
        SapView {
            version: VERSION,
            profile: self.profile,
            scores,
            queue: self.queue.view(),
        }
    }

    /// An action of the operator on the queue (see [`NextQueue::act`]).
    pub fn act(&mut self, a: Action, now_s: f64) -> Outcome {
        self.queue.act(a, now_s)
    }

    /// The radio is on a station of the queue (see [`NextQueue::set_here`]).
    pub fn set_here(&mut self, epoch: u32, channel: u32, tone_hz: f64, call: &str) {
        self.queue.set_here(epoch, channel, tone_hz, call);
    }

    /// The radio left it (see [`NextQueue::leave_here`]).
    pub fn leave_here(&mut self, now_s: f64, gone: bool) {
        self.queue.leave_here(now_s, gone);
    }

    /// The reception stopped (see [`NextQueue::forget_here`]).
    pub fn forget_here(&mut self) {
        self.queue.forget_here();
    }

    /// Takes back the queue `old` from before a Clear, with the rows of its epoch ([`crate::radar::RadarBoard::take_back`]); the preferences are those of now.
    pub fn take_back(&mut self, old: SapBoard) {
        self.queue.take_back(old.queue);
    }

    /// The queue (for the measurement).
    pub fn queue(&self) -> &NextQueue {
        &self.queue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radar::{Doubt, PhaseSource, RadarPhase};

    fn item(channel: u32, points: u32, wake: f64) -> QueueItem {
        QueueItem {
            channel,
            tier: 0,
            points,
            candidate: true,
            skip_t: Some(wake),
            wake_t: Some(wake),
        }
    }

    #[test]
    fn a_station_of_another_receiver_keeps_its_place_over_an_epoch_of_the_radar() {
        let far = LASTING_KEYS + 5;
        assert!(is_lasting(far) && !is_lasting(5));
        let items = [
            item(3, 90, 1.0),
            item(far, 80, 1.0),
            item(far + 1, 70, 1.0),
            item(far + 2, 60, 1.0),
        ];
        let mut q = NextQueue::new();
        q.update_items(1.0, 1, &items);
        let act = |kind, channel| Action {
            kind,
            epoch: 1,
            channel: Some(channel),
        };
        assert_eq!(q.act(act(ActionKind::Select, far), 1.0), Outcome::Applied);
        assert_eq!(
            q.act(act(ActionKind::TogglePin, far), 1.0),
            Outcome::Applied
        );
        q.set_here(1, far + 2, 600.0, "");
        q.leave_here(2.0, false);
        q.update_items(3.0, 2, &items[1..]);
        let v = q.view();
        assert_eq!((v.epoch, v.pinned), (2, Some(far)));
        assert_eq!(v.slots, vec![far + 1]);
        assert_eq!(v.away[0].channel, far + 2);
        // a channel of the Radar is another station in the new epoch
        assert!(v.tag(3).is_none());
        // the time went back: another reception
        q.update_items(0.5, 3, &items[1..]);
        assert!(q.view().pinned.is_none() && q.view().away.is_empty());
    }

    #[test]
    fn the_station_of_the_radio_leaves_the_queue_and_comes_back_after_its_time() {
        let all = |t: f64| [item(7, 90, t), item(8, 60, t), item(9, 30, t)];
        let mut q = NextQueue::new();
        q.update_items(1.0, 0, &all(1.0));
        // a pinned station goes too: the key must go on
        act(&mut q, ActionKind::TogglePin, Some(7), 1.0);
        q.set_here(0, 7, 600.0, "");
        q.update_items(2.0, 0, &all(2.0));
        let v = q.view();
        assert_eq!(
            (v.here, v.pinned, v.next_station()),
            (Some(7), None, Some(8))
        );
        assert_eq!(v.slots, vec![8, 9]);
        // the radio goes on to 8: 7 is out for its time, whatever it calls
        q.leave_here(10.0, false);
        q.set_here(0, 8, 600.0, "");
        q.update_items(20.0, 0, &all(20.0));
        let v = q.view();
        assert_eq!(v.slots, vec![9]);
        let left_s = Some((POSTPONE_S - 10.0) as u32);
        assert_eq!(v.away, vec![AwayView { channel: 7, left_s }]);
        q.update_items(10.0 + POSTPONE_S, 0, &all(20.0));
        assert_eq!(q.view().slots, vec![9, 7]);
        // a stop leaves nobody out
        q.forget_here();
        q.update_items(200.0, 0, &all(200.0));
        assert!(q.view().slots.contains(&8) && q.view().away.is_empty());
    }

    #[test]
    fn a_station_that_was_not_there_waits_for_a_new_cq() {
        let mut q = NextQueue::new();
        q.update_items(1.0, 0, &[item(7, 10, 1.0)]);
        q.set_here(0, 7, 600.0, "");
        q.leave_here(2.0, true);
        // the CQ of the other station goes on, then a new one
        q.update_items(4.0, 0, &[item(7, 10, 4.0)]);
        assert!(q.view().slots.is_empty());
        assert_eq!(q.view().away[0].left_s, None);
        q.update_items(14.0, 0, &[item(7, 10, 13.0)]);
        assert_eq!(q.view().slots, vec![7]);
    }

    #[test]
    fn what_was_left_out_is_brought_back_by_a_click_or_by_back() {
        let all = [item(7, 90, 1.0), item(8, 60, 1.0), item(9, 30, 1.0)];
        let mut q = NextQueue::new();
        q.update_items(1.0, 0, &all);
        for c in [7, 8] {
            assert_eq!(
                act(&mut q, ActionKind::Skip, Some(c), 1.0),
                Outcome::Applied
            );
        }
        q.update_items(2.0, 0, &all);
        assert!(q.view().can_back);
        assert_eq!(
            act(&mut q, ActionKind::Restore, Some(9), 2.0),
            Outcome::Cancelled
        );
        assert_eq!(
            act(&mut q, ActionKind::Restore, Some(7), 2.0),
            Outcome::Applied
        );
        assert_eq!(act(&mut q, ActionKind::Back, None, 2.0), Outcome::Applied);
        q.update_items(3.0, 0, &all);
        assert_eq!(q.view().slots, vec![9, 7, 8]);
        assert!(!q.view().can_back);
        assert_eq!(act(&mut q, ActionKind::Back, None, 3.0), Outcome::Cancelled);
    }

    #[test]
    fn back_leaves_a_station_in_a_contact_where_it_is_and_chooses_the_other() {
        let mut all = [item(7, 90, 1.0), item(8, 60, 1.0), item(9, 30, 1.0)];
        let mut q = NextQueue::new();
        q.update_items(1.0, 0, &all);
        for c in [7, 8] {
            act(&mut q, ActionKind::Skip, Some(c), 1.0);
        }
        // the one skipped last is answered by somebody
        all[1].candidate = false;
        q.update_items(2.0, 0, &all);
        assert!(q.view().can_back);
        assert_eq!(act(&mut q, ActionKind::Back, None, 2.0), Outcome::Applied);
        q.update_items(3.0, 0, &all);
        let v = q.view();
        assert_eq!((v.slots.len(), v.next_station()), (2, Some(7)));
        assert_eq!(v.away.iter().map(|a| a.channel).collect::<Vec<_>>(), [8]);
        assert!(!v.can_back);
        assert_eq!(act(&mut q, ActionKind::Back, None, 3.0), Outcome::Cancelled);
        // free again: the next press brings it back and chooses it
        all[1].candidate = true;
        q.update_items(4.0, 0, &all);
        assert_eq!(act(&mut q, ActionKind::Back, None, 4.0), Outcome::Applied);
        assert_eq!(q.view().next_station(), Some(8));
    }

    #[test]
    fn a_station_brought_back_gets_a_place_also_in_a_full_queue() {
        let all = [7, 8, 9, 10].map(|c| item(c, 100 - c * 9, 1.0));
        for kind in [ActionKind::Restore, ActionKind::Back] {
            let mut q = NextQueue::new();
            q.update_items(1.0, 0, &all);
            act(&mut q, ActionKind::Skip, Some(9), 1.0);
            q.update_items(2.0, 0, &all);
            assert_eq!(q.view().slots, vec![7, 8, 10]);
            let c = (kind == ActionKind::Restore).then_some(9);
            assert_eq!(act(&mut q, kind, c, 2.0), Outcome::Applied);
            q.update_items(3.0, 0, &all);
            assert_eq!(q.view().slots, vec![7, 8, 9], "{kind:?}");
            assert!(q.view().away.is_empty());
        }
    }

    #[test]
    fn the_pin_and_the_skip_go_with_a_station_to_the_other_receiver() {
        let far = LASTING_KEYS + 7;
        let step = |q: &mut NextQueue, t: f64, rows: &[RadarRow]| {
            let p = Profile::default();
            let s: Vec<Score> = rows.iter().map(|r| score_row(r, &p)).collect();
            q.update(t, 1, rows, &s);
        };
        let shut = |mut r: RadarRow| {
            r.closed_for_s = Some(1.0);
            r
        };
        let act = |kind, channel| Action {
            kind,
            epoch: 1,
            channel: Some(channel),
        };
        let radio = [
            calling(1, 600.0, "OK1XYZ"),
            calling(2, 900.0, "DL1ABC"),
            calling(3, 1200.0, "F5IN"),
        ];
        let mut q = NextQueue::new();
        step(&mut q, 100.0, &radio);
        assert_eq!(q.act(act(ActionKind::Skip, 1), 100.0), Outcome::Applied);
        let mut skip_only = q.clone();
        assert_eq!(
            q.act(act(ActionKind::TogglePin, 2), 100.0),
            Outcome::Applied
        );
        // the radio lost both; the other receiver has them, the end of the CQ a little later
        let mut a = calling(far, 600.0, "OK1XYZ");
        if let Some(p) = &mut a.phase {
            p.t_end += 0.8;
        }
        let rows = [
            shut(radio[0].clone()),
            shut(radio[1].clone()),
            radio[2].clone(),
            a.clone(),
            calling(far + 1, 900.0, "DL1ABC"),
        ];
        step(&mut q, 101.0, &rows);
        let v = q.view();
        assert_eq!((v.pinned, v.lost), (Some(far + 1), None));
        assert_eq!(v.slots, vec![3]);
        assert_eq!(v.away[0].channel, far);
        // the skip that was the last action is undone there too
        step(&mut skip_only, 101.0, &rows);
        let back = Action {
            kind: ActionKind::Back,
            epoch: 1,
            channel: None,
        };
        assert_eq!(skip_only.act(back, 101.1), Outcome::Applied);
        assert_eq!(skip_only.view().next_station(), Some(far));
        // the other receiver starts over: the rows are away for a moment and have new keys
        step(&mut q, 102.0, &radio[2..]);
        assert_eq!(q.view().pinned, None);
        a.channel = far + 20;
        let rows = [
            radio[2].clone(),
            a.clone(),
            calling(far + 21, 900.0, "DL1ABC"),
        ];
        step(&mut q, 106.0, &rows);
        let v = q.view();
        assert_eq!((v.pinned, v.away[0].channel), (Some(far + 21), far + 20));
        // unpinned by hand it stays so, and the next CQ brings the skipped one back
        assert_eq!(
            q.act(act(ActionKind::TogglePin, far + 21), 106.0),
            Outcome::Applied
        );
        if let Some(p) = &mut a.phase {
            p.t_end += 9.0;
        }
        let rows = [radio[2].clone(), a, calling(far + 22, 900.0, "DL1ABC")];
        step(&mut q, 107.0, &rows);
        let v = q.view();
        assert_eq!(v.pinned, None);
        assert!(v.away.is_empty() && v.slots.contains(&(far + 20)));
        // two tracks of the Radar are not joined by this rule
        let mut q = NextQueue::new();
        step(&mut q, 100.0, &radio);
        q.act(act(ActionKind::TogglePin, 2), 100.0);
        step(
            &mut q,
            101.0,
            &[shut(radio[1].clone()), calling(9, 900.0, "DL1ABC")],
        );
        assert_eq!(q.view().pinned, Some(2));
    }

    /// A row that has just ended a CQ.
    fn calling(channel: u32, freq_hz: f64, call: &str) -> RadarRow {
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        (r.channel, r.freq_hz) = (channel, freq_hz);
        r.call = Some(RadarCall {
            text: call.into(),
            uncertain: false,
            in_book: true,
        });
        r
    }

    #[test]
    fn a_station_that_was_left_stays_out_for_its_time_as_a_new_track_and_in_a_new_epoch() {
        let mut b = SapBoard::new();
        let a = |c, f| calling(c, f, "DL1ABC");
        b.update(100.0, 0, &[a(1, 600.0), calling(2, 900.0, "OK1XYZ")]);
        b.set_here(0, 1, 600.0, "DL1ABC");
        b.leave_here(101.0, false);
        // its track closed and it is read again on another one, at another tone
        let mut closed = a(1, 600.0);
        closed.closed_for_s = Some(5.0);
        let q = b.update(110.0, 0, &[closed, a(5, 750.0)]).queue;
        assert_eq!((q.slots.len(), q.away[0].channel), (0, 5));
        // no rows at all (another area for a while), then a new epoch: still its time
        assert!(b.update(120.0, 0, &[]).queue.away.is_empty());
        assert!(b.update(130.0, 1, &[a(1, 700.0)]).queue.slots.is_empty());
        let q = b.update(101.0 + POSTPONE_S, 1, &[a(1, 700.0)]).queue;
        assert_eq!(q.slots, vec![1]);
        // another reception knows nothing of it
        b.set_here(1, 1, 700.0, "DL1ABC");
        b.leave_here(195.0, false);
        assert_eq!(b.update(1.0, 2, &[a(1, 700.0)]).queue.slots, vec![1]);
    }

    #[test]
    fn the_station_of_the_radio_is_no_proposal_in_a_new_epoch_either() {
        let mut b = SapBoard::new();
        b.update(100.0, 0, &[calling(1, 600.0, "DL1ABC")]);
        b.set_here(0, 1, 600.0, "DL1ABC");
        let rows = [calling(1, 610.0, "DL1ABC"), calling(2, 900.0, "OK1XYZ")];
        assert_eq!(b.update(101.0, 1, &rows).queue.slots, vec![2]);
        b.leave_here(102.0, false);
        let q = b.update(103.0, 1, &rows).queue;
        assert_eq!((q.slots, q.away[0].channel), (vec![2], 1));
    }

    #[test]
    fn a_neighbour_keeps_its_place_until_the_tones_have_moved_with_the_radio() {
        let mut b = SapBoard::new();
        let rows = |d: f64| {
            [
                calling(1, 900.0 - d, "DL1ABC"),
                calling(2, 620.0 - d, "OK1XYZ"),
            ]
        };
        b.update(100.0, 0, &rows(0.0));
        // the radio goes to 1, which will be at 600 Hz; the rows follow a moment later
        b.set_here(0, 1, 600.0, "DL1ABC");
        for d in [0.0, 300.0] {
            assert_eq!(
                b.update(100.0 + d / 300.0, 0, &rows(d)).queue.slots,
                vec![2]
            );
        }
    }

    #[test]
    fn every_group_has_a_shape_of_its_own() {
        // T66.2: the colour of a group always goes with a shape, so the shapes must differ (also from the outside mark)
        let glyphs = [
            Group::Window.glyph(),
            Group::Prepare.glyph(),
            Group::Watch.glyph(),
            OUTSIDE_GLYPH,
        ];
        for (i, a) in glyphs.iter().enumerate() {
            for b in &glyphs[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    fn base() -> RadarRow {
        RadarRow {
            channel: 1,
            mode: RadarMode::Cw,
            freq_hz: 600.0,
            call: Some(RadarCall {
                text: "DL1ABC".into(),
                uncertain: false,
                in_book: true,
            }),
            first_call: false,
            last_read_s: Some(100.0),
            age_s: Some(2.0),
            freshness: Freshness::Live,
            closed_for_s: None,
            wpm: Some(22.0),
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: Some(14.0),
            doubt: None,
            tail: String::new(),
            phase: None,
            cq_count: 0,
            events: Vec::new(),
        }
    }

    fn with_phase(mut r: RadarRow, kind: PhaseKind, ongoing: bool) -> RadarRow {
        r.phase = Some(RadarPhase {
            kind,
            source: PhaseSource::Words,
            t_end: 98.0,
            ongoing,
            quote: "CQ".into(),
        });
        r
    }

    fn profile22() -> Profile {
        Profile {
            own_wpm: 22.0,
            strategy: Strategy::Easy,
        }
    }

    #[test]
    fn t576_no_callsign_is_not_said_while_the_transmission_is_still_being_keyed() {
        let p = profile22();
        let none = |r: &RadarRow| {
            score_row(r, &p)
                .caveats
                .iter()
                .any(|x| x.kind == ReasonKind::CallNone)
        };
        // the quote already shows "CQ TEST S52AB", the tracker reads the word one pause later
        let mut keying = with_phase(base(), PhaseKind::Cq, true);
        keying.call = None;
        assert!(!none(&keying), "a callsign may be coming");
        let mut over = with_phase(base(), PhaseKind::Cq, false);
        over.call = None;
        assert!(none(&over), "the transmission is over and nobody was named");
        let mut plain = base();
        plain.call = None;
        assert!(none(&plain), "no phase: as before");
    }

    #[test]
    fn the_six_cases_of_the_plan_give_the_expected_groups_and_reasons() {
        let p = profile22();
        // 1. 22 WPM, weak, an exchange: stays by the speed, "watch"
        let mut r = with_phase(base(), PhaseKind::Exchange, false);
        r.snr_db = Some(6.0);
        let s = score_row(&r, &p);
        assert_eq!(s.group, Group::Watch);
        assert!(s.points.is_some());
        assert!(s
            .reasons
            .iter()
            .any(|x| x.kind == ReasonKind::TempoOk && x.value == Some(22.0)));
        assert!(s.caveats.iter().any(|x| x.kind == ReasonKind::Exchange));
        assert!(!s.is_candidate());
        // 2. 34 WPM, readable, a probable end: "prepare", the speed is a caveat and gives nothing
        let mut r = with_phase(base(), PhaseKind::Closing, false);
        r.wpm = Some(34.0);
        let s = score_row(&r, &p);
        assert_eq!(s.group, Group::Prepare);
        assert!(s.caveats.iter().any(|x| x.kind == ReasonKind::TempoFast));
        assert!(s
            .parts
            .iter()
            .any(|x| x.component == Component::Tempo && x.value == Some(0.0)));
        assert!(
            s.reasons
                .iter()
                .any(|x| x.kind == ReasonKind::Ending && !x.fact),
            "the end is a supposition"
        );
        // 3. 30 WPM, weak, a CQ that has just ended: the window, by the phase
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        r.wpm = Some(30.0);
        r.snr_db = Some(5.0);
        r.age_s = Some(2.0);
        let s = score_row(&r, &p);
        assert_eq!(s.group, Group::Window);
        assert_eq!(s.reasons.first().map(|x| x.kind), Some(ReasonKind::CqEnded));
        // 4. RTTY with no baud rate, clean, a probable end: stays with no speed component
        let mut r = with_phase(base(), PhaseKind::Closing, false);
        r.mode = RadarMode::Rtty;
        r.wpm = None;
        r.baud = None;
        r.snr_db = None;
        r.doubt = Some(Doubt { unsure: 0, of: 40 });
        let s = score_row(&r, &p);
        assert!(s.points.is_some());
        assert!(!s.parts.iter().any(|x| x.component == Component::Tempo));
        assert_eq!(s.group, Group::Prepare);
        // 5. nothing measured: no points, but the row stays in the table
        let mut r = base();
        r.wpm = None;
        r.snr_db = None;
        r.call = None;
        let s = score_row(&r, &p);
        assert_eq!(s.points, None);
        assert!(s.caveats.iter().any(|x| x.kind == ReasonKind::NoData));
        assert_eq!(s.outside, None);
        // 6. a request to repeat that follows a TU: the window is gone at once
        let r = with_phase(base(), PhaseKind::Repeat, false);
        let s = score_row(&r, &p);
        assert_eq!(s.group, Group::Watch);
        assert!(!s.is_candidate());
    }

    #[test]
    fn t5010_p4_the_own_speed_is_asked_for_unless_the_receiver_is_rtty_and_no_row_is_cw() {
        let cw = base();
        let mut rtty = base();
        rtty.mode = RadarMode::Rtty;
        assert!(own_tempo_applies(&[], false), "a CW receiver always asks");
        assert!(
            own_tempo_applies(std::slice::from_ref(&cw), true),
            "Band mode: CW rows are there"
        );
        assert!(own_tempo_applies(&[rtty.clone(), cw], true));
        assert!(!own_tempo_applies(&[rtty], true), "RTTY only");
        assert!(!own_tempo_applies(&[], true), "RTTY, nothing heard yet");
    }

    #[test]
    fn t5010_p5_the_bar_names_the_choice_then_the_pinned_station_then_the_first_proposal() {
        let mut q = QueueView {
            slots: vec![4, 7],
            ..QueueView::default()
        };
        assert_eq!(q.next_station(), Some(4));
        q.pinned = Some(9);
        assert_eq!(q.next_station(), Some(9));
        q.selected = Some(7);
        assert_eq!(q.next_station(), Some(7));
        assert_eq!(QueueView::default().next_station(), None);
    }

    #[test]
    fn t5010_p1_the_window_shows_its_time_left_and_only_in_the_window_group() {
        let p = profile22();
        let at = |age: f64, ongoing: bool, kind| {
            let mut r = with_phase(base(), kind, ongoing);
            r.age_s = Some(age);
            score_row(&r, &p)
        };
        // 8 s window: 2 s after the end of a CQ there are 6 s left; the fraction is rounded up; the border still has 1 s
        assert_eq!(at(2.0, false, PhaseKind::Cq).window_left_s, Some(6));
        assert_eq!(at(2.4, false, PhaseKind::Cq).window_left_s, Some(6));
        assert_eq!(at(0.0, false, PhaseKind::Cq).window_left_s, Some(8));
        assert_eq!(at(WINDOW_S, false, PhaseKind::Cq).window_left_s, Some(1));
        // outside the window group there is no time left to show
        assert_eq!(at(WINDOW_S + 0.5, false, PhaseKind::Cq).window_left_s, None);
        assert_eq!(at(1.0, true, PhaseKind::Cq).window_left_s, None);
        assert_eq!(at(1.0, false, PhaseKind::Exchange).window_left_s, None);
        // the window itself (the measurement) is untouched
        assert_eq!(WINDOW_S, 8.0);
        let j = serde_json::to_string(&at(2.0, false, PhaseKind::Cq)).unwrap();
        assert!(j.contains("\"window_left_s\":6"), "{j}");
    }

    #[test]
    fn an_exchange_is_never_a_window_and_an_old_cq_is_not_one_either() {
        let p = profile22();
        for age in [0.0, 5.0, 20.0] {
            let mut r = with_phase(base(), PhaseKind::Exchange, false);
            r.age_s = Some(age);
            assert_ne!(score_row(&r, &p).group, Group::Window);
        }
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        r.age_s = Some(WINDOW_S);
        assert_eq!(
            score_row(&r, &p).group,
            Group::Window,
            "the border is inside"
        );
        r.age_s = Some(WINDOW_S + 0.5);
        assert_eq!(score_row(&r, &p).group, Group::Prepare);
        let mut r = with_phase(base(), PhaseKind::Cq, true);
        r.age_s = Some(1.0);
        assert_eq!(
            score_row(&r, &p).group,
            Group::Prepare,
            "a CQ that goes on is not a window yet"
        );
    }

    #[test]
    fn rows_outside_the_scoring_have_a_reason_and_no_points() {
        let p = profile22();
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        r.closed_for_s = Some(3.0);
        assert_eq!(score_row(&r, &p).outside, Some(Outside::Closed));
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        r.freshness = Freshness::Old;
        let s = score_row(&r, &p);
        assert_eq!((s.outside, s.points), (Some(Outside::Old), None));
        let mut r = with_phase(base(), PhaseKind::Cq, false);
        r.freshness = Freshness::Stopped;
        assert_eq!(score_row(&r, &p).outside, Some(Outside::Stopped));
    }

    #[test]
    fn the_speed_values_are_full_in_the_range_and_nothing_at_the_ends() {
        let w = 20.0;
        assert!((tempo_value(20.0, w) - 1.0).abs() < 1e-6);
        assert!(
            (tempo_value(16.0, w) - 1.0).abs() < 1e-6,
            "0,8 w is the border"
        );
        assert!(
            (tempo_value(22.0, w) - 1.0).abs() < 1e-6,
            "1,1 w is the border"
        );
        assert!((tempo_value(28.0, w) - 0.0).abs() < 1e-6, "1,4 w");
        assert!((tempo_value(10.0, w) - 0.0).abs() < 1e-6, "0,5 w");
        assert!((tempo_value(25.0, w) - 0.5).abs() < 1e-5);
        assert!((tempo_value(13.0, w) - 0.5).abs() < 1e-5);
        assert!(tempo_value(60.0, w).abs() < 1e-6);
    }

    #[test]
    fn the_level_values_follow_the_thresholds_of_the_stations_card() {
        assert!((level_value(S5_DB) - 1.0).abs() < 1e-6);
        assert!((level_value(S10_DB) - 0.7).abs() < 1e-6);
        assert!(level_value(4.0).abs() < 1e-6);
        assert!(level_value(-5.0).abs() < 1e-6);
        assert!(level_value(7.0) > 0.0 && level_value(7.0) < 0.7);
    }

    #[test]
    fn the_strategy_moves_the_weights_and_the_own_speed_moves_the_speed() {
        let r = with_phase(
            RadarRow {
                cq_count: 4,
                events: Vec::new(),
                ..base()
            },
            PhaseKind::Cq,
            false,
        );
        let easy = score_row(&r, &profile22());
        let quiet = score_row(
            &r,
            &Profile {
                own_wpm: 22.0,
                strategy: Strategy::Quiet,
            },
        );
        let w =
            |s: &Score, c: Component| s.parts.iter().find(|p| p.component == c).map(|p| p.weight);
        assert_eq!(w(&easy, Component::CqRepeat), Some(15.0));
        assert_eq!(w(&quiet, Component::CqRepeat), Some(30.0));
        // a slow operator: 28 WPM is too fast for 10 WPM and fine for 28
        let slow = score_row(
            &r,
            &Profile {
                own_wpm: 10.0,
                strategy: Strategy::Easy,
            },
        );
        let fast = score_row(
            &r,
            &Profile {
                own_wpm: 22.0,
                strategy: Strategy::Easy,
            },
        );
        assert!(slow.points < fast.points);
        // a speed that is not a number does not break the score
        let nan = score_row(
            &r,
            &Profile {
                own_wpm: f32::NAN,
                strategy: Strategy::Easy,
            },
        );
        assert!(nan.points.is_some());
    }

    #[test]
    fn zero_coverage_and_the_edge_of_the_coverage_give_no_points() {
        // the phase and the speed are not measured: only the quality and the call remain (25 of 60 = 0,42 for Easy with no CQ part)
        let mut r = base();
        r.wpm = None;
        let s = score_row(&r, &profile22());
        // weights: phase 30 (none), tempo 20 (none), quality 15, call 10: coverage 25/75
        assert!((s.coverage - 25.0 / 75.0).abs() < 1e-5);
        assert_eq!(s.points, None, "under MIN_COVERAGE there are no points");
        r.wpm = Some(22.0);
        let s = score_row(&r, &profile22());
        assert!(s.points.is_some());
    }

    #[test]
    fn a_speed_that_is_lost_for_a_moment_does_not_change_the_points() {
        // T67.33f
        let known = with_phase(base(), PhaseKind::Cq, false);
        let mut lost = known.clone();
        (lost.wpm, lost.last_wpm) = (None, known.wpm);
        let (a, b) = (
            score_row(&known, &profile22()),
            score_row(&lost, &profile22()),
        );
        assert!(a.points.is_some());
        assert_eq!((a.points, &a.reasons), (b.points, &b.reasons));
        // never measured: no speed part, as before
        lost.last_wpm = None;
        let c = score_row(&lost, &profile22());
        assert!(c.coverage < a.coverage);
    }

    #[test]
    fn the_repeated_cq_counts_up_to_four_and_the_quiet_strategy_prefers_it() {
        let p = Profile {
            own_wpm: 22.0,
            strategy: Strategy::Quiet,
        };
        let one = score_row(
            &with_phase(
                RadarRow {
                    cq_count: 1,
                    events: Vec::new(),
                    ..base()
                },
                PhaseKind::Cq,
                false,
            ),
            &p,
        );
        let four = score_row(
            &with_phase(
                RadarRow {
                    cq_count: 4,
                    events: Vec::new(),
                    ..base()
                },
                PhaseKind::Cq,
                false,
            ),
            &p,
        );
        let nine = score_row(
            &with_phase(
                RadarRow {
                    cq_count: 9,
                    events: Vec::new(),
                    ..base()
                },
                PhaseKind::Cq,
                false,
            ),
            &p,
        );
        assert!(four.points > one.points);
        assert_eq!(four.points, nine.points, "the bonus is capped");
        assert!(four.reasons.iter().any(|x| x.kind == ReasonKind::CqRepeat));
    }

    fn cq_row(channel: u32, wpm: f32, cq_count: u32) -> RadarRow {
        let mut r = with_phase(
            RadarRow {
                channel,
                freq_hz: 500.0 + f64::from(channel) * 20.0,
                wpm: Some(wpm),
                cq_count,
                ..base()
            },
            PhaseKind::Cq,
            false,
        );
        r.age_s = Some(1.0);
        r
    }

    fn step(q: &mut NextQueue, now: f64, rows: &[RadarRow]) {
        let s = score_rows(rows, &profile22());
        q.update(now, 0, rows, &s);
    }

    fn act(q: &mut NextQueue, kind: ActionKind, channel: Option<u32>, now: f64) -> Outcome {
        q.act(
            Action {
                kind,
                epoch: 0,
                channel,
            },
            now,
        )
    }

    #[test]
    fn the_queue_fills_at_once_best_first_and_has_three_places() {
        let mut q = NextQueue::new();
        let rows = vec![
            cq_row(1, 22.0, 1),
            cq_row(2, 40.0, 1),
            cq_row(3, 22.0, 3),
            cq_row(4, 22.0, 2),
        ];
        step(&mut q, 100.0, &rows);
        let v = q.view();
        assert_eq!(v.slots.len(), 3);
        assert_eq!(
            v.slots[0], 3,
            "the most repeated CQ at the right speed is first"
        );
        assert!(
            !v.slots.contains(&2),
            "a station that is too fast is the weakest"
        );
        assert_eq!(
            v.selected,
            Some(3),
            "the first place is the choice by default"
        );
    }

    #[test]
    fn a_new_leader_does_not_shuffle_the_queue_before_the_hold_or_without_the_margin() {
        let mut q = NextQueue::new();
        let mut rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2)];
        step(&mut q, 100.0, &rows);
        assert_eq!(q.view().slots, vec![2, 1]);
        // the first station gets a much better score at once: the order stands for the hold
        rows[0].cq_count = 4;
        rows[1].cq_count = 1;
        step(&mut q, 100.5, &rows);
        assert_eq!(q.view().slots, vec![2, 1]);
        // after the hold the margin decides: 4 CQs against 1 is worth 12,5 points
        step(&mut q, 100.0 + HOLD_S + 0.1, &rows);
        assert_eq!(q.view().slots, vec![1, 2]);
        // a difference under the margin never moves it
        let mut q = NextQueue::new();
        let rows = vec![cq_row(1, 22.0, 2), cq_row(2, 22.0, 3)];
        step(&mut q, 0.0, &rows);
        let first = q.view().slots.clone();
        let rows = vec![cq_row(1, 22.0, 3), cq_row(2, 22.0, 2)];
        step(&mut q, 10.0, &rows);
        assert_eq!(q.view().slots, first, "a few points do not move the order");
    }

    #[test]
    fn a_station_whose_window_ends_leaves_at_once_even_during_the_hold() {
        let mut q = NextQueue::new();
        let mut rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2)];
        step(&mut q, 100.0, &rows);
        assert_eq!(q.view().slots.len(), 2);
        // the first of them answers somebody: an exchange
        let p = rows[1].phase.as_mut().unwrap();
        p.kind = PhaseKind::Exchange;
        step(&mut q, 100.2, &rows);
        assert_eq!(q.view().slots, vec![1]);
        // a closed row goes too
        rows[0].closed_for_s = Some(1.0);
        step(&mut q, 100.4, &rows);
        assert!(q.view().slots.is_empty());
    }

    #[test]
    fn a_pinned_station_is_apart_not_repeated_and_lost_for_ten_seconds() {
        let mut q = NextQueue::new();
        let mut rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2), cq_row(3, 22.0, 3)];
        step(&mut q, 100.0, &rows);
        assert_eq!(
            act(&mut q, ActionKind::TogglePin, Some(2), 100.1),
            Outcome::Applied
        );
        step(&mut q, 100.2, &rows);
        let v = q.view();
        assert_eq!(v.pinned, Some(2));
        assert!(
            !v.slots.contains(&2),
            "the pinned station is not in the three too"
        );
        // the pinned station goes to the exchange: it stays pinned (the operator decides)
        rows[1].phase.as_mut().unwrap().kind = PhaseKind::Exchange;
        step(&mut q, 101.0, &rows);
        assert_eq!(q.view().pinned, Some(2));
        // its row is gone: lost for ten seconds, then nothing
        let rows2 = vec![rows[0].clone(), rows[2].clone()];
        step(&mut q, 102.0, &rows2);
        let v = q.view();
        assert_eq!((v.pinned, v.lost), (None, Some(2)));
        step(&mut q, 102.0 + LOST_SHOW_S + 0.1, &rows2);
        assert_eq!(q.view().lost, None);
        // a second press unpins
        let mut q = NextQueue::new();
        step(&mut q, 0.0, &rows);
        act(&mut q, ActionKind::TogglePin, Some(1), 0.1);
        act(&mut q, ActionKind::TogglePin, Some(1), 0.2);
        assert_eq!(q.view().pinned, None);
    }

    #[test]
    fn skip_leaves_a_station_out_until_its_next_cq() {
        let mut q = NextQueue::new();
        let mut rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2)];
        step(&mut q, 100.0, &rows);
        assert_eq!(
            act(&mut q, ActionKind::Skip, Some(2), 100.1),
            Outcome::Applied
        );
        step(&mut q, 101.0, &rows);
        assert_eq!(q.view().slots, vec![1]);
        // the same CQ is not a new one
        step(&mut q, 120.0, &rows);
        assert_eq!(q.view().slots, vec![1]);
        // a later CQ brings it back
        rows[1].phase.as_mut().unwrap().t_end = 130.0;
        rows[1].age_s = Some(1.0);
        step(&mut q, 131.0, &rows);
        assert!(q.view().slots.contains(&2));
    }

    #[test]
    fn next_goes_round_and_back_returns_when_the_previous_choice_is_still_there() {
        let mut q = NextQueue::new();
        let rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2), cq_row(3, 22.0, 3)];
        step(&mut q, 100.0, &rows);
        let order = q.view().slots.clone();
        assert_eq!(q.view().selected, Some(order[0]));
        act(&mut q, ActionKind::Next, None, 100.1);
        assert_eq!(q.view().selected, Some(order[1]));
        act(&mut q, ActionKind::Next, None, 100.2);
        act(&mut q, ActionKind::Next, None, 100.3);
        assert_eq!(q.view().selected, Some(order[0]), "round");
        assert_eq!(act(&mut q, ActionKind::Back, None, 100.4), Outcome::Applied);
        assert_eq!(q.view().selected, Some(order[2]));
        // the previous choice left: back does nothing
        let rows2: Vec<RadarRow> = rows
            .iter()
            .filter(|r| r.channel != order[0])
            .cloned()
            .collect();
        step(&mut q, 101.0, &rows2);
        assert!(!q.view().can_back || q.view().selected != Some(order[0]));
        assert_eq!(
            act(&mut q, ActionKind::Back, None, 101.1),
            Outcome::Cancelled
        );
    }

    /// The undo of a Clear brings the queue from before back, and what the operator did since then stays.
    #[test]
    fn a_queue_taken_back_after_a_clear_keeps_what_was_done_since() {
        let rows: Vec<RadarRow> = (1..=6).map(|c| cq_row(c, 22.0, c)).collect();
        let mut before = NextQueue::new();
        step(&mut before, 100.0, &rows);
        let order = before.view().slots.clone();
        act(&mut before, ActionKind::TogglePin, Some(order[0]), 100.1);
        act(&mut before, ActionKind::Skip, Some(order[1]), 100.2);
        step(&mut before, 100.3, &rows);
        assert_eq!(before.view().pinned, Some(order[0]));
        // the Clear: the board of the Radar has a new epoch
        let cleared = || {
            let mut q = before.clone();
            q.update(101.0, 1, &rows, &score_rows(&rows, &profile22()));
            assert_eq!((q.view().pinned, q.view().away.len()), (None, 0));
            q
        };
        let since = |q: &mut NextQueue, kind, channel| {
            let channel = Some(channel);
            let a = Action {
                kind,
                epoch: 1,
                channel,
            };
            assert_eq!(q.act(a, 101.1), Outcome::Applied);
        };
        let left_out = |q: &NextQueue, c: u32| q.away.iter().any(|a| a.channel == Some(c));
        // nothing was done: the pin and who was left out are those from before, in their epoch
        let mut q = cleared();
        q.take_back(before.clone());
        assert_eq!((q.epoch, q.view().pinned), (0, Some(order[0])));
        assert!(left_out(&q, order[1]) && q.away.len() == 1);
        assert_eq!(q.slots, before.slots);
        assert!((q.now_s - 101.0).abs() < 1e-9, "the clock does not go back");
        // a pin, a choice and a skip since then
        let mut q = cleared();
        let now = q.view().slots.clone();
        since(&mut q, ActionKind::TogglePin, now[0]);
        since(&mut q, ActionKind::Skip, now[1]);
        since(&mut q, ActionKind::Select, now[2]);
        q.take_back(before.clone());
        assert_eq!(q.view().pinned, Some(now[0]));
        assert_eq!(q.view().selected, Some(now[2]));
        assert!(left_out(&q, now[1]) && left_out(&q, order[1]));
        assert!(!q.slots.contains(&now[0]), "the pinned one has no place");
        // the radio went to a station: it is no proposal
        let mut q = cleared();
        let here = before.slots[0];
        q.set_here(1, here, 520.0, "F5IN");
        q.take_back(before.clone());
        assert_eq!(q.here_channel(), Some(here));
        assert!(!q.slots.contains(&here));
        // and through the board, whose preferences are those of now
        let old = SapBoard {
            queue: before.clone(),
            ..SapBoard::default()
        };
        let mut board = SapBoard {
            queue: cleared(),
            ..SapBoard::default()
        };
        board.take_back(old);
        assert_eq!(board.queue().view().pinned, Some(order[0]));
    }

    #[test]
    fn back_undoes_a_skip_first_and_then_the_choice_before_it() {
        let rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2), cq_row(3, 22.0, 3)];
        let start = || {
            let mut q = NextQueue::new();
            step(&mut q, 100.0, &rows);
            let order = q.view().slots.clone();
            act(&mut q, ActionKind::Next, None, 100.1);
            assert_eq!(act(&mut q, ActionKind::Skip, None, 100.2), Outcome::Applied);
            step(&mut q, 100.3, &rows);
            assert!(!q.view().slots.contains(&order[1]));
            (q, order)
        };
        let (mut q, order) = start();
        // a key that did nothing changes nothing
        let gone = act(&mut q, ActionKind::TogglePin, Some(99), 100.4);
        assert_eq!(gone, Outcome::Cancelled);
        assert_eq!(act(&mut q, ActionKind::Back, None, 100.5), Outcome::Applied);
        step(&mut q, 100.6, &rows);
        assert_eq!(q.view().next_station(), Some(order[1]));
        assert!(q.view().slots.contains(&order[1]) && q.view().away.is_empty());
        assert_eq!(act(&mut q, ActionKind::Back, None, 100.7), Outcome::Applied);
        assert_eq!(q.view().next_station(), Some(order[0]));
        // another action after the skip: the earlier choice comes first, as before
        let (mut q, order) = start();
        act(&mut q, ActionKind::Next, None, 100.4);
        let chosen = q.view().next_station();
        act(&mut q, ActionKind::Back, None, 100.5);
        assert_eq!(
            (chosen, q.view().next_station()),
            (Some(order[2]), Some(order[0]))
        );
        assert!(q.view().away.iter().any(|a| a.channel == order[1]));
        // two skips after a choice: every press does something
        let (mut q, order) = start();
        act(&mut q, ActionKind::Skip, None, 100.4);
        step(&mut q, 100.5, &rows);
        assert_eq!(q.view().slots, vec![order[2]]);
        for (t, n, chosen) in [(100.6, 2, 0), (100.7, 3, 1), (100.8, 3, 0)] {
            assert!(q.view().can_back);
            assert_eq!(act(&mut q, ActionKind::Back, None, t), Outcome::Applied);
            step(&mut q, t, &rows);
            assert_eq!(q.view().slots.len(), n);
            assert_eq!(q.view().next_station(), Some(order[chosen]));
        }
        // the radio went to another station after the skip: that was the last step
        let (mut q, order) = start();
        q.set_here(0, order[2], 500.0, "F5IN");
        assert_eq!(q.skipped, None);
    }

    #[test]
    fn an_action_with_an_old_key_is_cancelled_and_changes_nothing() {
        let mut q = NextQueue::new();
        let rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2)];
        step(&mut q, 100.0, &rows);
        let before = q.view();
        // another epoch
        let a = Action {
            kind: ActionKind::TogglePin,
            epoch: 7,
            channel: Some(1),
        };
        assert_eq!(q.act(a, 100.1), Outcome::Cancelled);
        // a station that is not in the queue
        assert_eq!(
            act(&mut q, ActionKind::TogglePin, Some(99), 100.1),
            Outcome::Cancelled
        );
        assert_eq!(
            act(&mut q, ActionKind::Listen, Some(99), 100.1),
            Outcome::Cancelled
        );
        assert_eq!(q.view(), before);
        // the leader changed between the press and the commit: the key still names the original station
        act(&mut q, ActionKind::TogglePin, Some(1), 100.2);
        assert_eq!(q.view().pinned, Some(1));
    }

    #[test]
    fn listen_names_the_channel_and_a_new_epoch_forgets_everything() {
        let mut q = NextQueue::new();
        let rows = vec![cq_row(1, 22.0, 1), cq_row(2, 22.0, 2)];
        step(&mut q, 100.0, &rows);
        assert_eq!(
            act(&mut q, ActionKind::Listen, Some(1), 100.1),
            Outcome::Listen(1)
        );
        act(&mut q, ActionKind::TogglePin, Some(1), 100.2);
        let s = score_rows(&rows, &profile22());
        q.update(101.0, 1, &rows, &s);
        let v = q.view();
        assert_eq!(
            (v.epoch, v.pinned),
            (1, None),
            "a clear or a retune drops the pin"
        );
    }

    #[test]
    fn the_board_gives_the_view_with_scores_and_queue_and_the_json_has_the_version() {
        let mut b = SapBoard::new();
        b.set_profile(Profile {
            own_wpm: 500.0,
            strategy: Strategy::Fast,
        });
        assert_eq!(b.profile().own_wpm, OWN_WPM_RANGE.1);
        let rows = vec![cq_row(1, 22.0, 1)];
        let v = b.update(10.0, 0, &rows);
        assert_eq!(v.scores.len(), 1);
        assert_eq!(v.queue.slots, vec![1]);
        let j = serde_json::to_string(&v).unwrap();
        assert!(j.contains("sap-1") && j.contains("\"window\""));
        assert_eq!(Strategy::parse("quiet"), Some(Strategy::Quiet));
        assert_eq!(Strategy::parse("x"), None);
        assert!(b.queue().candidates().contains(&1));
    }

    #[test]
    fn a_station_in_the_queue_has_a_tag() {
        let q = QueueView {
            pinned: Some(7),
            slots: vec![3, 4],
            ..QueueView::default()
        };
        assert_eq!(q.tag(7).as_deref(), Some("P"));
        assert_eq!(q.tag(3).as_deref(), Some("1"));
        assert_eq!(q.tag(4).as_deref(), Some("2"));
        assert_eq!(q.tag(9), None);
        // the lists of the Radar card go by the same numbers; all the stations outside the queue share the last place
        assert_eq!([7, 3, 4].map(|c| q.rank(c)), [0, 1, 2]);
        assert_eq!([q.rank(9), q.rank(10)], [usize::MAX; 2]);
    }

    #[test]
    fn an_empty_board_has_an_empty_queue() {
        let mut b = SapBoard::new();
        let v = b.update(0.0, 0, &[]);
        assert!(v.scores.is_empty() && v.queue.slots.is_empty());
        assert_eq!(v.queue.selected, None);
        assert_eq!(
            b.act(
                Action {
                    kind: ActionKind::Next,
                    epoch: 0,
                    channel: None
                },
                1.0
            ),
            Outcome::Cancelled
        );
    }

    /// The run station that answers the operator sends the callsign of the operator, which is then that of its channel (T67.46a).
    #[test]
    fn the_operator_is_never_a_station_of_the_queue() {
        let mut rows = [
            calling(1, 600.0, "SP9XYZ"),
            calling(2, 900.0, "SP9XYA"),
            calling(3, 1200.0, "SP9XYZ/P"),
            calling(4, 1500.0, "SP9X?Z"),
        ];
        rows[0].cq_count = 3;
        for own in ["SP9XYZ", " sp9xyz/p "] {
            let mut b = SapBoard::new();
            b.set_own_call(own);
            for t in [99.0, 120.0] {
                let v = b.update(t, 0, &rows);
                // a similar callsign is another station
                assert_eq!(v.queue.slots, [2], "{own}");
                assert_eq!(v.queue.next_station(), Some(2));
                let out: Vec<_> = v.scores.iter().map(|s| s.outside).collect();
                let own = Some(Outside::Own);
                assert_eq!(out, [own, None, own, own]);
            }
        }
        // without a callsign nobody is left out
        assert_eq!(SapBoard::new().update(99.0, 0, &rows).queue.slots.len(), 3);
    }

    #[test]
    fn a_worked_station_is_not_proposed_and_loses_its_pin() {
        let rows = [calling(1, 600.0, "DL1ABC"), calling(2, 900.0, "G3XYZ")];
        let mut b = SapBoard::new();
        let v = b.update(99.0, 0, &rows);
        let same = SapBoard::new().update_with(99.0, 0, &rows, &|_| false);
        assert_eq!(
            (v.scores, v.queue),
            (same.scores, same.queue),
            "without a log"
        );
        let pin = |channel| Action {
            kind: ActionKind::TogglePin,
            epoch: 0,
            channel,
        };
        assert_eq!(b.act(pin(Some(1)), 99.0), Outcome::Applied);
        let v = b.update_with(99.5, 0, &rows, &|r| r.channel == 1);
        assert_eq!((v.queue.pinned, v.queue.slots.as_slice()), (None, &[2][..]));
        assert_eq!(v.queue.next_station(), Some(2));
        assert_eq!(v.scores[0].outside, Some(Outside::Worked));
        assert!(v.queue.lost.is_none());
    }
}
