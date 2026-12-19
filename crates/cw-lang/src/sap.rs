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

use crate::radar::{Freshness, PhaseKind, RadarMode, RadarRow};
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
            value: row.wpm.map(|r| tempo_value(r, profile.own_wpm)),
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
        Component::Tempo => fact(ReasonKind::TempoOk, row.wpm),
        Component::Quality => match row.snr_db {
            Some(s) if row.mode == RadarMode::Cw => fact(ReasonKind::Strong, Some(s)),
            _ => fact(ReasonKind::TextClean, None),
        },
        Component::CqRepeat => fact(ReasonKind::CqRepeat, Some(row.cq_count as f32)),
        Component::Call => fact(ReasonKind::CallSure, None),
    }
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
        if let Some(r) = row.wpm {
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

/// The sort key of a candidate: the better group first, then the points.
fn key(s: &Score) -> (Group, std::cmp::Reverse<u32>) {
    (s.group, std::cmp::Reverse(s.points.unwrap_or(0)))
}

/// Whether `a` is a proposal that beats `b` by the margin of the queue: a better group or [`SWITCH_MARGIN`] points more.
fn beats(a: &Score, b: &Score) -> bool {
    a.group < b.group
        || (a.group == b.group && a.points.unwrap_or(0) >= b.points.unwrap_or(0) + SWITCH_MARGIN)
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
    /// Back to the previous choice, when it is still a proposal.
    Back,
    /// The station is the one to listen to (the caller tunes the sound).
    Listen,
    /// The station is chosen (a click on its place).
    Select,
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
    /// A previous choice can be returned to.
    pub can_back: bool,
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
    selected: Option<u32>,
    previous: Option<u32>,
    /// The stations left out until their next CQ, with the end of the phase at the time of leaving them out.
    skipped: BTreeMap<u32, f64>,
    /// The channels of the rows of the last update and the end of their phase.
    alive: BTreeMap<u32, Option<f64>>,
    /// The channels that are proposals right now (candidates of the last update).
    candidates: BTreeSet<u32>,
}

impl NextQueue {
    /// An empty queue.
    pub fn new() -> Self {
        NextQueue::default()
    }

    /// Works the queue out again for the rows and scores at stream time `now_s` in `epoch` of the radar.
    pub fn update(&mut self, now_s: f64, epoch: u32, rows: &[RadarRow], scores: &[Score]) {
        if epoch != self.epoch {
            *self = NextQueue {
                epoch,
                ..NextQueue::default()
            };
        }
        self.alive = rows
            .iter()
            .map(|r| (r.channel, r.phase.as_ref().map(|p| p.t_end)))
            .collect();
        // a station left out comes back with its next CQ
        let alive = self.alive.clone();
        self.skipped.retain(|ch, t_skip| {
            alive.contains_key(ch)
                && !rows.iter().any(|r| {
                    r.channel == *ch
                        && r.phase
                            .as_ref()
                            .is_some_and(|p| p.kind == PhaseKind::Cq && p.t_end > *t_skip)
                })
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
        let by: BTreeMap<u32, &Score> = scores.iter().map(|s| (s.channel, s)).collect();
        let eligible = |ch: u32, q: &NextQueue| {
            by.get(&ch).is_some_and(|s| s.is_candidate())
                && Some(ch) != q.pinned
                && !q.skipped.contains_key(&ch)
        };
        self.candidates = scores
            .iter()
            .filter(|s| eligible(s.channel, self))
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
        let mut free: Vec<&Score> = scores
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
            let mut outsiders: Vec<&Score> = free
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

    fn in_queue(&self, c: u32) -> bool {
        self.pinned == Some(c) || self.slots.contains(&c)
    }

    /// The current choice: the one made, or the pinned station, or the first proposal.
    fn current(&self) -> Option<u32> {
        self.selected
            .or(self.pinned)
            .or(self.slots.first().copied())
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
            if !self.in_queue(c) && a.kind != ActionKind::Back {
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
                self.skipped.insert(c, t);
                self.slots.retain(|x| *x != c);
                if self.selected == Some(c) {
                    self.selected = None;
                }
                Outcome::Applied
            }
            ActionKind::Back => {
                let Some(p) = self.previous.filter(|p| self.in_queue(*p)) else {
                    return Outcome::Cancelled;
                };
                self.previous = before.filter(|b| *b != p);
                self.selected = Some(p);
                Outcome::Applied
            }
        };
        self.freeze_until = now_s + ACTION_FREEZE_S;
        out
    }

    /// The queue as it is drawn.
    pub fn view(&self) -> QueueView {
        QueueView {
            epoch: self.epoch,
            pinned: self.pinned,
            lost: self.lost.map(|(c, _)| c),
            slots: self.slots.clone(),
            selected: self.current(),
            can_back: self.previous.is_some_and(|p| self.in_queue(p)),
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

    /// The preferences.
    pub fn profile(&self) -> Profile {
        self.profile
    }

    /// Scores the rows and works the queue out (at stream time `now_s`, in `epoch` of the radar); the view is what is drawn.
    pub fn update(&mut self, now_s: f64, epoch: u32, rows: &[RadarRow]) -> SapView {
        let scores = score_rows(rows, &self.profile);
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

    /// The queue (for the measurement).
    pub fn queue(&self) -> &NextQueue {
        &self.queue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radar::{Doubt, PhaseSource, RadarCall, RadarPhase};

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
            last_read_s: Some(100.0),
            age_s: Some(2.0),
            freshness: Freshness::Live,
            closed_for_s: None,
            wpm: Some(22.0),
            baud: None,
            shift_hz: None,
            snr_db: Some(14.0),
            doubt: None,
            tail: String::new(),
            phase: None,
            cq_count: 0,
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
    fn the_repeated_cq_counts_up_to_four_and_the_quiet_strategy_prefers_it() {
        let p = Profile {
            own_wpm: 22.0,
            strategy: Strategy::Quiet,
        };
        let one = score_row(
            &with_phase(
                RadarRow {
                    cq_count: 1,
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
}
