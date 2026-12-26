//! Measurement of the choice of the next station (FUNC2.5): a simulation of events with no sound. A slice of a contest band has run
//! stations with known phases, levels and worth; the spots of the logger are old, shifted, busted or of stations that cannot be heard
//! here; the own reading makes mistakes. One operator hunts for an hour: logs a contact, presses the key, looks whether the target is good.
//!
//! `cargo run --release -p cw-lang --example chaser_eval -- <seed> <sessions> [spot_minutes]`
//!
//! A target is good when the station of that callsign is there (within 250 Hz), can be heard, is not in the log and listens for a call at
//! some moment within 8 s of the tuning. Three measures: the share of good targets, the time from a logged contact to the first good
//! target, the multipliers that could be heard and were not worked. The thresholds C1 to C6 are in `docs/QUESTIONS.md`
//! ("FUNC2.5"); the assumptions are in `docs/results/func25-wybor-stacji.md`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_lang::chase::{self, ChaseBoard, PhaseSeen, Reading, SpotSeen, Station};
use cw_lang::radar::PhaseKind;
use cw_lang::sap::{Action, ActionKind};
use std::collections::{BTreeMap, BTreeSet};

/// The length of a session, the slice of the band (kHz) and the mean number of run stations in it.
const SESSION_S: f64 = 3600.0;
const SLICE_KHZ: f64 = 100.0;
const STATIONS: f64 = 100.0;
/// Warm-up before the operator starts: the spots and the readings are there already.
const WARM_S: f64 = 900.0;
const LIFE_S: f64 = 900.0;
const COUNTRIES: usize = 100;
/// 40 % of the events spotted by European skimmers had no signal in our recording (`wnioski-pomiary-cqww26.md`).
const P_AUDIBLE: f64 = 0.6;
/// The share of false callsigns in the own reading: precision 0,706 (`m20-sat.md`), a lower bound.
const PRECISION: f64 = 0.706;
/// The Radar recognised 0,946 of the CQ transmissions (T50.2, F2); the other two are assumptions.
const P_CQ_READ: f64 = 0.946;
const P_EXCH_READ: f64 = 0.9;
const P_TU_READ: f64 = 0.8;
const DECODERS: f64 = 32.0;
const GOOD_WITHIN_S: f64 = 8.0;
const FILTER_KHZ: f64 = 0.25;
const PASSBAND_KHZ: f64 = 1.2;
const TUNE_S: f64 = 1.0;
/// What a bad target costs: the operator listens this long before giving up.
const BAD_COST_S: f64 = 10.0;
const QSO_S: f64 = 15.0;
/// The receiver does not hear the band while the operator transmits (the first part of the own contact).
const DEAF_S: f64 = 5.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Cq,
    Exchange,
    Closing,
}

#[derive(Clone, Copy)]
struct Over {
    t0: f64,
    t1: f64,
    kind: Kind,
    /// The Radar recognises the phase.
    known: bool,
}

/// A run station as it really is.
struct Truth {
    f: f64,
    on: f64,
    off: f64,
    audible: bool,
    snr: f32,
    country: usize,
    overs: Vec<Over>,
    listens: Vec<(f64, f64)>,
}

/// A callsign the logger or the receiver can name: of a station, or a phantom (a busted spot, a false reading).
struct Name {
    truth: usize,
    /// The callsign is really that of the station.
    real: bool,
    country: usize,
    in_log: bool,
    /// The spots: time and frequency.
    spots: Vec<(f64, f64)>,
    /// When the receiver reads this callsign (a false reading lives for a while only).
    read_from: f64,
    read_to: f64,
}

/// What the program knows of a callsign now.
#[derive(Clone, Debug)]
struct Seen {
    id: u32,
    f: f64,
    worth: Worth,
    spot_age: Option<f64>,
    /// Age of the newest reading and its level.
    heard: Option<(f64, f32)>,
    /// Seconds the frequency was listened to since the newest reading.
    listened: f64,
    /// The newest phase: kind, going on, age of its end, CQs in a row.
    phase: Option<(Kind, bool, f64, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
enum Worth {
    Mult,
    New,
    Dupe,
}

fn make_station(rng: &mut Rng, on: f64) -> Truth {
    let u = rng.f64();
    let country = ((u * u) * COUNTRIES as f64) as usize;
    let off = on + rng.exp(1.0 / LIFE_S).max(60.0);
    // a rare country has a pile-up
    let p_ans = if country >= 30 {
        rng.range(0.4, 0.95)
    } else {
        rng.range(0.1, 0.7)
    };
    let (mut overs, mut listens) = (Vec::new(), Vec::new());
    let mut t = on;
    let mut push = |rng: &mut Rng, t: &mut f64, d: f64, kind: Kind, p: f64| {
        overs.push(Over {
            t0: *t,
            t1: *t + d,
            kind,
            known: rng.bool(p),
        });
        *t += d;
    };
    while t < off {
        let d = rng.range(3.5, 6.5);
        push(rng, &mut t, d, Kind::Cq, P_CQ_READ);
        loop {
            if rng.bool(p_ans) {
                // a caller after 1,7 s (median), its callsign, the exchange, the other exchange, the closing
                let resp = rng.range(0.8, 2.6);
                listens.push((t, t + resp));
                t += resp + rng.range(1.0, 2.0);
                let d = rng.range(2.5, 4.0);
                push(rng, &mut t, d, Kind::Exchange, P_EXCH_READ);
                t += rng.range(2.5, 4.5);
                let d = rng.range(1.0, 2.0);
                push(rng, &mut t, d, Kind::Closing, P_TU_READ);
            } else {
                let w = rng.range(2.0, 8.0);
                listens.push((t, t + w));
                t += w;
                break;
            }
        }
    }
    Truth {
        f: rng.range(0.0, SLICE_KHZ),
        on,
        off,
        audible: rng.bool(P_AUDIBLE),
        snr: rng.range(6.0, 30.0) as f32,
        country,
        overs,
        listens,
    }
}

struct Band {
    truth: Vec<Truth>,
    names: Vec<Name>,
}

fn make_band(rng: &mut Rng) -> Band {
    let end = WARM_S + SESSION_S;
    let mut truth = Vec::new();
    // stations already there at the start of the warm-up, then arrivals that keep the mean
    for _ in 0..STATIONS as usize {
        truth.push(make_station(rng, 0.0));
    }
    let mut t = 0.0;
    loop {
        t += rng.exp(STATIONS / LIFE_S);
        if t > end {
            break;
        }
        truth.push(make_station(rng, t));
    }
    let mut names = Vec::new();
    for (i, s) in truth.iter().enumerate() {
        let mut spots = Vec::new();
        let mut busts: Vec<(f64, f64)> = Vec::new();
        if rng.bool(0.9) {
            let mut t = s.on + rng.exp(1.0 / 60.0);
            while t < s.off {
                let off = if rng.bool(0.07) {
                    rng.range(0.3, 1.0) * if rng.bool(0.5) { 1.0 } else { -1.0 }
                } else {
                    rng.range(-0.1, 0.1)
                };
                if rng.bool(0.04) {
                    busts.push((t, s.f + off));
                } else {
                    spots.push((t, s.f + off));
                }
                t += rng.exp(1.0 / 180.0);
            }
        }
        names.push(Name {
            truth: i,
            real: true,
            country: s.country,
            in_log: rng.bool(0.2),
            spots,
            read_from: s.on,
            read_to: s.off,
        });
        for b in busts {
            names.push(Name {
                truth: i,
                real: false,
                country: rng.int_range(0, COUNTRIES as i64 - 1) as usize,
                in_log: false,
                spots: vec![b],
                read_from: 0.0,
                read_to: 0.0,
            });
        }
        // a false reading of our own, spotted by us only; the logger is assumed to give it a worth like any other
        if s.audible && rng.bool((1.0 - PRECISION) / PRECISION) {
            let from = rng.range(s.on, s.off);
            names.push(Name {
                truth: i,
                real: false,
                country: rng.int_range(0, COUNTRIES as i64 - 1) as usize,
                in_log: false,
                spots: Vec::new(),
                read_from: from,
                read_to: (from + 90.0).min(s.off),
            });
        }
    }
    Band { truth, names }
}

/// How the program hears the band.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ears {
    /// An SDR over the whole slice with 32 decoders.
    Sdr,
    /// The sound of the radio only.
    Radio,
}

trait Chooser {
    /// Once a second of the simulation.
    fn step(&mut self, now: f64, seen: &[Seen]);
    /// The key is pressed: the target and its frequency.
    fn choose(&mut self, now: f64, radio: f64, band: &Band, seen: &[Seen]) -> Option<(u32, f64)>;
    /// The target was no good, or was worked.
    fn done(&mut self, now: f64, id: u32);
    /// Changes of the first place, when the chooser counts them.
    fn changes(&self) -> u32 {
        0
    }
}

/// What the logger has already: the next multiplier up the band, else the next new station. The operator deletes a spot that was no good,
/// so it does not come back before the next spot of that station (without this the reference goes round the same bad spots).
#[derive(Default)]
struct UpTheBand {
    /// The spots that were no good: when the station was tried.
    tried: BTreeMap<u32, f64>,
}
impl Chooser for UpTheBand {
    fn step(&mut self, _: f64, _: &[Seen]) {}
    fn choose(&mut self, now: f64, radio: f64, _: &Band, seen: &[Seen]) -> Option<(u32, f64)> {
        [Worth::Mult, Worth::New].into_iter().find_map(|w| {
            seen.iter()
                .filter(|s| s.worth == w)
                .filter(|s| {
                    s.spot_age
                        .is_some_and(|a| self.tried.get(&s.id).is_none_or(|t| now - a > *t))
                })
                .map(|s| ((s.f - radio - 0.01).rem_euclid(SLICE_KHZ), s))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, s)| (s.id, s.f))
        })
    }
    fn done(&mut self, now: f64, id: u32) {
        self.tried.insert(id, now);
    }
}

/// The most any choice could do: it knows the truth.
struct Ceiling;
impl Chooser for Ceiling {
    fn step(&mut self, _: f64, _: &[Seen]) {}
    fn choose(&mut self, now: f64, _: f64, band: &Band, seen: &[Seen]) -> Option<(u32, f64)> {
        seen.iter()
            .filter(|s| s.worth != Worth::Dupe && good(band, s.id, s.f, now + TUNE_S).is_some())
            .min_by_key(|s| (s.worth, s.id))
            .map(|s| (s.id, s.f))
    }
    fn done(&mut self, _: f64, _: u32) {}
}

/// The choice of the program (`cw_lang::chase`).
#[derive(Default)]
struct Chaser {
    board: ChaseBoard,
    first: Option<u32>,
    changes: u32,
    acted: bool,
}
impl Chooser for Chaser {
    fn step(&mut self, now: f64, seen: &[Seen]) {
        // the slice stands somewhere on the band, so that no frequency is zero
        let list: Vec<Station> = seen
            .iter()
            .map(|s| Station {
                id: s.id,
                call: format!("N{}", s.id),
                worth: match s.worth {
                    Worth::Mult => chase::Worth::Mult,
                    Worth::New => chase::Worth::NewStation,
                    Worth::Dupe => chase::Worth::NotWanted,
                },
                this_band: true,
                spot: s.spot_age.map(|age_s| SpotSeen {
                    freq_khz: 14000.0 + s.f,
                    age_s,
                }),
                reading: s.heard.map(|(age_s, db)| Reading {
                    freq_khz: 14000.0 + s.f,
                    age_s,
                    snr_db: Some(db),
                }),
                listened_s: s.listened,
                phase: s.phase.map(|(k, ongoing, age_s, cq_count)| PhaseSeen {
                    kind: match k {
                        Kind::Cq => PhaseKind::Cq,
                        Kind::Exchange => PhaseKind::Exchange,
                        Kind::Closing => PhaseKind::Closing,
                    },
                    ongoing,
                    age_s,
                    cq_count,
                }),
            })
            .collect();
        let first = self
            .board
            .update(now, 0, &list)
            .queue
            .slots
            .first()
            .copied();
        if first != self.first && !std::mem::take(&mut self.acted) && now > WARM_S {
            self.changes += 1;
        }
        self.first = first;
    }
    fn choose(&mut self, _: f64, _: f64, _: &Band, seen: &[Seen]) -> Option<(u32, f64)> {
        seen.iter()
            .find(|s| Some(s.id) == self.first)
            .map(|s| (s.id, s.f))
    }
    fn done(&mut self, now: f64, id: u32) {
        let skip = Action {
            kind: ActionKind::Skip,
            epoch: 0,
            channel: Some(id),
        };
        self.board.act(skip, now);
        self.first = None;
        self.acted = true;
    }
    fn changes(&self) -> u32 {
        self.changes
    }
}

/// When the target listens for a call, if it is a good one.
fn good(band: &Band, id: u32, f: f64, t: f64) -> Option<f64> {
    let n = &band.names[id as usize];
    let s = &band.truth[n.truth];
    if !n.real || !s.audible || (s.f - f).abs() > FILTER_KHZ || t < s.on || t > s.off {
        return None;
    }
    let i = s.listens.partition_point(|l| l.1 <= t);
    s.listens
        .get(i)
        .filter(|l| l.0 <= t + GOOD_WITHIN_S)
        .map(|l| l.0.max(t))
}

#[derive(Default)]
struct Tally {
    targets: u32,
    good: u32,
    bad_gone: u32,
    bad_unheard: u32,
    bad_name: u32,
    bad_busy: u32,
    waits: Vec<f64>,
    qsos: u32,
    mults: u32,
    possible: u32,
    missed: u32,
    changes: u32,
    minutes: f64,
}

/// What the receiver has gathered of one name.
#[derive(Clone, Default)]
struct Memory {
    next_over: usize,
    last_read: Option<f64>,
    listened: f64,
    phase: Option<(usize, u32)>,
}

fn run(
    band: &Band,
    ears: Ears,
    spot_keep_s: f64,
    seed: u64,
    chooser: &mut dyn Chooser,
    out: &mut Tally,
) {
    let mut worked: BTreeSet<usize> = (0..30).collect();
    let start_worked = worked.clone();
    let mut log: BTreeSet<u32> = BTreeSet::new();
    let mut mem = vec![Memory::default(); band.names.len()];
    let block = Rng::from_seed(seed);
    let (mut radio, mut deaf) = (0.0f64, (0.0f64, 0.0f64));
    let mut now = 0.0f64;
    // the operator: busy until, the contact logged at, the outcome that waits (id, good)
    let (mut busy_until, mut logged_at) = (WARM_S, WARM_S);
    let mut pending: Option<(u32, bool)> = None;
    let mut fresh_start = true;
    while now < WARM_S + SESSION_S {
        now += 1.0;
        let audible_now = band
            .truth
            .iter()
            .filter(|s| s.audible && s.on <= now && now < s.off)
            .count() as f64;
        let deaf_now = now >= deaf.0 && now < deaf.1;
        let blk = block.fork((now / 30.0) as u64);
        // what is received in this second
        let mut seen: Vec<Seen> = Vec::new();
        for (id, n) in band.names.iter().enumerate() {
            let s = &band.truth[n.truth];
            let m = &mut mem[id];
            let spot = n.spots[..n.spots.partition_point(|x| x.0 <= now)]
                .last()
                .filter(|x| now - x.0 <= spot_keep_s)
                .copied();
            let on_air = s.audible && s.on <= now && now < s.off;
            let decoder = match ears {
                Ears::Sdr => blk
                    .fork(n.truth as u64)
                    .bool((DECODERS / audible_now.max(1.0)).min(1.0)),
                Ears::Radio => (s.f - radio).abs() <= PASSBAND_KHZ,
            } && !deaf_now;
            let reads = on_air && decoder && n.read_from <= now && now <= n.read_to;
            while let Some(o) = s.overs.get(m.next_over).filter(|o| o.t0 + 1.0 <= now) {
                if reads && o.t1 > now - 2.0 {
                    let run = match (o.kind, m.phase) {
                        (Kind::Cq, Some((i, c))) if s.overs[i].kind == Kind::Cq => c + 1,
                        (Kind::Cq, _) => 1,
                        _ => 0,
                    };
                    m.phase = o.known.then_some((m.next_over, run));
                }
                m.next_over += 1;
            }
            let keyed = m.next_over > 0 && {
                let o = &s.overs[m.next_over - 1];
                now <= o.t1 + 1.0
            };
            if reads && keyed {
                m.last_read = Some(now);
                m.listened = 0.0;
            } else {
                // an empty frequency is seen empty by the detector of the whole slice; one with a signal needs a decoder
                let f = spot.map_or(s.f, |x| x.1);
                let heard_there = match ears {
                    Ears::Sdr => (!on_air || decoder) && !deaf_now,
                    Ears::Radio => (f - radio).abs() <= PASSBAND_KHZ && !deaf_now,
                };
                // listening counts from the first spot: before it nobody said that the station is there
                let expected = n.spots.first().is_some_and(|x| x.0 <= now);
                if heard_there && (expected || m.last_read.is_some()) {
                    m.listened += 1.0;
                }
            }
            let heard = m.last_read.map(|t| now - t).filter(|a| *a <= 600.0);
            if spot.is_none() && heard.is_none() {
                continue;
            }
            let worth = if n.in_log || log.contains(&(id as u32)) {
                Worth::Dupe
            } else if worked.contains(&n.country) {
                Worth::New
            } else {
                Worth::Mult
            };
            seen.push(Seen {
                id: id as u32,
                f: if heard.is_some() {
                    s.f
                } else {
                    spot.unwrap().1
                },
                worth,
                spot_age: spot.map(|x| now - x.0),
                heard: heard.map(|a| (a, s.snr)),
                listened: m.listened,
                phase: m.phase.map(|(i, c)| {
                    let o = &s.overs[i];
                    (o.kind, now < o.t1 + 1.5, (now - o.t1).max(0.0), c)
                }),
            });
        }
        chooser.step(now, &seen);
        if now < busy_until {
            continue;
        }
        if let Some((id, ok)) = pending.take() {
            if ok {
                log.insert(id);
                let c = band.names[id as usize].country;
                out.qsos += 1;
                if worked.insert(c) {
                    out.mults += 1;
                }
                logged_at = now;
                fresh_start = true;
                // the log knows the contact at once, the list of this second is worked out again
                for s in seen.iter_mut() {
                    if s.id == id {
                        s.worth = Worth::Dupe;
                    } else if s.worth == Worth::Mult && band.names[s.id as usize].country == c {
                        s.worth = Worth::New;
                    }
                }
                chooser.step(now, &seen);
            }
            chooser.done(now, id);
        }
        let Some((id, f)) = chooser.choose(now, radio, band, &seen) else {
            continue;
        };
        radio = f;
        out.targets += 1;
        let t = now + TUNE_S;
        let dupe = seen.iter().any(|s| s.id == id && s.worth == Worth::Dupe);
        match good(band, id, f, t).filter(|_| !dupe) {
            Some(at) => {
                out.good += 1;
                if fresh_start {
                    out.waits.push(t - logged_at);
                    fresh_start = false;
                }
                deaf = (at, at + DEAF_S);
                busy_until = at + QSO_S;
                pending = Some((id, true));
            }
            None => {
                let n = &band.names[id as usize];
                let s = &band.truth[n.truth];
                if !n.real {
                    out.bad_name += 1;
                } else if t < s.on || t > s.off || (s.f - f).abs() > FILTER_KHZ {
                    out.bad_gone += 1;
                } else if !s.audible {
                    out.bad_unheard += 1;
                } else {
                    out.bad_busy += 1;
                }
                busy_until = t + BAD_COST_S;
                pending = Some((id, false));
            }
        }
    }
    // the multipliers that could be heard for a minute at least during the hunt
    let possible: BTreeSet<usize> = band
        .names
        .iter()
        .filter(|n| n.real && !n.in_log)
        .map(|n| &band.truth[n.truth])
        .filter(|s| {
            s.audible
                && !start_worked.contains(&s.country)
                && s.off.min(WARM_S + SESSION_S) - s.on.max(WARM_S) >= 60.0
        })
        .map(|s| s.country)
        .collect();
    out.possible += possible.len() as u32;
    out.missed += possible.difference(&worked).count() as u32;
    out.changes += chooser.changes();
    out.minutes += SESSION_S / 60.0;
}

fn quantile(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 - 1.0) * q).round() as usize)
        .copied()
        .unwrap_or(f64::NAN)
}

type Make = fn() -> Box<dyn Chooser>;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1);
    let n: u64 = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(40);
    let keep: f64 = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(10.0) * 60.0;
    let choosers: Vec<(&str, Make)> = vec![
        ("up the band", || Box::new(UpTheBand::default())),
        ("mults first", || Box::new(Chaser::default())),
        ("heard first", || {
            let mut c = Chaser::default();
            c.board.set_order(chase::Order::HeardFirst);
            Box::new(c)
        }),
        ("ceiling", || Box::new(Ceiling)),
    ];
    println!(
        "seed {seed}, {n} sessions of 60 min, spots kept {} min",
        keep / 60.0
    );
    let mut table: BTreeMap<(usize, usize), Tally> = BTreeMap::new();
    let ears = [Ears::Sdr, Ears::Radio];
    for k in 0..n {
        let band = make_band(&mut Rng::from_seed(seed).fork(k));
        for (e, ear) in ears.iter().enumerate() {
            for (c, (_, make)) in choosers.iter().enumerate() {
                let t = table.entry((e, c)).or_default();
                run(&band, *ear, keep, seed ^ (k << 20), &mut *make(), t);
            }
        }
    }
    for ((e, c), t) in &mut table {
        let mean = t.waits.iter().sum::<f64>() / t.waits.len().max(1) as f64;
        println!(
            "{:?} | {:<12} | good {}/{} = {:.3} | to first good: mean {:.1} p50 {:.1} p90 {:.1} s | missed mults {}/{} = {:.3} | QSO/h {:.1} mults/h {:.1} | bad: name {} gone {} unheard {} busy {} | first place {:.2}/min",
            ears[*e],
            choosers[*c].0,
            t.good,
            t.targets,
            f64::from(t.good) / f64::from(t.targets.max(1)),
            mean,
            quantile(&mut t.waits, 0.5),
            quantile(&mut t.waits, 0.9),
            t.missed,
            t.possible,
            f64::from(t.missed) / f64::from(t.possible.max(1)),
            f64::from(t.qsos) / n as f64,
            f64::from(t.mults) / n as f64,
            t.bad_name,
            t.bad_gone,
            t.bad_unheard,
            t.bad_busy,
            f64::from(t.changes) / t.minutes,
        );
    }
}
