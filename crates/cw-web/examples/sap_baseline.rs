//! Baseline measurement for Smart S&P and the queue "Next Best Station" (T50.3 and T50.4; procedure and thresholds in the entry of
//! 2026-12-15 in `docs/QUESTIONS.md`, "T50.3 i T50.4: pomiar bazowy, wagi i progi przed kodem"). It uses the sessions of the
//! `qso-gen-v2-draft` generator (no recording from the band): what follows a CQ of a station (how soon, and what), how many stations are
//! free to be called at once when four sessions run side by side, and how often the station that was heard last changes (the leader of
//! a naive "newest first" order).
//!
//! `cargo run --release -p cw-web --example sap_baseline -- <seed> <sessions>`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sim::qsogen::{Role, Session};
use cw_sim::qsogen_v2;
use std::collections::BTreeMap;

fn is_cq(s: &Session, i: usize) -> bool {
    let t = &s.transmissions[i];
    let words: Vec<String> = t
        .keyed
        .split_whitespace()
        .map(str::to_ascii_uppercase)
        .collect();
    let has = |w: &str| words.iter().any(|x| x == w);
    t.sender.role == Role::Run
        && !s.exchanges.iter().any(|e| e.tx == i)
        && !has("AGN")
        && !words.iter().any(|w| w.ends_with('?'))
        && !(has("TU") || has("73") || has("SK"))
        && (has("CQ") || has("TEST") || has("UP"))
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1);
    let n: usize = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(160);
    // 1. what follows a CQ of a station: the gap to its next transmission and the kind of it
    let mut gaps = Vec::new();
    let (mut next_cq, mut next_other, mut no_next) = (0u32, 0u32, 0u32);
    // the gap to the first transmission of ANY other sender after the CQ (somebody answers)
    let mut answer_gaps = Vec::new();
    let mut cqs = 0u32;
    for index in 0..n {
        let s = qsogen_v2::generate(seed, index);
        for (i, t) in s.transmissions.iter().enumerate() {
            if !t.heard || t.sender.role == Role::Operator || !is_cq(&s, i) {
                continue;
            }
            cqs += 1;
            let next = s.transmissions[i + 1..]
                .iter()
                .enumerate()
                .find(|(_, u)| u.heard && u.sender.call == t.sender.call);
            match next {
                Some((k, u)) => {
                    gaps.push(u.t_start - t.t_end);
                    if is_cq(&s, i + 1 + k) {
                        next_cq += 1;
                    } else {
                        next_other += 1;
                    }
                }
                None => no_next += 1,
            }
            if let Some(u) = s.transmissions[i + 1..]
                .iter()
                .find(|u| u.heard && u.sender.call != t.sender.call)
            {
                answer_gaps.push(u.t_start - t.t_end);
            }
        }
    }
    println!(
        "CQ transmissions {cqs}: next own transmission is a CQ {next_cq}, something else {next_other}, none {no_next}"
    );
    println!(
        "gap CQ end -> own next transmission: p10 {:.1} p50 {:.1} p90 {:.1} p99 {:.1} s",
        pct(&mut gaps, 0.1),
        pct(&mut gaps, 0.5),
        pct(&mut gaps, 0.9),
        pct(&mut gaps, 0.99)
    );
    println!(
        "gap CQ end -> first transmission of ANOTHER sender: p10 {:.1} p50 {:.1} p90 {:.1} p99 {:.1} s",
        pct(&mut answer_gaps, 0.1),
        pct(&mut answer_gaps, 0.5),
        pct(&mut answer_gaps, 0.9),
        pct(&mut answer_gaps, 0.99)
    );
    // 2. four sessions side by side: the stations free to be called at once, and the changes of the newest-first leader
    let mut free_counts: BTreeMap<usize, u32> = BTreeMap::new();
    let (mut events, mut minutes) = (0u32, 0.0f64);
    let mut changes = 0u32;
    for g in 0..n / 4 {
        let sessions: Vec<Session> = (0..4)
            .map(|k| qsogen_v2::generate(seed + 1000, g * 4 + k))
            .collect();
        // (t_end, session, call, is_cq) of every heard transmission of another station
        let mut evs: Vec<(f64, usize, String, bool)> = Vec::new();
        for (k, s) in sessions.iter().enumerate() {
            for (i, t) in s.transmissions.iter().enumerate() {
                if t.heard && t.sender.role != Role::Operator {
                    evs.push((t.t_end, k, format!("{k}:{}", t.sender.call), is_cq(s, i)));
                }
            }
        }
        evs.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut last: BTreeMap<String, (f64, bool)> = BTreeMap::new();
        let mut leader: Option<String> = None;
        for (t, _, call, cq) in &evs {
            last.insert(call.clone(), (*t, *cq));
            let free = last.values().filter(|(te, c)| *c && t - te <= 30.0).count();
            *free_counts.entry(free.min(6)).or_default() += 1;
            events += 1;
            if leader.as_ref() != Some(call) {
                changes += 1;
                leader = Some(call.clone());
            }
        }
        minutes += evs.last().map_or(0.0, |e| e.0) / 60.0;
    }
    println!(
        "four sessions side by side: {events} transmission ends in {minutes:.1} min of stream"
    );
    println!(
        "stations whose newest transmission is a CQ within 30 s (at each end): {free_counts:?}"
    );
    println!(
        "leader of the order newest-first changes {changes} times: {:.1} per minute",
        f64::from(changes) / minutes.max(1e-9)
    );
}
