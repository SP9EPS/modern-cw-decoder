//! Measurement of Smart S&P and the queue "Next Best Station" (T50.3 and T50.4; the thresholds H1 to H3 were written before the code in
//! `docs/QUESTIONS.md`, entry "T50.3 i T50.4: pomiar bazowy, wagi, reguły kolejki i progi przed kodem"). Four sessions of the
//! `qso-gen-v2-draft` generator run side by side, each with a channel of its own per sender, a speed and a level that stand for the
//! session (the harness gives them: it measures the logic of the choice, not the estimate of the speed). After every end of a
//! transmission (0,1 s later) the Radar rows are scored and the queue is worked out.
//!
//! `cargo run --release -p cw-web --example sap_eval -- <seed> <sessions>`
//! H1: the first proposal of the group "window" has a CQ as its newest transmission in the truth of the generator;
//! H2: the CQ transmissions (truth) whose station is among the three places of the queue; H3: changes of the first place per minute,
//! with the hold and the margin of the queue, and (for information) without them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::radar::RadarBoard;
use cw_lang::sap::{score_rows, Group, SapBoard, QUEUE_LEN};
use cw_sim::qsogen::{Role, Session};
use cw_sim::qsogen_v2;
use std::collections::BTreeMap;

const AFTER_TX_S: f64 = 0.1;
/// The speed and the level of the four sessions side by side.
const WPM: [f32; 4] = [14.0, 20.0, 26.0, 34.0];
const SNR: [f32; 4] = [9.0, 13.0, 17.0, 22.0];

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

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1);
    let n: usize = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(160);
    let (mut h1_shown, mut h1_ok) = (0u32, 0u32);
    let (mut h2_cq, mut h2_in, mut h2_ceiling) = (0u32, 0u32, 0u32);
    let (mut changes, mut naive_changes, mut minutes) = (0u32, 0u32, 0.0f64);
    let mut groups: BTreeMap<String, u32> = BTreeMap::new();
    let mut misses: BTreeMap<String, u32> = BTreeMap::new();
    for g in 0..n / 4 {
        let sessions: Vec<Session> = (0..4)
            .map(|k| qsogen_v2::generate(seed + 1000, g * 4 + k))
            .collect();
        // (t_end, session, tx index)
        let mut evs: Vec<(f64, usize, usize)> = Vec::new();
        for (k, s) in sessions.iter().enumerate() {
            for (i, t) in s.transmissions.iter().enumerate() {
                if t.heard && t.sender.role != Role::Operator {
                    evs.push((t.t_end, k, i));
                }
            }
        }
        evs.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut board = RadarBoard::new();
        board.configure(ExchangeFormat::RstZone, "SP9TEST");
        let mut sap = SapBoard::new();
        sap.set_profile(cw_lang::sap::Profile {
            own_wpm: 22.0,
            strategy: cw_lang::sap::Strategy::Easy,
        });
        let mut channels: BTreeMap<(usize, String), u32> = BTreeMap::new();
        let mut info: BTreeMap<u32, (f64, f32, f32)> = BTreeMap::new();
        let mut last_cq: BTreeMap<u32, bool> = BTreeMap::new();
        let (mut leader, mut naive_leader): (Option<u32>, Option<u32>) = (None, None);
        for &(t_end, k, i) in &evs {
            let s = &sessions[k];
            let t = &s.transmissions[i];
            let next = channels.len() as u32;
            let channel = *channels.entry((k, t.sender.call.clone())).or_insert(next);
            let freq = 400.0 + 25.0 * f64::from(channel);
            if let std::collections::btree_map::Entry::Vacant(e) = info.entry(channel) {
                e.insert((freq, WPM[k], SNR[k]));
                board.on_opened(channel, freq, t.stamps.first().map_or(t.t_start, |x| x.1));
            }
            for &(tok, time) in &t.stamps {
                board.on_char(channel, &DecodedChar::new(tok, time, 0.9));
            }
            last_cq.insert(channel, is_cq(s, i));
            let at = t_end + AFTER_TX_S;
            board.on_status(
                at,
                info.iter()
                    .map(|(c, (f, w, sn))| (*c, *f, Some(*w), Some(*sn), None)),
            );
            let rows = board.rows(at, true);
            let view = sap.update(at, board.epoch(), &rows);
            // H1: the first proposal of the window
            let mut window: Vec<_> = view
                .scores
                .iter()
                .filter(|s| s.is_candidate() && s.group == Group::Window)
                .collect();
            window.sort_by_key(|s| (std::cmp::Reverse(s.points), s.channel));
            if let Some(w) = window.first() {
                h1_shown += 1;
                if last_cq.get(&w.channel) == Some(&true) {
                    h1_ok += 1;
                }
            }
            for s in &view.scores {
                *groups.entry(format!("{:?}", s.group)).or_default() += 1;
            }
            // H2
            if is_cq(s, i) {
                h2_cq += 1;
                // the most any queue of three places could do: the station counts when at most three stations are proposals at all
                if view.scores.iter().filter(|s| s.is_candidate()).count() <= QUEUE_LEN
                    && view
                        .scores
                        .iter()
                        .any(|s| s.channel == channel && s.is_candidate())
                {
                    h2_ceiling += 1;
                }
                if view.queue.slots.contains(&channel) {
                    h2_in += 1;
                } else {
                    // why it is missing: no row/score, not a candidate (group, points), or a candidate that found the three places taken
                    let why = match view.scores.iter().find(|s| s.channel == channel) {
                        None => "no score".to_string(),
                        Some(s) if s.outside.is_some() => format!("outside {:?}", s.outside),
                        Some(s) if s.points.is_none() => "no points".to_string(),
                        Some(s) if s.group == Group::Watch => "watch (phase not CQ)".to_string(),
                        Some(s) => {
                            let slots: Vec<String> = view
                                .queue
                                .slots
                                .iter()
                                .filter_map(|c| view.scores.iter().find(|x| x.channel == *c))
                                .map(|x| format!("{:?}{}", x.group, x.points.unwrap_or(0)))
                                .collect();
                            if std::env::var("SAP_DEBUG").is_ok() {
                                println!(
                                    "miss {:?}{} vs {slots:?}",
                                    s.group,
                                    s.points.unwrap_or(0)
                                );
                            }
                            format!("candidate {:?}, places taken", s.group)
                        }
                    };
                    *misses.entry(why).or_default() += 1;
                }
            }
            // H3
            let first = view.queue.slots.first().copied();
            if first != leader {
                changes += 1;
                leader = first;
            }
            let mut best: Vec<_> = score_rows(&rows, &sap.profile())
                .into_iter()
                .filter(|s| s.is_candidate())
                .collect();
            best.sort_by_key(|s| (s.group, std::cmp::Reverse(s.points), s.channel));
            let nf = best.first().map(|s| s.channel);
            if nf != naive_leader {
                naive_changes += 1;
                naive_leader = nf;
            }
        }
        minutes += evs.last().map_or(0.0, |e| e.0) / 60.0;
    }
    println!(
        "H1 window precision: {h1_ok} of {h1_shown} = {:.3}",
        f64::from(h1_ok) / f64::from(h1_shown.max(1))
    );
    println!(
        "H2 opportunity coverage: {h2_in} of {h2_cq} CQ transmissions in the three places = {:.3}",
        f64::from(h2_in) / f64::from(h2_cq.max(1))
    );
    println!(
        "H3 first place changes: {changes} in {minutes:.1} min = {:.2} per minute with hold and margin; without them {naive_changes} = {:.2} per minute",
        f64::from(changes) / minutes.max(1e-9),
        f64::from(naive_changes) / minutes.max(1e-9)
    );
    println!(
        "H2 ceiling (moments with at most three proposals in all): {h2_ceiling} of {h2_cq} = {:.3}",
        f64::from(h2_ceiling) / f64::from(h2_cq.max(1))
    );
    println!("H2 misses by cause: {misses:?}");
    println!("groups of the scores (all rows, all moments): {groups:?}");
}
