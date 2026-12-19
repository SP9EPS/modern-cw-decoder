//! Measurement of the forecast of the end of a QSO (T50.5; procedure and thresholds in the entry of 2026-12-15 in `docs/QUESTIONS.md`,
//! "T50.5 i T50.7: pomiar bazowy i progi przed kodem"). Sessions of `qso-gen-v2-draft` are fed character by character, one channel per
//! sender, and the Radar phase of the channel is read 0,1 s after the end of every heard transmission.
//!
//! The cycle: the end of an exchange of a station (the Radar shows `Exchange` for its channel) to the end of its next closing (the Radar
//! shows `Closing`, the run station's `TU`, `73`, `SK`). What is OBSERVED (the history a forecast may use) is the time of the last
//! character the Radar saw; the TRUTH of a closing is the generator's: the stamp of the last keyed character of the closing
//! transmission of the same sender that follows the exchange with no other transmission of that sender between them.
//!
//! `cargo run --release -p cw-web --example qso_end -- <base|method> <seed> <sessions> [dev_seed dev_sessions]`
//! `base`: the baselines only (A: one constant median per emission, taken from the development seed; B: the median of the station's own
//! earlier cycles, at least `MIN_CYCLES` (the environment, 5 by default) of them). `method`: the forecast of `cw_lang::forecast` against the same truth.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::radar::{PhaseKind, RadarBoard};
use cw_sim::qsogen::{Role, Session};
use cw_sim::qsogen_v2;
use std::collections::BTreeMap;

/// Seconds after the end of a transmission at which the phase is read.
const AFTER_TX_S: f64 = 0.1;
/// Earlier cycles of a station a forecast needs.
fn min_cycles() -> usize {
    std::env::var("MIN_CYCLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Cq,
    Exchange,
    Repeat,
    Closing,
    Other,
}

fn truth(s: &Session, i: usize) -> Kind {
    let t = &s.transmissions[i];
    let words: Vec<String> = t
        .keyed
        .split_whitespace()
        .map(str::to_ascii_uppercase)
        .collect();
    let has = |w: &str| words.iter().any(|x| x == w);
    if s.exchanges.iter().any(|e| e.tx == i) {
        Kind::Exchange
    } else if has("AGN") || words.iter().any(|w| w.ends_with('?')) {
        Kind::Repeat
    } else if t.sender.role == Role::Run && (has("TU") || has("73") || has("SK")) {
        Kind::Closing
    } else if has("CQ") || (t.sender.role == Role::Run && (has("TEST") || has("UP"))) {
        Kind::Cq
    } else {
        Kind::Other
    }
}

/// The end of the keying of a transmission: the stamp of its last character that is not a word space.
fn keyed_end(s: &Session, i: usize) -> f64 {
    s.transmissions[i]
        .stamps
        .iter()
        .rev()
        .find(|(tok, _)| *tok != SPACE)
        .map_or(s.transmissions[i].t_end, |&(_, t)| t)
}

/// One cycle of the truth: the exchange transmission and the closing it leads to (the same sender, nothing of his between them).
fn truth_target(s: &Session, i: usize) -> Option<usize> {
    let call = &s.transmissions[i].sender.call;
    for (j, t) in s.transmissions.iter().enumerate().skip(i + 1) {
        if !t.heard || &t.sender.call != call || t.sender.role == Role::Operator {
            continue;
        }
        return (truth(s, j) == Kind::Closing).then_some(j);
    }
    None
}

#[derive(Default)]
struct Stats {
    errs: Vec<f64>,
    hits: u32,
    n: u32,
    width: Vec<f64>,
    lead: Vec<f64>,
}

impl Stats {
    fn add(&mut self, mid: f64, lo: f64, hi: f64, truth_end: f64, issued: f64) {
        self.errs.push((mid - truth_end).abs());
        self.n += 1;
        if lo <= truth_end && truth_end <= hi {
            self.hits += 1;
        }
        self.width.push(hi - lo);
        self.lead.push(truth_end - issued);
    }
    fn show(&self, name: &str) {
        let mut e = self.errs.clone();
        e.sort_by(f64::total_cmp);
        let q = |v: &[f64], p: f64| {
            if v.is_empty() {
                f64::NAN
            } else {
                v[((v.len() - 1) as f64 * p).round() as usize]
            }
        };
        let mut w = self.width.clone();
        w.sort_by(f64::total_cmp);
        let mut l = self.lead.clone();
        l.sort_by(f64::total_cmp);
        println!(
            "{name}: n={} median_err={:.2} p95_err={:.2} coverage={:.3} width_median={:.2} lead_median={:.2}",
            self.n,
            q(&e, 0.5),
            q(&e, 0.95),
            f64::from(self.hits) / f64::from(self.n.max(1)),
            q(&w, 0.5),
            q(&l, 0.5)
        );
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn quartiles(v: &[f64]) -> (f64, f64, f64) {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let at = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    (at(0.25), at(0.5), at(0.75))
}

/// What the Radar saw of one cycle.
struct Observed {
    /// Seconds from the end of the exchange to the end of the closing as the Radar saw them.
    dur: f64,
}

/// Feeds a session and returns, per transmission index, the phase the Radar showed 0,1 s after it (and the observed end).
fn read_session(s: &Session) -> Vec<Option<(PhaseKind, f64, u32)>> {
    let mut board = RadarBoard::new();
    board.configure(ExchangeFormat::RstZone, &s.own_call);
    let mut channels: BTreeMap<String, u32> = BTreeMap::new();
    let mut out = vec![None; s.transmissions.len()];
    for (i, t) in s.transmissions.iter().enumerate() {
        if !t.heard || t.sender.role == Role::Operator {
            continue;
        }
        let next = channels.len() as u32;
        let channel = *channels.entry(t.sender.call.clone()).or_insert(next);
        if let Some(&(_, t0)) = t.stamps.first() {
            board.on_opened(channel, 600.0 + 10.0 * f64::from(channel), t0);
        }
        for &(tok, time) in &t.stamps {
            board.on_char(channel, &DecodedChar::new(tok, time, 0.9));
        }
        board.tick(t.t_end + AFTER_TX_S);
        out[i] = board.phase(channel).map(|p| (p.kind, p.t_end, channel));
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        panic!("usage: qso_end <base|method> <seed> <sessions> [dev_seed dev_sessions]");
    }
    let method = a[1] == "method";
    if method {
        run_method(&a);
        return;
    }
    let seed: u64 = a[2].parse().unwrap();
    let n: usize = a[3].parse().unwrap();
    // the constant of baseline A: the median of all the cycles of the development seed
    let constant = if a.len() >= 6 {
        let dseed: u64 = a[4].parse().unwrap();
        let dn: usize = a[5].parse().unwrap();
        let mut all = Vec::new();
        for index in 0..dn {
            let s = qsogen_v2::generate(dseed, index);
            let seen = read_session(&s);
            all.extend(cycles(&s, &seen).into_iter().map(|c| c.0.dur));
        }
        let m = median(&mut all);
        println!(
            "DEV seed={dseed} sessions={dn} cycles={} median={m:.2}",
            all.len()
        );
        Some(m)
    } else {
        None
    };
    let mut sa = Stats::default();
    let mut sb = Stats::default();
    let (mut cycles_total, mut no_b, mut known_total, mut hours) = (0u32, 0u32, 0u32, 0.0f64);
    let mut false_b = 0u32;
    let mut qsos_per_run: Vec<usize> = Vec::new();
    for index in 0..n {
        let s = qsogen_v2::generate(seed, index);
        let seen = read_session(&s);
        // hours of the stations that were read at all
        let mut first_last: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
        for (i, p) in seen.iter().enumerate() {
            if let Some((_, _, ch)) = p {
                let t = &s.transmissions[i];
                let e = first_last.entry(*ch).or_insert((t.t_start, t.t_end));
                e.1 = t.t_end;
            }
        }
        hours += first_last.values().map(|(a, b)| b - a).sum::<f64>() / 3600.0;
        let cyc = cycles(&s, &seen);
        qsos_per_run.push(cyc.len());
        // per channel: the earlier observed durations
        let mut hist: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        for (i, p) in seen.iter().enumerate() {
            let Some((PhaseKind::Exchange, t_obs, ch)) = *p else {
                continue;
            };
            let target = truth_target(&s, i);
            let h = hist.entry(ch).or_default();
            let known = h.len() >= min_cycles();
            if target.is_some() {
                cycles_total += 1;
                known_total += u32::from(known);
            }
            if known {
                let (q1, med, q3) = quartiles(h);
                match target {
                    Some(j) => {
                        let te = keyed_end(&s, j);
                        sb.add(t_obs + med, t_obs + q1, t_obs + q3, te, t_obs);
                        if let Some(c) = constant {
                            sa.add(t_obs + c, t_obs + c, t_obs + c, te, t_obs);
                        }
                    }
                    None => false_b += 1,
                }
            } else if target.is_some() {
                no_b += 1;
            }
            // the observed cycle that follows this exchange, if any
            if let Some(c) = cyc.iter().find(|c| c.1 == i) {
                hist.entry(ch).or_default().push(c.0.dur);
            }
        }
    }
    println!(
        "SESSIONS {n} seed={seed} cycles(truth)={cycles_total} known_station_cycles={known_total} without_B_forecast={no_b} false_B={false_b} track_hours={hours:.2} qsos_per_run_median={}",
        {
            let mut q = qsos_per_run.clone();
            q.sort_unstable();
            q.get(q.len() / 2).copied().unwrap_or(0)
        }
    );
    if constant.is_some() {
        sa.show("A constant median (development seed)");
    }
    sb.show("B median of the station's own earlier cycles");
    println!(
        "B false forecasts per track hour: {:.2}",
        f64::from(false_b) / hours.max(1e-9)
    );
}

/// The observed cycles of a session: `(observed, exchange transmission index)` for every exchange whose closing the Radar saw.
fn cycles(s: &Session, seen: &[Option<(PhaseKind, f64, u32)>]) -> Vec<(Observed, usize)> {
    let mut out = Vec::new();
    for (i, p) in seen.iter().enumerate() {
        let Some((PhaseKind::Exchange, t_obs, ch)) = *p else {
            continue;
        };
        // the next transmission of the same channel
        let next = (i + 1..seen.len()).find(|&j| matches!(seen[j], Some((_, _, c)) if c == ch));
        if let Some(j) = next {
            if let Some((PhaseKind::Closing, t_end, _)) = seen[j] {
                out.push((Observed { dur: t_end - t_obs }, i));
            }
        }
        let _ = s;
    }
    out
}

/// The time grid of the engine's status events: the Radar and the forecast are read at every multiple of this.
const GRID_S: f64 = 0.5;

/// The forecast of `cw_lang::forecast` against the truth: the session is played as the program would receive it (characters in time order,
/// the Radar worked out and the forecast read every `GRID_S` seconds of stream time).
fn run_method(a: &[String]) {
    use cw_lang::forecast::{Forecast, ForecastBoard, LogEntry, Withdrawn, MIN_CYCLES};
    // one seed or several, separated by commas: the runs are pooled
    let seeds: Vec<u64> = a[2].split(',').map(|x| x.parse().unwrap()).collect();
    let n: usize = a[3].parse().unwrap();
    let dseed: u64 = a[4].parse().unwrap();
    let dn: usize = a[5].parse().unwrap();
    // the constant of baseline A, from the development seed (the observed cycles of the base reading)
    let mut all = Vec::new();
    for index in 0..dn {
        let s = qsogen_v2::generate(dseed, index);
        let seen = read_session(&s);
        all.extend(cycles(&s, &seen).into_iter().map(|c| c.0.dur));
    }
    let constant = median(&mut all);
    let (mut served, mut eligible, mut issued, mut false_f, mut hours) =
        (0u32, 0u32, 0u32, 0u32, 0.0f64);
    let (mut sm, mut sa) = (Stats::default(), Stats::default());
    let mut reasons: BTreeMap<String, u32> = BTreeMap::new();
    for (seed, index) in seeds.iter().flat_map(|&sd| (0..n).map(move |i| (sd, i))) {
        let s = qsogen_v2::generate(seed, index);
        // the events in time order
        let mut ev: Vec<(f64, u32, u8, usize)> = Vec::new();
        let mut channels: BTreeMap<String, u32> = BTreeMap::new();
        let mut chan_of_tx: Vec<Option<u32>> = vec![None; s.transmissions.len()];
        for (i, t) in s.transmissions.iter().enumerate() {
            if !t.heard || t.sender.role == Role::Operator {
                continue;
            }
            let next = channels.len() as u32;
            let ch = *channels.entry(t.sender.call.clone()).or_insert(next);
            chan_of_tx[i] = Some(ch);
            for &(tok, time) in &t.stamps {
                ev.push((time, ch, tok, i));
            }
        }
        ev.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.3.cmp(&y.3)));
        let mut first_last: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
        let mut board = RadarBoard::new();
        board.configure(ExchangeFormat::RstZone, &s.own_call);
        let mut fc = ForecastBoard::new();
        let mut opened: BTreeMap<u32, bool> = BTreeMap::new();
        let mut next_grid = GRID_S;
        let mut active: BTreeMap<u32, Forecast> = BTreeMap::new();
        let mut log_seen = 0usize;
        let end_t = ev.last().map_or(0.0, |e| e.0) + 40.0;
        let mut k = 0usize;
        let mut done = false;
        while !done {
            // feed what happens before the next grid point
            while k < ev.len() && ev[k].0 < next_grid {
                let (time, ch, tok, _) = ev[k];
                if opened.insert(ch, true).is_none() {
                    board.on_opened(ch, 600.0 + 10.0 * f64::from(ch), time);
                }
                let e = first_last.entry(ch).or_insert((time, time));
                e.1 = time;
                board.on_char(ch, &DecodedChar::new(tok, time, 0.9));
                k += 1;
            }
            board.tick(next_grid);
            for &ch in opened.keys() {
                fc.observe(ch, next_grid, board.phase(ch), None);
                let now = fc.forecast(ch).copied();
                if let Some(f) = now {
                    if active.get(&ch).map(|x| x.anchor_s) != Some(f.anchor_s) {
                        active.insert(ch, f);
                        issued += 1;
                        // the exchange transmission it counts from: the newest of the channel that began before the issue
                        let anchor_tx = (0..s.transmissions.len()).rev().find(|&i| {
                            chan_of_tx[i] == Some(ch) && s.transmissions[i].t_start <= next_grid
                        });
                        let target = anchor_tx
                            .filter(|&i| truth(&s, i) == Kind::Exchange)
                            .and_then(|i| truth_target(&s, i));
                        match target {
                            Some(j) => {
                                let te = keyed_end(&s, j);
                                sm.add(f.mid_s, f.lo_s, f.hi_s, te, next_grid);
                                sa.add(
                                    f.anchor_s + constant,
                                    f.anchor_s + constant,
                                    f.anchor_s + constant,
                                    te,
                                    next_grid,
                                );
                            }
                            None => false_f += 1,
                        }
                    }
                }
            }
            // how the forecasts that went ended
            let entries: Vec<LogEntry> = fc.log().copied().collect();
            for e in entries.iter().skip(log_seen) {
                match e {
                    LogEntry::Withdrawn {
                        channel, reason, ..
                    } => {
                        active.remove(channel);
                        let name = match reason {
                            Withdrawn::Repeat => "repeat",
                            Withdrawn::Cq => "cq",
                            Withdrawn::SecondExchange => "second_exchange",
                            Withdrawn::Tempo => "tempo",
                            Withdrawn::Closed => "closed",
                            Withdrawn::Passed => "passed",
                        };
                        *reasons.entry(format!("withdrawn:{name}")).or_default() += 1;
                    }
                    LogEntry::Outcome {
                        channel, inside, ..
                    } => {
                        active.remove(channel);
                        *reasons
                            .entry(format!(
                                "outcome:{}",
                                if *inside { "inside" } else { "outside" }
                            ))
                            .or_default() += 1;
                    }
                    LogEntry::Issued { .. } => {}
                }
            }
            log_seen = entries.len();
            next_grid += GRID_S;
            if k >= ev.len() && next_grid > end_t {
                done = true;
            }
        }
        hours += first_last.values().map(|(a, b)| b - a).sum::<f64>() / 3600.0;
        // the eligible cycles: the truth cycles of a station that already had MIN_CYCLES truth cycles in the session
        let mut count: BTreeMap<u32, usize> = BTreeMap::new();
        let log: Vec<LogEntry> = fc.log().copied().collect();
        let mut covered: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        for e in &log {
            if let LogEntry::Outcome { channel, end_s, .. } = e {
                covered.entry(*channel).or_default().push(*end_s);
            }
        }
        for (i, _) in s.transmissions.iter().enumerate() {
            let Some(ch) = chan_of_tx[i] else { continue };
            if truth(&s, i) != Kind::Exchange {
                continue;
            }
            let Some(j) = truth_target(&s, i) else {
                continue;
            };
            let c = count.entry(ch).or_default();
            if *c >= MIN_CYCLES {
                eligible += 1;
                // served: an outcome of the channel at the observed end of this closing (within the end of its keying and the grid)
                let te = keyed_end(&s, j);
                if covered
                    .get(&ch)
                    .is_some_and(|v| v.iter().any(|e| (e - te).abs() < 1.0))
                {
                    served += 1;
                }
            }
            *c += 1;
        }
    }
    println!("METHOD seeds={seeds:?} sessions={n} each dev={dseed} constant_A={constant:.2} MIN_CYCLES={MIN_CYCLES}");
    println!(
        "issued={issued} false_forecasts={false_f} track_hours={hours:.2} false_per_hour={:.2}",
        f64::from(false_f) / hours.max(1e-9)
    );
    println!(
        "eligible_cycles={eligible} served={served} not_served_share={:.3}",
        1.0 - f64::from(served) / f64::from(eligible.max(1))
    );
    sm.show("M forecast (cw_lang::forecast)");
    sa.show("A constant median on the same forecasts");
    println!("ratio_M_over_A_median_err={:.3}", {
        let med = |v: &Vec<f64>| {
            let mut s = v.clone();
            s.sort_by(f64::total_cmp);
            s.get(s.len() / 2).copied().unwrap_or(f64::NAN)
        };
        med(&sm.errs) / med(&sa.errs)
    });
    for (k, v) in &reasons {
        println!("LOG {k} {v}");
    }
}
