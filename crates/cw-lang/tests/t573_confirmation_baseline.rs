#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T57.3 baseline (T63.2 stage 1): a confirmation word (`R`, `K`, ...) that is also a valid exchange field of a catalogue contest
//! (`R` = mazowieckie in SP DX) is taken for the field of the exchange on the OLD card (`ExchangeTracker::word`, the default card).
//!
//! The set is generated here from `cw_core::rng::Rng` (fixed seeds), for EVERY contest of `contests/contests.json`, as in the exchange
//! of the exploratory report (`docs/results/eksploracja-zawody-2026-12-16.md`, finding 3): the run station sends `<caller> 5NN <field>`
//! and the other station answers with the confirmation before its own report (`R 5NN <field> TU`).
//!
//! * (a) confirmation: the answer begins with the token; the field of the first exchange is not the token. "Taken" = some exchange
//!   shown by the card (current, areas, previous) has the token as its field.
//! * (b) genuine: the first exchange itself has the token as its field (`5NN R`, `5NN R R`, followed by the answer `R 5NN ... TU`).
//!   "Read" = some exchange shown by the card has the token as its field.
//!
//! After the fix of T57.3 the tests assert the thresholds of `docs/QUESTIONS.md` (entry "T63.2 etap 1: baza i progi", approved
//! 2026-12-16): (a) at most 1 % taken, (b) at least 99 % read, on the same set (baseline of the old card: 200 / 200 and 200 / 200).
//! `T573_PRINT=1 cargo test -p cw-lang --test t573_confirmation_baseline -- --nocapture` prints the table.

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::contest::Catalogue;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::qso::QsoBank;
use std::path::PathBuf;

/// The confirmation words that can also be a field (`R`: SP DX province; `K`: SP DX province and ARRL DX power, for information
/// only: `K` is the invitation to transmit, not a confirmation; `RR`, `QSL`: no catalogue contest takes them today).
const TOKENS: [&str; 4] = ["R", "K", "RR", "QSL"];
const CALLS: [&str; 10] = [
    "DL1ABC", "S52AB", "SP9ABC", "OK1ABC", "G3XYZ", "F5ABC", "UA3DEF", "I2ABC", "HB9XYZ", "EA3XYZ",
];
/// Scenes per contest, token and kind; seeds below.
const SCENES: u64 = 200;
const TOKEN_S: f64 = 0.1;

fn catalogue() -> Catalogue {
    let p = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contests/contests.json"
    ));
    Catalogue::from_file(&p).unwrap()
}

/// Values the first field after the report takes in a format (a sample for the numeric formats, the whole list for the lists).
fn values(f: &ExchangeFormat) -> Vec<String> {
    match f {
        ExchangeFormat::RstZone => (1..=40).map(|n| format!("{n:02}")).collect(),
        ExchangeFormat::RstSerial => (1..=999).step_by(37).map(|n| format!("{n:03}")).collect(),
        ExchangeFormat::RstList(l) => l.clone(),
        ExchangeFormat::RstAny => vec![],
        ExchangeFormat::RstItuZone => (1..=90).step_by(7).map(|n| format!("{n:02}")).collect(),
        ExchangeFormat::RstPower => ["100", "KW", "5", "1K", "10"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        ExchangeFormat::RstAge => (1..=99).step_by(9).map(|n| format!("{n:02}")).collect(),
        ExchangeFormat::OneOf(v) => v.iter().flat_map(values).collect(),
        ExchangeFormat::AllOf(v) => v.first().map(values).unwrap_or_default(),
    }
}

/// Feeds a transmission into the card the way the scenario runner does (a fixed step per token); returns the time of its end.
fn say(card: &mut QsoBank, t: f64, text: &str) -> f64 {
    let mut toks = encode(text.trim_end()).unwrap();
    if text.ends_with(' ') {
        toks.push(SPACE);
    }
    let mut end = t;
    for (i, tok) in toks.into_iter().enumerate() {
        end = t + TOKEN_S * i as f64;
        card.push(0, &DecodedChar::new(tok, end, 0.9));
    }
    end
}

/// Whether some exchange the card shows has `token` as its field.
fn shows(card: &QsoBank, token: &str) -> bool {
    let areas = card.areas(None);
    let fields = [
        card.view(None).and_then(|v| v.field),
        areas.run.exchange.and_then(|v| v.field),
        areas.caller.exchange.and_then(|v| v.field),
    ];
    fields.iter().flatten().any(|f| f == token)
        || card
            .previous(50, None)
            .iter()
            .any(|v| v.field.as_deref() == Some(token))
}

#[allow(clippy::too_many_arguments)]
/// One scene. `genuine`: the first exchange has the token as its field; otherwise the field is `field` and the answer carries the token.
fn scene(
    format: &ExchangeFormat,
    own: &str,
    token: &str,
    field: &str,
    answer_field: &str,
    genuine: bool,
    variant: u64,
    gap: f64,
    caller: &str,
) -> bool {
    let mut card = QsoBank::new(format.clone(), own);
    say(&mut card, 1.0, "CQ TEST DL1ABC TEST ");
    card.set_call_for("DL1ABC", 0);
    say(&mut card, 6.0, &format!("{caller} "));
    // the exchange of the run station (the caller is named in front of the report, as in the scene of the report)
    let x = if genuine {
        match variant % 3 {
            0 => format!("{caller} 5NN {token} "),
            1 => format!("{caller} 5NN {token} {token} "),
            _ => format!("{caller} 5NN {token} "),
        }
    } else {
        format!("{caller} 5NN {field} ")
    };
    let end = say(&mut card, 9.0, &x);
    card.set_call_for(caller, 0);
    let reply_at = end + gap;
    let reply = match variant % 3 {
        0 => format!("{token} 5NN {answer_field} TU "),
        1 => format!("{token} 5NN {answer_field} "),
        _ => format!("{token} TU "),
    };
    let end = say(&mut card, reply_at, &reply);
    card.tick(end + 5.0);
    shows(&card, token)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Count {
    scenes: u64,
    hits: u64,
}

/// (contest id, token, valid as a field, (a) confirmation counts, (b) genuine counts) for every contest and token.
fn measure() -> Vec<(String, &'static str, bool, Count, Count)> {
    let cat = catalogue();
    let mut out = Vec::new();
    for e in &cat.entries {
        let all = values(e.exchange.first_field());
        // `R` and `K` are tried as confirmations in every contest; the others only where they are fields (nothing to take elsewhere)
        for (ti, token) in TOKENS.iter().enumerate() {
            let valid = e.exchange.field_matches(token);
            if !valid && ti > 0 {
                continue;
            }
            // the first field must not be the token itself in (a)
            let others: Vec<&String> = all.iter().filter(|v| v.as_str() != *token).collect();
            if others.is_empty() {
                continue;
            }
            let mut a = Count::default();
            let mut b = Count::default();
            for i in 0..SCENES {
                let seed = 6_320_000 + (ti as u64) * 10_000 + i;
                let mut rng = Rng::from_seed(seed ^ (e.id.len() as u64) << 20);
                let caller = *rng.pick(&CALLS[1..]);
                let own = if rng.bool(0.5) { "SP9XYZ" } else { "" };
                let f1 = rng.pick(&others).to_string();
                let f2 = rng.pick(&others).to_string();
                let gap = rng.range(2.5, 9.0);
                a.scenes += 1;
                a.hits += u64::from(scene(
                    &e.exchange,
                    own,
                    token,
                    &f1,
                    &f2,
                    false,
                    i,
                    gap,
                    caller,
                ));
                if valid {
                    b.scenes += 1;
                    b.hits += u64::from(scene(
                        &e.exchange,
                        own,
                        token,
                        &f1,
                        &f2,
                        true,
                        i,
                        gap,
                        caller,
                    ));
                }
            }
            out.push((e.id.clone(), *token, valid, a, b));
        }
    }
    out
}

/// Thresholds S1-S3 of `docs/QUESTIONS.md` (entry "T63.2 etap 1: baza i progi", approved 2026-12-16), on the set of the baseline:
/// S1 the confirmation `R` taken for the field in SP DX at most 1 %; S2 the genuine `R` after the report read at least 99 %;
/// S3 the other contests: `R` not taken (it is no field there), `K` (not covered by the fix) read as before (at least 99 % in (b)).
/// (Baseline of the old card: S1 200 / 200, S2 200 / 200, `K` 200 / 200 in (a) and (b).)
#[test]
fn thresholds_s1_s2_s3_of_the_t573_fix() {
    let rows = measure();
    if std::env::var("T573_PRINT").is_ok() {
        for (id, token, valid, a, b) in &rows {
            println!(
                "{id:12} token {token:4} valid_field={valid:5} (a) taken {:3}/{:3} = {:6.1} %   (b) read {:3}/{:3}",
                a.hits,
                a.scenes,
                100.0 * a.hits as f64 / a.scenes as f64,
                b.hits,
                b.scenes
            );
        }
    }
    // S3: a word that is no field of the contest is never taken
    for (id, token, valid, a, _) in &rows {
        if !valid {
            assert_eq!(a.hits, 0, "{id} {token}: a word that is no field was taken");
        }
    }
    let spdx = rows
        .iter()
        .find(|(id, t, ..)| id == "spdx" && *t == "R")
        .expect("SP DX with R");
    assert!(spdx.2, "R is a province of SP DX");
    // S1: the confirmation is not the field
    assert!(
        spdx.3.hits * 100 <= spdx.3.scenes,
        "S1: SP DX (a) taken {} of {}",
        spdx.3.hits,
        spdx.3.scenes
    );
    // S2: the genuine province R after the report is read
    assert!(
        spdx.4.hits * 100 >= spdx.4.scenes * 99,
        "S2: SP DX (b) read {} of {}",
        spdx.4.hits,
        spdx.4.scenes
    );
    // S3: `K` is not covered by the fix: as on the old card (the numbers of the baseline) and read in (b) at least 99 %
    for (id, token, valid, a, b) in &rows {
        if *token == "K" && *valid {
            assert!(b.hits * 100 >= b.scenes * 99, "S3: {id} K (b)");
            assert_eq!((a.hits, a.scenes), (200, 200), "S3: {id} K (a) changed");
        }
    }
}

/// The other forms of the confirmation of the exploratory report (`R R`, `TU R`) after `<caller> 5NN <field>` in SP DX: the `R` is not
/// the field (at most 1 % of 200 scenes of each form, province and serial-like values alike).
#[test]
fn the_confirmation_forms_r_r_and_tu_r_are_not_the_field() {
    let cat = catalogue();
    let e = cat.entries.iter().find(|e| e.id == "spdx").unwrap();
    let all: Vec<String> = values(e.exchange.first_field())
        .into_iter()
        .filter(|v| v != "R")
        .collect();
    for reply in ["R R ", "TU R ", "R ", "R TU "] {
        let mut taken = 0;
        for i in 0..SCENES {
            let mut rng = Rng::from_seed(6_329_000 + i);
            let caller = *rng.pick(&CALLS[1..]);
            let field = rng.pick(&all).to_string();
            let mut card = QsoBank::new(e.exchange.clone(), "SP9XYZ");
            say(&mut card, 1.0, "CQ TEST DL1ABC TEST ");
            card.set_call_for("DL1ABC", 0);
            say(&mut card, 6.0, &format!("{caller} "));
            let end = say(&mut card, 9.0, &format!("{caller} 5NN {field} "));
            card.set_call_for(caller, 0);
            let end = say(&mut card, end + rng.range(2.5, 9.0), reply);
            card.tick(end + 5.0);
            taken += u32::from(shows(&card, "R"));
        }
        assert!(taken * 100 <= SCENES as u32, "{reply:?}: R taken {taken}");
    }
}
