//! The Chaser (FUNC2, FUNC2.5): which station to work next. One pure function puts together what the logger knows (is the station worth
//! a contact), what the own receiver knows (can it be heard here) and the phase of its contact (does it listen for a call now), and
//! gives an ordered list of targets, each with its reasons.
//!
//! The module does nothing by itself: no socket, no radio, no window. The places, the hold against flicker and the actions are those of
//! the queue "Next Best Station" ([`crate::sap::NextQueue`]), not a second queue. The rules, the order and the thresholds:
//! `docs/SPEC.md` §26.7, `docs/QUESTIONS.md` (entry "FUNC2.5") and `docs/results/func25-wybor-stacji.md`.
//!
//! What it says and does not say:
//! - the worth comes from the logger only; the program counts no multipliers;
//! - "heard" is a reading of the same callsign, never a signal alone;
//! - "listened and not heard" needs [`NOT_HEARD_S`] of listening on that frequency, anything less is "not checked";
//! - a probable end of a contact stays a supposition ([`Reason::fact`] is `false`).

use crate::radar::{PhaseKind, RECENT_S};
use crate::sap::{level_value, Action, NextQueue, Outcome, QueueItem, QueueView, CQ_STALE_S};
use serde::Serialize;

/// The version of the rules; it is in the JSON.
pub const VERSION: &str = "chase-2";
/// A station counts as heard now while its newest reading is at most this old (seconds): the radar's "recent".
pub const HEARD_NOW_S: f64 = RECENT_S;
/// A reading older than this (seconds) says nothing any more.
pub const HEARD_KEEP_S: f64 = 600.0;
/// "Listened and not heard" needs this many seconds of listening since the newest reading (or the first spot).
pub const NOT_HEARD_S: f64 = 60.0;
/// A spot older than this (seconds) is no reason to go to a station that was not heard here.
pub const SPOT_KEEP_S: f64 = 600.0;

/// A station counts as free up to this long after the end of its CQ or of its contact (seconds). The age goes with the reason, so the
/// operator sees how old the CQ is; the shorter window of 8 s made the first place change more often and found no more stations.
pub const FREE_S: f64 = CQ_STALE_S;
/// How long a besieged multiplier is left alone, seconds (FUNC2.8).
pub const POSTPONE_S: f64 = 90.0;

/// What a contact with the station is worth, as the logger says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Worth {
    /// Two multipliers at once.
    DoubleMult,
    /// A multiplier.
    Mult,
    /// A station not worked yet.
    NewStation,
    /// The logger said nothing of it.
    Unknown,
    /// Worked already, a busted callsign, or an entry that is not a station to call: never proposed.
    NotWanted,
}

impl Worth {
    /// Whether it is a multiplier.
    pub fn is_mult(self) -> bool {
        matches!(self, Worth::DoubleMult | Worth::Mult)
    }
}

/// The newest spot of the station by somebody else than this program.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SpotSeen {
    /// The frequency of the spot, kHz.
    pub freq_khz: f64,
    /// Its age, seconds.
    pub age_s: f64,
}

/// The newest reading of the callsign by the own receiver.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Reading {
    /// The measured frequency, kHz.
    pub freq_khz: f64,
    /// Its age, seconds.
    pub age_s: f64,
    /// The level, dB (a first measure, as in the Radar), if there is one.
    pub snr_db: Option<f32>,
}

/// The phase of the newest transmission, as the Radar reads it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PhaseSeen {
    /// The phase.
    pub kind: PhaseKind,
    /// The transmission is still going on.
    pub ongoing: bool,
    /// Seconds since its last character.
    pub age_s: f64,
    /// CQ transmissions in a row, the newest included.
    pub cq_count: u32,
}

/// A station as the caller has put it together from the spots and the own reception.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Station {
    /// The key of the station: the same from one list to the next.
    pub id: u32,
    /// The callsign.
    pub call: String,
    /// What the logger says it is worth.
    pub worth: Worth,
    /// It is on the band of the radio.
    pub this_band: bool,
    /// The newest spot of others, if any.
    pub spot: Option<SpotSeen>,
    /// The newest reading here, if any.
    pub reading: Option<Reading>,
    /// Seconds the receiver listened to its frequency since the newest reading; without one, since the first spot of the
    /// station (listening before it says nothing: the station may not have been there yet).
    pub listened_s: f64,
    /// The phase, when it is known.
    pub phase: Option<PhaseSeen>,
}

/// Whether the station can be heard here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Heard {
    /// Read within [`HEARD_NOW_S`].
    Now,
    /// Read earlier, within [`HEARD_KEEP_S`].
    Earlier,
    /// Listened for [`NOT_HEARD_S`] at least and not read.
    NotHeard,
    /// Not listened to long enough to say.
    NotChecked,
}

/// Whether the station can be called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Free {
    /// A CQ has just ended (a fact).
    Waiting,
    /// The CQ goes on (a fact).
    CallingCq,
    /// The CQ was repeated with no contact between (a fact).
    RepeatsCq,
    /// The contact probably ends (a supposition).
    Ending,
    /// In a contact (a fact).
    InContact,
    /// Not known.
    Unknown,
}

impl Free {
    /// Whether the station can be called now or in a moment.
    pub fn is_free(self) -> bool {
        !matches!(self, Free::InContact | Free::Unknown)
    }
}

/// What stands higher in the list (chosen on 2026-12-23: a setting, the multipliers first by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Every multiplier before every other station, also one that was not checked here.
    #[default]
    MultsFirst,
    /// Every station that is heard before a multiplier that was not checked: more contacts, fewer multipliers.
    HeardFirst,
}

impl Order {
    /// The orders in the order of the choice.
    pub const ALL: [Order; 2] = [Order::MultsFirst, Order::HeardFirst];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Order::MultsFirst => "mults_first",
            Order::HeardFirst => "heard_first",
        }
    }

    /// Parses a stored name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Order> {
        Order::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// The group of a target, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Heard and free.
    HeardFree,
    /// Heard, but in a contact, or nobody knows.
    HeardBusy,
    /// A multiplier that was not checked here.
    Unchecked,
}

/// Why a station is not a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// The logger does not want it ([`Worth::NotWanted`]).
    NotWanted,
    /// Another band, and the operator did not ask for other bands.
    OtherBand,
    /// Listened and not heard.
    NotHeard,
    /// Not heard here and not a multiplier with a fresh spot.
    NothingKnown,
}

/// What a reason says; the words are the languages'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    /// Two multipliers.
    DoubleMult,
    /// A multiplier.
    Mult,
    /// A new station.
    NewStation,
    /// Heard now (value: dB).
    HeardNow,
    /// Heard earlier (value: seconds ago).
    HeardEarlier,
    /// Not checked here.
    NotChecked,
    /// The CQ has just ended (value: seconds ago).
    CqEnded,
    /// Calls CQ now.
    CqGoing,
    /// Repeats CQ (value: how many in a row).
    CqRepeated,
    /// The contact probably ends (a supposition).
    Ending,
    /// In a contact.
    InContact,
    /// Read here and spotted by others.
    Confirmed,
    /// Read only here: the callsign may be wrong.
    OnlyHere,
}

/// A reason with its number and whether it is a fact or a supposition.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Reason {
    /// What it says.
    pub kind: ReasonKind,
    /// The number it carries, if any.
    pub value: Option<f32>,
    /// A fact (`true`) or a supposition.
    pub fact: bool,
}

/// A target: a station worth going to, where it is and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    /// The key of the station.
    pub id: u32,
    /// The callsign.
    pub call: String,
    /// Where to go, kHz: the own measurement when there is one, else the spot.
    pub freq_khz: f64,
    /// The group.
    pub group: Group,
    /// The worth.
    pub worth: Worth,
    /// Whether it can be heard.
    pub heard: Heard,
    /// Whether it can be called.
    pub free: Free,
    /// The points within the group and the worth, 0 to 100.
    pub points: u32,
    /// The reasons, the most important first.
    pub reasons: Vec<Reason>,
}

impl Target {
    /// The class for the queue: the group, then the worth; with the multipliers first, they come before all the others.
    fn tier(&self, order: Order) -> u8 {
        let others = order == Order::MultsFirst && !self.worth.is_mult();
        u8::from(others) * 64 + self.group as u8 * 8 + self.worth as u8
    }
}

/// Whether the station can be heard here.
pub fn heard_of(s: &Station) -> Heard {
    // every comparison with a time that is not a number is false: it is no reading and no listening
    match s.reading.map(|r| r.age_s) {
        Some(a) if a <= HEARD_NOW_S => Heard::Now,
        _ if s.listened_s >= NOT_HEARD_S => Heard::NotHeard,
        Some(a) if a <= HEARD_KEEP_S => Heard::Earlier,
        _ => Heard::NotChecked,
    }
}

/// Whether the station can be called: the phase of its newest transmission against its age.
pub fn free_of(phase: Option<&PhaseSeen>) -> Free {
    let Some(p) = phase else {
        return Free::Unknown;
    };
    let fresh = p.ongoing || p.age_s <= FREE_S;
    match p.kind {
        PhaseKind::Cq if fresh && p.cq_count >= 2 => Free::RepeatsCq,
        PhaseKind::Cq if p.ongoing => Free::CallingCq,
        PhaseKind::Cq if fresh => Free::Waiting,
        PhaseKind::Closing if fresh => Free::Ending,
        PhaseKind::Exchange | PhaseKind::Repeat if p.ongoing || p.age_s <= RECENT_S => {
            Free::InContact
        }
        _ => Free::Unknown,
    }
}

/// Judges one station: a target with its reasons, or why it is none.
pub fn judge(s: &Station, other_bands: bool) -> Result<Target, LeftOut> {
    if s.worth == Worth::NotWanted {
        return Err(LeftOut::NotWanted);
    }
    if !s.this_band && !other_bands {
        return Err(LeftOut::OtherBand);
    }
    let heard = heard_of(s);
    // a phase of a station that is not heard now is history
    let free = match heard {
        Heard::Now => free_of(s.phase.as_ref()),
        _ => Free::Unknown,
    };
    let (group, freq_khz) = match (heard, s.reading, s.spot) {
        (Heard::NotHeard, ..) => return Err(LeftOut::NotHeard),
        (Heard::Now | Heard::Earlier, Some(r), _) => (
            if free.is_free() {
                Group::HeardFree
            } else {
                Group::HeardBusy
            },
            r.freq_khz,
        ),
        (_, _, Some(p)) if s.worth.is_mult() && p.age_s <= SPOT_KEEP_S => {
            (Group::Unchecked, p.freq_khz)
        }
        _ => return Err(LeftOut::NothingKnown),
    };
    if !freq_khz.is_finite() || freq_khz <= 0.0 {
        return Err(LeftOut::NothingKnown);
    }
    Ok(Target {
        id: s.id,
        call: s.call.clone(),
        freq_khz,
        group,
        worth: s.worth,
        heard,
        free,
        points: points_of(s, group, free),
        reasons: reasons_of(s, heard, free),
    })
}

/// The share `x` of `whole` left, 1 at nothing and 0 from `whole` up.
fn left(x: f64, whole: f64) -> f64 {
    (1.0 - x / whole).clamp(0.0, 1.0)
}

/// The points within a group and a worth: confirmed by a spot 40, the phase 30, how fresh the evidence is 20, the level 10.
fn points_of(s: &Station, group: Group, free: Free) -> u32 {
    let spotted = s.spot.is_some_and(|p| p.age_s <= SPOT_KEEP_S);
    let confirmed = if group != Group::Unchecked && spotted {
        40.0
    } else {
        0.0
    };
    let phase = 30.0
        * match free {
            Free::RepeatsCq => 1.0,
            Free::Waiting => 0.9,
            Free::CallingCq => 0.8,
            Free::Ending => 0.6,
            Free::Unknown => 0.3,
            Free::InContact => 0.0,
        };
    let fresh = 20.0
        * match (group, s.reading, s.spot) {
            (Group::Unchecked, _, Some(p)) => left(p.age_s, SPOT_KEEP_S),
            (_, Some(r), _) => left(r.age_s, HEARD_KEEP_S),
            _ => 0.0,
        };
    let level = 10.0
        * s.reading
            .and_then(|r| r.snr_db)
            .map_or(0.0, |d| f64::from(level_value(d)));
    (confirmed + phase + fresh + level).round() as u32
}

/// Why the station is a target: the worth, the hearing, the phase, the evidence.
fn reasons_of(s: &Station, heard: Heard, free: Free) -> Vec<Reason> {
    let mut out = Vec::new();
    let mut push = |kind, value, fact| out.push(Reason { kind, value, fact });
    match s.worth {
        Worth::DoubleMult => push(ReasonKind::DoubleMult, None, true),
        Worth::Mult => push(ReasonKind::Mult, None, true),
        Worth::NewStation => push(ReasonKind::NewStation, None, true),
        Worth::Unknown | Worth::NotWanted => {}
    }
    match heard {
        Heard::Now => push(ReasonKind::HeardNow, s.reading.and_then(|r| r.snr_db), true),
        Heard::Earlier => push(
            ReasonKind::HeardEarlier,
            s.reading.map(|r| r.age_s as f32),
            true,
        ),
        Heard::NotChecked | Heard::NotHeard => push(ReasonKind::NotChecked, None, true),
    }
    let phase = s.phase.as_ref();
    match free {
        Free::Waiting => push(ReasonKind::CqEnded, phase.map(|p| p.age_s as f32), true),
        Free::CallingCq => push(ReasonKind::CqGoing, None, true),
        Free::RepeatsCq => push(
            ReasonKind::CqRepeated,
            phase.map(|p| p.cq_count as f32),
            true,
        ),
        Free::Ending => push(ReasonKind::Ending, None, false),
        Free::InContact => push(ReasonKind::InContact, None, true),
        Free::Unknown => {}
    }
    if s.reading.is_some() {
        if s.spot.is_some_and(|p| p.age_s <= SPOT_KEEP_S) {
            push(ReasonKind::Confirmed, None, true);
        } else {
            push(ReasonKind::OnlyHere, None, true);
        }
    }
    out
}

/// The targets of a list of stations, best first (the order chosen, the group, the worth, the points, the key).
pub fn targets(stations: &[Station], other_bands: bool, order: Order) -> Vec<Target> {
    let mut out: Vec<Target> = stations
        .iter()
        .filter_map(|s| judge(s, other_bands).ok())
        .collect();
    out.sort_by_key(|t| (t.tier(order), std::cmp::Reverse(t.points), t.id));
    out
}

/// Everything there is to draw: the targets and the places of the queue.
#[derive(Clone, Debug, Serialize)]
pub struct ChaseView {
    /// The version of the rules.
    pub version: &'static str,
    /// All the targets, best first (without the hold of the queue).
    pub targets: Vec<Target>,
    /// The queue; its keys are [`Station::id`].
    pub queue: QueueView,
}

/// The targets and the queue together.
#[derive(Clone, Debug, Default)]
pub struct ChaseBoard {
    other_bands: bool,
    order: Order,
    queue: NextQueue,
    epoch: u32,
    /// The stations left for a while and the time each comes back.
    postponed: std::collections::BTreeMap<u32, f64>,
}

impl ChaseBoard {
    /// A board for the band of the radio only, the multipliers first.
    pub fn new() -> Self {
        ChaseBoard::default()
    }

    /// Lets targets of other bands in, or not (the default: another band is another antenna and the limits of the rules).
    pub fn set_other_bands(&mut self, on: bool) {
        self.other_bands = on;
    }

    /// Sets what stands higher in the list.
    pub fn set_order(&mut self, order: Order) {
        self.order = order;
    }

    /// Leaves a besieged station (`crate::tunecheck::TuneCheck::besieged`) out of the queue for [`POSTPONE_S`]; it stays in the list.
    pub fn postpone(&mut self, id: u32, now_s: f64) {
        self.postponed.insert(id, now_s + POSTPONE_S);
    }

    /// Works the targets and the queue out again at time `now_s`; a new `epoch` empties the queue.
    pub fn update(&mut self, now_s: f64, epoch: u32, stations: &[Station]) -> ChaseView {
        if epoch != self.epoch {
            self.epoch = epoch;
            self.postponed.clear();
        }
        self.postponed.retain(|_, until| now_s < *until);
        let list = targets(stations, self.other_bands, self.order);
        let by: std::collections::BTreeMap<u32, &Target> = list.iter().map(|t| (t.id, t)).collect();
        let items: Vec<QueueItem> = stations
            .iter()
            .map(|s| {
                let t = by.get(&s.id);
                // left out: comes back with its next CQ, or with a new spot when it is not heard here
                let cq = s
                    .phase
                    .filter(|p| p.kind == PhaseKind::Cq)
                    .map(|p| now_s - p.age_s);
                let spot = s
                    .spot
                    .filter(|_| heard_of(s) != Heard::Now)
                    .map(|p| now_s - p.age_s);
                QueueItem {
                    channel: s.id,
                    tier: t.map_or(u8::MAX, |t| t.tier(self.order)),
                    points: t.map_or(0, |t| t.points),
                    candidate: t.is_some() && !self.postponed.contains_key(&s.id),
                    skip_t: None,
                    wake_t: cq.into_iter().chain(spot).reduce(f64::max),
                }
            })
            .collect();
        self.queue.update_items(now_s, epoch, &items);
        ChaseView {
            version: VERSION,
            queue: self.queue.view(),
            targets: list,
        }
    }

    /// An action of the operator on the queue (see [`NextQueue::act`]).
    pub fn act(&mut self, a: Action, now_s: f64) -> Outcome {
        self.queue.act(a, now_s)
    }

    /// The second look, at the moment the key is pressed: the window after a CQ is short. The target `shown` as it is now, or `None` when
    /// the station is no target any more or is in a worse group than the one on the screen.
    pub fn recheck(&self, shown: &Target, stations: &[Station]) -> Option<Target> {
        let s = stations.iter().find(|s| s.id == shown.id)?;
        judge(s, self.other_bands)
            .ok()
            .filter(|t| t.group <= shown.group && t.call == shown.call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sap::{ActionKind, HOLD_S, QUEUE_LEN};

    /// A new station read now, spotted, in the middle of nothing known.
    fn station(id: u32) -> Station {
        Station {
            id,
            call: format!("DL{id}ABC"),
            worth: Worth::NewStation,
            this_band: true,
            spot: Some(SpotSeen {
                freq_khz: 14020.1,
                age_s: 60.0,
            }),
            reading: Some(Reading {
                freq_khz: 14020.02,
                age_s: 2.0,
                snr_db: Some(15.0),
            }),
            listened_s: 0.0,
            phase: None,
        }
    }

    #[test]
    fn a_postponed_station_comes_back_after_its_time() {
        let mut b = ChaseBoard::new();
        let list = [station(1), station(2)];
        assert_eq!(b.update(0.0, 0, &list).queue.slots, vec![1, 2]);
        b.postpone(1, 0.0);
        let v = b.update(1.0, 0, &list);
        assert_eq!((v.queue.slots, v.targets.len()), (vec![2], 2));
        assert_eq!(b.update(POSTPONE_S - 1.0, 0, &list).queue.slots, vec![2]);
        assert_eq!(b.update(POSTPONE_S, 0, &list).queue.slots.len(), 2);
        b.postpone(1, POSTPONE_S);
        assert_eq!(
            b.update(POSTPONE_S + 1.0, 1, &list).queue.slots.len(),
            2,
            "a new epoch"
        );
    }

    fn phase(kind: PhaseKind, ongoing: bool, age_s: f64, cq_count: u32) -> Option<PhaseSeen> {
        Some(PhaseSeen {
            kind,
            ongoing,
            age_s,
            cq_count,
        })
    }

    /// A multiplier known from a spot only.
    fn spotted(id: u32) -> Station {
        Station {
            worth: Worth::Mult,
            reading: None,
            ..station(id)
        }
    }

    fn ids(v: &[Target]) -> Vec<u32> {
        v.iter().map(|t| t.id).collect()
    }

    fn has(t: &Target, kind: ReasonKind) -> bool {
        t.reasons.iter().any(|r| r.kind == kind)
    }

    #[test]
    fn the_groups_come_in_the_order_of_the_plan_and_a_multiplier_before_a_new_station() {
        let free = phase(PhaseKind::Cq, false, 2.0, 1);
        let busy = phase(PhaseKind::Exchange, false, 2.0, 0);
        let mk = |id, worth, phase| Station {
            worth,
            phase,
            ..station(id)
        };
        let list = [
            spotted(1),
            mk(2, Worth::NewStation, busy),
            mk(3, Worth::Mult, busy),
            mk(4, Worth::Unknown, free),
            mk(5, Worth::NewStation, free),
            mk(6, Worth::Mult, free),
            mk(7, Worth::DoubleMult, free),
        ];
        // the multipliers first is the default
        assert_eq!(
            ids(&targets(&list, false, Order::default())),
            [7, 6, 3, 1, 5, 4, 2]
        );
        let t = targets(&list, false, Order::HeardFirst);
        assert_eq!(ids(&t), [7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(t[0].group, Group::HeardFree);
        assert_eq!(t[4].group, Group::HeardBusy);
        assert_eq!(t[6].group, Group::Unchecked);
    }

    #[test]
    fn what_the_logger_does_not_want_and_what_is_not_heard_is_no_target() {
        let mut s = station(1);
        s.worth = Worth::NotWanted;
        assert_eq!(judge(&s, false), Err(LeftOut::NotWanted));
        let mut s = station(1);
        s.this_band = false;
        assert_eq!(judge(&s, false), Err(LeftOut::OtherBand));
        assert!(judge(&s, true).is_ok());
        // a multiplier, a fresh spot, a minute of listening and nothing
        let mut s = spotted(1);
        s.listened_s = NOT_HEARD_S;
        assert_eq!(judge(&s, false), Err(LeftOut::NotHeard));
        // a new station that was not checked, and a multiplier with an old spot
        let mut s = spotted(1);
        s.worth = Worth::NewStation;
        assert_eq!(judge(&s, false), Err(LeftOut::NothingKnown));
        let mut s = spotted(1);
        s.spot = s.spot.map(|p| SpotSeen {
            age_s: SPOT_KEEP_S + 1.0,
            ..p
        });
        assert_eq!(judge(&s, false), Err(LeftOut::NothingKnown));
    }

    #[test]
    fn not_heard_is_said_only_after_a_minute_of_listening() {
        let mut s = spotted(1);
        s.listened_s = NOT_HEARD_S - 1.0;
        assert_eq!(heard_of(&s), Heard::NotChecked);
        s.listened_s = NOT_HEARD_S;
        assert_eq!(heard_of(&s), Heard::NotHeard);
        let mut s = station(1);
        assert_eq!(heard_of(&s), Heard::Now);
        s.reading = s.reading.map(|r| Reading { age_s: 300.0, ..r });
        assert_eq!(heard_of(&s), Heard::Earlier);
        s.listened_s = NOT_HEARD_S;
        assert_eq!(heard_of(&s), Heard::NotHeard, "it was there and is gone");
        s.listened_s = 0.0;
        s.reading = s.reading.map(|r| Reading {
            age_s: HEARD_KEEP_S + 1.0,
            ..r
        });
        assert_eq!(heard_of(&s), Heard::NotChecked);
    }

    #[test]
    fn the_phase_says_whether_the_station_is_free_and_the_end_stays_a_supposition() {
        let f = |k, on, age, n| free_of(phase(k, on, age, n).as_ref());
        assert_eq!(f(PhaseKind::Cq, false, 3.0, 1), Free::Waiting);
        assert_eq!(f(PhaseKind::Cq, true, 0.0, 1), Free::CallingCq);
        assert_eq!(f(PhaseKind::Cq, false, 3.0, 3), Free::RepeatsCq);
        assert_eq!(f(PhaseKind::Cq, false, FREE_S + 1.0, 3), Free::Unknown);
        assert_eq!(f(PhaseKind::Closing, false, 3.0, 0), Free::Ending);
        assert_eq!(f(PhaseKind::Exchange, false, 3.0, 0), Free::InContact);
        assert_eq!(f(PhaseKind::Repeat, true, 0.0, 0), Free::InContact);
        assert_eq!(f(PhaseKind::Exchange, false, 31.0, 0), Free::Unknown);
        assert_eq!(free_of(None), Free::Unknown);
        let mut s = station(1);
        s.phase = phase(PhaseKind::Closing, false, 3.0, 0);
        let t = judge(&s, false).unwrap();
        assert!(t
            .reasons
            .iter()
            .all(|r| r.fact != (r.kind == ReasonKind::Ending)));
        assert!(has(&t, ReasonKind::Ending));
    }

    #[test]
    fn a_phase_of_a_station_heard_long_ago_does_not_make_it_free() {
        let mut s = station(1);
        s.reading = s.reading.map(|r| Reading { age_s: 100.0, ..r });
        s.phase = phase(PhaseKind::Cq, false, 5.0, 2);
        let t = judge(&s, false).unwrap();
        assert_eq!((t.group, t.free), (Group::HeardBusy, Free::Unknown));
        assert!(has(&t, ReasonKind::HeardEarlier));
    }

    #[test]
    fn a_spot_and_a_reading_together_stand_before_a_reading_alone() {
        let a = Station {
            spot: None,
            ..station(1)
        };
        let t = targets(&[a, station(2)], false, Order::default());
        assert_eq!(ids(&t), [2, 1]);
        assert!(has(&t[0], ReasonKind::Confirmed));
        assert!(has(&t[1], ReasonKind::OnlyHere));
        // the frequency is the own measurement when there is one, else the spot
        assert!((t[0].freq_khz - 14020.02).abs() < 1e-9);
        let u = judge(&spotted(3), false).unwrap();
        assert!((u.freq_khz - 14020.1).abs() < 1e-9);
    }

    #[test]
    fn numbers_that_are_no_numbers_give_no_target_and_no_panic() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let mut s = station(1);
            s.reading = s.reading.map(|r| Reading { freq_khz: bad, ..r });
            assert_eq!(judge(&s, false), Err(LeftOut::NothingKnown));
            let mut s = spotted(1);
            s.listened_s = f64::NAN;
            s.spot = s.spot.map(|p| SpotSeen { age_s: bad, ..p });
            if let Ok(t) = judge(&s, false) {
                assert!(t.points <= 100);
            }
        }
    }

    #[test]
    fn the_points_stay_within_a_hundred() {
        let mut s = station(1);
        s.reading = s.reading.map(|r| Reading { age_s: 0.0, ..r });
        s.phase = phase(PhaseKind::Cq, false, 0.0, 9);
        assert_eq!(judge(&s, false).unwrap().points, 100);
    }

    #[test]
    fn the_places_have_the_hold_and_the_actions_of_the_queue() {
        let mut b = ChaseBoard::new();
        let mut list: Vec<Station> = (1..=5).map(station).collect();
        let v = b.update(10.0, 1, &list);
        assert_eq!(v.queue.slots, [1, 2, 3]);
        assert_eq!(v.queue.slots.len(), QUEUE_LEN);
        assert_eq!(v.targets.len(), 5);
        // the second one calls CQ: it goes up, but not before the hold
        list[1].phase = phase(PhaseKind::Cq, false, 1.0, 1);
        assert_eq!(b.update(11.0, 1, &list).queue.slots, [1, 2, 3]);
        assert_eq!(b.update(10.0 + HOLD_S, 1, &list).queue.slots, [2, 1, 3]);
        // the logger has it now: it leaves at once and the place is filled
        list[1].worth = Worth::NotWanted;
        assert_eq!(b.update(15.0, 1, &list).queue.slots, [1, 3, 4]);
        // an action with a key of another epoch does nothing
        let a = Action {
            kind: ActionKind::Next,
            epoch: 0,
            channel: None,
        };
        assert_eq!(b.act(a, 15.0), Outcome::Cancelled);
        assert_eq!(b.act(Action { epoch: 1, ..a }, 15.0), Outcome::Applied);
        assert_eq!(b.update(15.5, 1, &list).queue.selected, Some(3));
        assert_eq!(b.update(16.0, 2, &[]).queue.slots, [0u32; 0]);
    }

    #[test]
    fn a_station_left_out_comes_back_with_its_next_cq_or_a_new_spot() {
        let mut b = ChaseBoard::new();
        let mut list = vec![station(1), spotted(2)];
        list[0].phase = phase(PhaseKind::Cq, false, 5.0, 1);
        assert_eq!(b.update(100.0, 0, &list).queue.slots, [2, 1]);
        for id in [1, 2] {
            let a = Action {
                kind: ActionKind::Skip,
                epoch: 0,
                channel: Some(id),
            };
            assert_eq!(b.act(a, 100.0), Outcome::Applied);
        }
        // the same CQ and the same spot, a second later
        list[0].phase = phase(PhaseKind::Cq, false, 6.0, 1);
        list[1].spot = list[1].spot.map(|p| SpotSeen { age_s: 61.0, ..p });
        assert!(b.update(101.0, 0, &list).queue.slots.is_empty());
        list[0].phase = phase(PhaseKind::Cq, false, 0.0, 2);
        list[1].spot = list[1].spot.map(|p| SpotSeen { age_s: 0.0, ..p });
        assert_eq!(b.update(110.0, 0, &list).queue.slots, [2, 1]);
        // heard once, not heard now: a new spot is enough for it too
        let mut b = ChaseBoard::new();
        let mut s = station(3);
        s.reading = s.reading.map(|r| Reading { age_s: 200.0, ..r });
        s.phase = phase(PhaseKind::Cq, false, 200.0, 1);
        b.update(300.0, 0, std::slice::from_ref(&s));
        let a = Action {
            kind: ActionKind::Skip,
            epoch: 0,
            channel: Some(3),
        };
        assert_eq!(b.act(a, 300.0), Outcome::Applied);
        assert!(b
            .update(301.0, 0, std::slice::from_ref(&s))
            .queue
            .slots
            .is_empty());
        s.spot = s.spot.map(|p| SpotSeen { age_s: 0.0, ..p });
        assert_eq!(b.update(310.0, 0, &[s]).queue.slots, [3]);
    }

    #[test]
    fn the_second_look_refuses_a_target_that_got_worse() {
        let b = ChaseBoard::new();
        let mut s = station(1);
        s.phase = phase(PhaseKind::Cq, false, 2.0, 1);
        let shown = judge(&s, false).unwrap();
        assert_eq!(
            b.recheck(&shown, std::slice::from_ref(&s)),
            Some(shown.clone())
        );
        let mut busy = s.clone();
        busy.phase = phase(PhaseKind::Exchange, true, 0.0, 0);
        assert_eq!(b.recheck(&shown, &[busy]), None);
        let mut worked = s.clone();
        worked.worth = Worth::NotWanted;
        assert_eq!(b.recheck(&shown, &[worked]), None);
        s.call = "OK1XYZ".into();
        assert_eq!(b.recheck(&shown, &[s]), None, "another station by now");
        assert_eq!(b.recheck(&shown, &[]), None);
    }

    #[test]
    fn the_order_is_a_setting_with_stored_names() {
        for o in Order::ALL {
            assert_eq!(Order::parse(o.as_str()), Some(o));
        }
        assert_eq!(Order::parse("points"), None);
        let list = [station(1), spotted(2)];
        let mut b = ChaseBoard::new();
        assert_eq!(b.update(1.0, 0, &list).queue.slots, [2, 1]);
        let mut b = ChaseBoard::new();
        b.set_order(Order::HeardFirst);
        assert_eq!(b.update(1.0, 0, &list).queue.slots, [1, 2]);
    }

    #[test]
    fn other_bands_come_in_only_when_asked_for() {
        let mut b = ChaseBoard::new();
        let far = Station {
            this_band: false,
            ..station(1)
        };
        let list = [far];
        assert!(b.update(1.0, 0, &list).targets.is_empty());
        b.set_other_bands(true);
        assert_eq!(b.update(2.0, 0, &list).queue.slots, [1]);
    }
}
