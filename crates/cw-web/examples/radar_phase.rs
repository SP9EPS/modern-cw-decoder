//! Measurement of the phase of a station on the Radar list (T50.2; procedure and thresholds in the entry of 2026-12-15 in
//! `docs/QUESTIONS.md`, "T50.1 i T50.2: pomiar bazowy i progi przed kodem"). Sessions of the `qso-gen-v2-draft` generator are fed
//! character by character (the stamps of the truth, one channel) and the phase is read 0,1 s after the end of each heard
//! transmission, as `card-bench` reads the card. The truth of a transmission is its kind from the generator's structure: a report
//! (it is in the list of exchanges), a request to repeat (`AGN`, a word that ends with `?`), a closing (the run station's `TU`,
//! `73`, `SK` without a report), a CQ, or nothing of these.
//!
//! `cargo run --release -p cw-web --example radar_phase -- <baseline|radar> <seed> <sessions> [one]`
//! Every sender of a session has a channel of its own (as in the multi mode); `one` puts all of them on one channel (a mixed channel,
//! for information only).
//! `baseline` reads the phase of the automaton of the card (`CqHeard` and `RunKnown` as CQ, `InExchange` as exchange, `Closed` as the
//! end); `radar` reads the Radar (`cw_lang::radar`). Output: the counts per truth kind and the measures.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_lang::card::Phase;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::qsofsm::QsoFsm;
use cw_lang::radar::{PhaseKind, RadarBoard};
use cw_sim::qsogen::{Role, Session};
use cw_sim::qsogen_v2;
use std::collections::BTreeMap;

/// Seconds after the end of a transmission at which the phase is read (as `card-bench`).
const AFTER_TX_S: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
        // Every CQ form of the generator (`TEST {r}` and `{r} UP` have no `CQ` word) is a CQ.
        Kind::Cq
    } else {
        Kind::Other
    }
}

fn baseline(p: Phase) -> Option<Kind> {
    match p {
        Phase::Empty => None,
        Phase::CqHeard | Phase::RunKnown => Some(Kind::Cq),
        Phase::InExchange => Some(Kind::Exchange),
        Phase::Closed => Some(Kind::Closing),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        panic!("usage: radar_phase <baseline|radar> <seed> <sessions>");
    }
    let use_radar = a[1] == "radar";
    let seed: u64 = a[2].parse().unwrap();
    let n: usize = a[3].parse().unwrap();
    let one = a.get(4).is_some_and(|x| x == "one");
    // (truth, shown) -> count
    let mut table: BTreeMap<(Kind, Option<Kind>), u32> = BTreeMap::new();
    for index in 0..n {
        let s = qsogen_v2::generate(seed, index);
        let mut fsms: BTreeMap<u32, QsoFsm> = BTreeMap::new();
        let mut board = RadarBoard::new();
        board.configure(ExchangeFormat::RstZone, &s.own_call);
        let mut channels: BTreeMap<String, u32> = BTreeMap::new();
        for (i, t) in s.transmissions.iter().enumerate() {
            // the operator's own transmissions never reach the Radar (the program and the page drop what is transmitted, T40.9)
            if !t.heard
                || (t.sender.role == Role::Operator && std::env::var("RADAR_KEEP_OWN").is_err())
            {
                continue;
            }
            let next = channels.len() as u32;
            let channel = if one {
                0
            } else {
                *channels.entry(t.sender.call.clone()).or_insert(next)
            };
            let fsm = fsms
                .entry(channel)
                .or_insert_with(|| QsoFsm::new(ExchangeFormat::RstZone, &s.own_call));
            if let Some(&(_, t0)) = t.stamps.first() {
                board.on_opened(channel, 600.0 + 10.0 * f64::from(channel), t0);
            }
            for &(tok, time) in &t.stamps {
                let ch = DecodedChar::new(tok, time, 0.9);
                fsm.push(channel, &ch);
                board.on_char(channel, &ch);
            }
            let at = t.t_end + AFTER_TX_S;
            fsm.tick(at);
            board.tick(at);
            let shown = if use_radar {
                board.phase(channel).map(|p| match p.kind {
                    PhaseKind::Cq => Kind::Cq,
                    PhaseKind::Exchange => Kind::Exchange,
                    PhaseKind::Repeat => Kind::Repeat,
                    PhaseKind::Closing => Kind::Closing,
                })
            } else {
                baseline(fsm.phase())
            };
            if std::env::var("RADAR_DEBUG").is_ok_and(|v| v == format!("{:?}", truth(&s, i)))
                && (shown.is_none() == (std::env::var("RADAR_SHOWN").is_err()))
            {
                println!(
                    "STAMPS {:?}",
                    t.stamps
                        .iter()
                        .map(|(k, x)| (
                            cw_core::token::token_str(*k).unwrap_or("-"),
                            (x * 100.0).round() / 100.0
                        ))
                        .collect::<Vec<_>>()
                );
                println!(
                    "MISS session={index} tx={i} sender={:?} keyed={:?} prev_gap={:.2}",
                    t.sender.role,
                    t.keyed,
                    t.t_start
                        - s.transmissions
                            .get(i.wrapping_sub(1))
                            .map_or(0.0, |p| p.t_end)
                );
            }
            *table.entry((truth(&s, i), shown)).or_default() += 1;
        }
    }
    let mut rows = Vec::new();
    for ((t, sh), c) in &table {
        println!("TRUTH {t:?} SHOWN {sh:?} {c}");
    }
    for kind in [Kind::Cq, Kind::Exchange, Kind::Repeat, Kind::Closing] {
        let total: u32 = table
            .iter()
            .filter(|((t, _), _)| *t == kind)
            .map(|(_, c)| c)
            .sum();
        let shown: u32 = table
            .iter()
            .filter(|((t, sh), _)| *t == kind && sh.is_some())
            .map(|(_, c)| c)
            .sum();
        let right: u32 = *table.get(&(kind, Some(kind))).unwrap_or(&0);
        rows.push((kind, total, shown, right));
        println!(
            "KIND {kind:?} n={total} coverage={:.3} right_of_all={:.3}",
            f64::from(shown) / f64::from(total.max(1)),
            f64::from(right) / f64::from(total.max(1))
        );
    }
    let total: u32 = rows.iter().map(|r| r.1).sum();
    let shown_true: u32 = rows.iter().map(|r| r.2).sum();
    let right: u32 = rows.iter().map(|r| r.3).sum();
    let shown_other: u32 = table
        .iter()
        .filter(|((t, sh), _)| *t == Kind::Other && sh.is_some())
        .map(|(_, c)| c)
        .sum();
    let shown_all = shown_true + shown_other;
    println!(
        "ALL n={total} coverage={:.3} precision={:.3} (right {right} of shown {shown_all}; shown on 'other' {shown_other})",
        f64::from(shown_true) / f64::from(total.max(1)),
        f64::from(right) / f64::from(shown_all.max(1)),
    );
}
