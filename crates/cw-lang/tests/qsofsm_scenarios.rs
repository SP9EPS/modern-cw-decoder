#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The measure of the explicit state machine on the scenario table (T38.20 B1, plan B 4 and STOP 2): the rows of
//! `testdata/scenarios/*.json` in Listen mode (`Mode::Listen`, the default), read by [`cw_lang::qsofsm::QsoFsm`]. The rows and the
//! runner `scenarios.rs` are not changed; the automaton's view is compared with the same expectations (`expect` and `forbid`
//! as partial views, the same [`covers`] rule as the runner).
//!
//! What is not measured here, and why: rows with several channels (`per_channel`, `channel_freqs`) and rows with timed looks
//! (`at`) are B2 (the shadow mode runs the channel cards and the timed looks); the zone warning (`engine`, `zone`, `hint`) is the
//! engine's check, not the card's; `alts` is the old card's detail that the automaton does not keep yet, and `pinned` is kept (round 4, decision 2;
//! from round 9 also in an open QSO, the decision after round 8, point 1; the S&P pin is the W class of the P8 list).
//! Mismatches on those keys are reported as
//! `outside B1`, the rest as `B1`. Round 4 (T38.20 B3): `seen` is kept by the automaton and is in B1.
//!
//! Round 4: the rows whose expectation the decisions change are not
//! edited in `testdata/scenarios/` (that is the old card's table). They are read here: [`OVERRIDES`] gives the automaton's expectation
//! of each, and [`MOVED_TO_RUN`] lists the rows where the operator runs, measured in Run mode (the operator's column).
//!
//! `cargo test -p cw-lang --test qsofsm_scenarios -- --nocapture` prints every measured row: its status, whether the automaton
//! meets its expectations, and the first mismatches.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_lang::card::{AreaCall, AreaView, Basis, CardState, Mode, Who};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::qsofsm::QsoFsm;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Seconds per token of the derived character stream (the runner's `TOKEN_S`).
const TOKEN_S: f64 = 0.1;

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn format_of(name: &str) -> ExchangeFormat {
    match name {
        "rst_serial" => ExchangeFormat::RstSerial,
        "rst_any" => ExchangeFormat::RstAny,
        _ => ExchangeFormat::RstZone,
    }
}

fn rows() -> Vec<Value> {
    let mut all = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(root().join("testdata/scenarios"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    for f in files {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        all.extend(v.as_array().unwrap().iter().cloned());
    }
    all
}

/// The evidence name the old card's views use (`format!("{:?}", Evidence).to_lowercase()`).
fn evidence_name(b: Basis) -> &'static str {
    match b {
        Basis::None => "none",
        Basis::Named | Basis::Operator | Basis::Mode => "named",
        Basis::RunCq => "runcq",
        Basis::RunTu => "runtu",
        Basis::Addressed | Basis::Addressee => "addressee",
        Basis::AddresseeOnce => "addresseeonce",
        Basis::Doubled => "doubled",
        Basis::RunAgn => "runagn",
        Basis::RunStale => "runstale",
    }
}

fn who_name(w: Who) -> &'static str {
    match w {
        Who::Run => "run",
        Who::Caller => "caller",
        Who::Own => "own",
        Who::Unknown => "unknown",
    }
}

/// The callsign an area shows in the old card's view (`?` unknown, `null` empty).
fn call_json(c: &AreaCall) -> Value {
    match c {
        AreaCall::Known { call, .. } => json!(call),
        AreaCall::Unknown { .. } => json!("?"),
        AreaCall::Empty => Value::Null,
    }
}

/// An area as the runner's `area_json` writes it (the zone is not the card's; it reads `-`).
fn area_json(a: &AreaView) -> Value {
    json!({
        "call": call_json(&a.call),
        "to": a.to,
        "report": a.report,
        "field": a.field,
        "zone": "-",
    })
}

/// One exchange as the runner's `view_json` writes it, for the keys the automaton has. `pinned` is the card's flag, or for a list entry
/// that it is an exchange of the pinned run station (see [`snapshot`]).
fn view_json(a: &AreaView, candidate: bool, pinned: bool) -> Value {
    let (sender, evidence) = match &a.call {
        AreaCall::Known { call, evidence } => (json!(call), evidence_name(*evidence)),
        AreaCall::Unknown { reason } => {
            let ev = match reason {
                cw_lang::card::Reason::WeakEvidence { basis } => evidence_name(*basis),
                cw_lang::card::Reason::StaleRun => "runstale",
                _ => "none",
            };
            // the old view names no sender where no callsign candidate of the tracker stood (CRB1-13); with one it is `?`
            (if candidate { json!("?") } else { Value::Null }, ev)
        }
        AreaCall::Empty => (Value::Null, "none"),
    };
    json!({
        "sender": sender,
        "role": who_name(a.who),
        "evidence": evidence,
        "report": a.report,
        "field": a.field,
        "seen": a.field_seen,
        "zone": "-",
        "pinned": pinned,
        "hint": false,
        "alts": a.field_alts,
    })
}

/// The card as the expectations read it: the areas, the swap, the current exchange and the list. The current exchange is the run
/// station's when the card is pinned to it, otherwise the newer of the two areas' exchanges.
fn snapshot(s: &CardState, candidate: bool) -> Value {
    let current = if s.pinned && s.run.report.is_some() {
        Some(&s.run)
    } else {
        [&s.run, &s.caller]
            .into_iter()
            .filter(|a| a.report.is_some())
            .max_by(|x, y| x.t_last.total_cmp(&y.t_last))
    };
    json!({
        "areas": {"run": area_json(&s.run), "caller": area_json(&s.caller)},
        "swap": {"swapped": s.swap.swapped, "swappable": s.swap.swappable},
        "card": current.map_or(Value::Null, |a| view_json(a, candidate, s.pinned && std::ptr::eq(a, &s.run))),
        // round 8 (CRB8-2): an entry of the list is pinned when it is an exchange of the pinned run station (the old card's `pinned` on
        // its CQ station's exchanges, `exchtracker.rs`: `c.pinned = pinned && role != Caller && sender is CQ station`); the run station's
        // copy with the same station is in the list after the QSO closed (`a4-…`, `demo-contest-scene`)
        "previous": s.previous.iter().map(|a| {
            let run_station = match (&s.run.call, &a.call) {
                (AreaCall::Known { call: r, .. }, AreaCall::Known { call: x, .. }) => r == x,
                _ => false,
            };
            view_json(a, candidate, s.pinned && matches!(a.who, Who::Run) && run_station)
        }).collect::<Vec<_>>(),
    })
}

/// True when every key of `want` is in `got` with an equal value; a list must have the same length (the runner's rule).
fn covers(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| covers(x, v))),
        (Value::Array(g), Value::Array(w)) => {
            g.len() == w.len() && g.iter().zip(w).all(|(x, y)| covers(x, y))
        }
        _ => got == want,
    }
}

/// Every key path where `want` is not in `got` (for the report): the path, the wanted and the seen value.
fn mismatches(got: &Value, want: &Value, path: &str, out: &mut Vec<(String, Value, Value)>) {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => {
            for (k, v) in w {
                let p = format!("{path}.{k}");
                match g.get(k) {
                    Some(x) => mismatches(x, v, &p, out),
                    None => out.push((p, v.clone(), Value::Null)),
                }
            }
        }
        (Value::Array(g), Value::Array(w)) if g.len() == w.len() => {
            for (i, (x, y)) in g.iter().zip(w).enumerate() {
                mismatches(x, y, &format!("{path}[{i}]"), out);
            }
        }
        (Value::Array(g), Value::Array(w)) => {
            out.push((format!("{path}.len"), json!(w.len()), json!(g.len())));
        }
        _ if got == want => {}
        _ => out.push((path.to_string(), want.clone(), got.clone())),
    }
}

/// The key of a mismatch as the scope of B1 names it: `B1` for what the automaton keeps, `outside B1` for the zone, the
/// channel and the old card's details.
fn scope_of(path: &str) -> &'static str {
    let outside = [
        ".zone",
        ".hint",
        ".alts",
        ".pinned",
        ".engine",
        ".channels",
        ".closed",
    ];
    if outside.iter().any(|k| path.contains(k)) {
        "outside B1"
    } else {
        "B1"
    }
}

/// True when a view of the card (the current one or a list one) is one the row forbids.
fn forbidden(got: &Value, forbid: &Value) -> bool {
    let Some(list) = forbid.as_array() else {
        return false;
    };
    let mut views: Vec<&Value> = got["previous"].as_array().unwrap().iter().collect();
    views.push(&got["card"]);
    list.iter().any(|f| views.iter().any(|v| covers(v, f)))
}

/// The stream of one row's events: the automaton is fed the characters at the runner's stamps.
///
/// With `until`, only the events up to that stream time are fed and the card is read at it (a timed look, CRB1-13).
fn run_row(row: &Value, mode: Mode, until: Option<f64>) -> Value {
    let format = format_of(row["format"].as_str().unwrap_or("rst_zone"));
    let own = row["own_call"].as_str().unwrap_or("");
    let mut f = QsoFsm::new(format.clone(), own);
    f.set_mode(mode);
    let mut last_t = 0.0f64;
    // whether the tracker of the old card had a callsign candidate in this row (the `call` events)
    let mut candidate = false;
    for ev in row["events"].as_array().unwrap() {
        let t = ev["t"].as_f64().unwrap();
        if until.is_some_and(|u| t > u) {
            break;
        }
        let ch = ev["ch"].as_u64().unwrap_or(0) as u32;
        if let Some(text) = ev["words"].as_str() {
            let mut toks = encode(text.trim_end()).unwrap();
            if text.ends_with(' ') {
                toks.push(SPACE);
            }
            let times: Vec<f64> = match row["wpm"].as_f64() {
                None => (0..toks.len()).map(|i| t + TOKEN_S * i as f64).collect(),
                Some(wpm) => {
                    let dit = cw_core::morse::dit_seconds(wpm);
                    let mut c = t;
                    toks.iter()
                        .map(|&tok| {
                            if tok == SPACE {
                                c += 4.0 * dit;
                                c
                            } else {
                                let p = cw_core::morse::pattern(tok).unwrap_or("");
                                let units: usize = p
                                    .chars()
                                    .map(|e| if e == '-' { 3 } else { 1 })
                                    .sum::<usize>()
                                    + p.len().saturating_sub(1);
                                let began = c;
                                c += units as f64 * dit;
                                let ended = c;
                                c += 3.0 * dit;
                                if row["stamps"].as_str() == Some("start") {
                                    began
                                } else {
                                    ended
                                }
                            }
                        })
                        .collect()
                }
            };
            for (tok, &time) in toks.into_iter().zip(&times) {
                f.push(ch, &DecodedChar::new(tok, time, 0.9));
                last_t = last_t.max(time);
            }
            last_t = last_t.max(t);
        } else if let Some(call) = ev.get("call").and_then(Value::as_str) {
            candidate = true;
            f.set_call_candidate(call);
        } else if let Some(c) = ev.get("own_call") {
            f.tick(t);
            f.set_own_call(c.as_str().unwrap_or(""));
        } else if ev.get("retune").is_some() || ev.get("forget").is_some() {
            // a retune and a forgotten station: the card is empty (the decision of 2026-12-04, item 3)
            f.tick(t);
            f.retune();
        } else if ev.get("swap").is_some() {
            f.tick(t);
            f.swap();
        } else if ev.get("clear").is_some() || ev.get("new_file").is_some() {
            let mode = f.mode();
            f = QsoFsm::new(format.clone(), own);
            f.set_mode(mode);
            candidate = false;
        } else if ev.get("tick").is_some() {
            f.tick(t);
        } else if ev.get("line_break").is_some() {
            f.push(ch, &DecodedChar::line_break(t, 0.9));
        } else {
            panic!("unknown event {ev}");
        }
        last_t = last_t.max(t);
    }
    let end = until.unwrap_or(last_t + 5.0);
    f.tick(end);
    snapshot(&f.state(), candidate)
}

/// The expectations of a row that the automaton is measured on: `expect` and `forbid` (rows with channels or timed looks are
/// not measured, see the module documentation).
fn measured(row: &Value) -> bool {
    row["per_channel"].as_bool() != Some(true) && row["channel_freqs"].is_null()
}

#[derive(Default)]
struct Summary {
    ok_pass: Vec<String>,
    ok_break: Vec<(String, String)>,
    ok_outside: Vec<(String, String)>,
    known_pass: Vec<String>,
    known_still: Vec<String>,
    not_measured: Vec<String>,
}

/// Every mismatch of a row: its expectations (`expect`, without the engine's part) and its `forbid` views.
fn check(row: &Value, got: &Value) -> Vec<(String, Value, Value)> {
    let mut found = Vec::new();
    let mut want = expectation(row);
    if let Some(o) = want.as_object_mut() {
        o.remove("engine");
    }
    if want.as_object().is_some_and(|o| !o.is_empty()) {
        mismatches(got, &want, "", &mut found);
    }
    if forbidden(got, &row["forbid"]) {
        found.push((
            "forbid".to_string(),
            row["forbid"].clone(),
            got["card"].clone(),
        ));
    }
    found
}

/// The rows of the twin measure: the operator runs (his callsign is the run station of the row's expectation).
fn operator_runs(row: &Value) -> bool {
    let own = row["own_call"].as_str().unwrap_or("");
    !own.is_empty() && row["expect"]["areas"]["run"]["call"].as_str() == Some(own)
}

/// The rows where the operator runs and the automaton reads them in Run mode: the sixteen
/// rows of the operator's column (section 2.2 of the P8 list) and the four `fixed-seconds-repeat-*` rows. They are not
/// measured in Słucham, and they are measured in Run mode with the operator's column.
const MOVED_TO_RUN: [&str; 20] = [
    "areas-run-station-and-the-caller-worked",
    "areas-own-over-names-the-caller-with-dashes",
    "fixed-seconds-contest-20wpm-stamps-end",
    "fixed-seconds-contest-20wpm-stamps-start",
    "fixed-seconds-contest-28wpm-stamps-end",
    "fixed-seconds-contest-28wpm-stamps-start",
    "fixed-seconds-contest-35wpm-stamps-end",
    "fixed-seconds-contest-35wpm-stamps-start",
    "roles-caller-known-by-the-addressee",
    "run-two-callers",
    "right-zone-no-warning",
    "multi-zone-country-no-warning",
    "areas-wrong-zone-in-the-callers-area",
    "wrong-zone-flagged-by-engine-and-card",
    "multi-zone-country-wrong-for-the-country",
    "late-warning-marks-the-exchange-that-was-wrong",
    "fixed-seconds-repeat-inside-one-over-20wpm-stamps-end",
    "fixed-seconds-repeat-inside-one-over-20wpm-stamps-start",
    "fixed-seconds-repeat-inside-one-over-28wpm-stamps-end",
    "fixed-seconds-repeat-inside-one-over-28wpm-stamps-start",
];

fn moved_to_run(row: &Value) -> bool {
    MOVED_TO_RUN.contains(&row["id"].as_str().unwrap_or(""))
}

/// The Słucham measure's rows: all but the rows moved to Run.
fn listen_rows(row: &Value) -> bool {
    !moved_to_run(row)
}

/// The Run measure's rows: the twin rows (the operator runs) and the rows moved to Run.
fn run_rows(row: &Value) -> bool {
    operator_runs(row) || moved_to_run(row)
}

/// The automaton's expectation overrides (round 4): each row's `expect` is merged with the patch for the automaton only. The rows of
/// `testdata/scenarios/` are not changed (that table is the old card's). Each patch names the decision it follows (the entry "decyzje do listy P8", 2026-12-04).
const OVERRIDES: [(&str, &str, &str); 18] = [
    // decision 3: after `TU`, a new CQ moves the last exchange to the list at once; the card is empty
    (
        "own-over-not-on-card",
        r#"{"card": null, "previous": [{"sender": "DL1ABC", "report": "5NN", "field": "14"}]}"#,
        "decision 3 (P8 list, point 3)",
    ),
    // decision 4: `CQ UP` with no callsign: the run area is `?` with the reason `NoCallHeard`
    (
        "t3812-cq-up-caller-is-not-the-run-station",
        r#"{"areas": {"run": {"call": "?"}}}"#,
        "decision 4 (P8 list, point 4)",
    ),
    // decision 5: `TU 5NN 15` after `AGN` is the caller's answer: the caller area shows S52AB (the card stays on the run station, decision 2)
    (
        "agn-tu-before-the-report-is-the-callers-answer",
        r#"{"areas": {"caller": {"call": "S52AB"}}}"#,
        "decision 5 (P8 list, point 5)",
    ),
    // decision 6: the operator runs (Run mode); the station that repeats its report in the same over is the caller S52AB (the four rows
    // `fixed-seconds-repeat-inside-one-over-*`, named one by one: the ids are matched exactly, see `expectation`)
    (
        "fixed-seconds-repeat-inside-one-over-20wpm-stamps-end",
        r#"{"areas": {"caller": {"call": "S52AB"}}}"#,
        "decision 6 (P8 list, point 6)",
    ),
    (
        "fixed-seconds-repeat-inside-one-over-20wpm-stamps-start",
        r#"{"areas": {"caller": {"call": "S52AB"}}}"#,
        "decision 6 (P8 list, point 6)",
    ),
    (
        "fixed-seconds-repeat-inside-one-over-28wpm-stamps-end",
        r#"{"areas": {"caller": {"call": "S52AB"}}}"#,
        "decision 6 (P8 list, point 6)",
    ),
    (
        "fixed-seconds-repeat-inside-one-over-28wpm-stamps-start",
        r#"{"areas": {"caller": {"call": "S52AB"}}}"#,
        "decision 6 (P8 list, point 6)",
    ),
    // the nine rows of the P8 list, section 5.1 ( decision on 2026-12-04, "Rozstrzygnięte … przed rundą 6",
    // point 2): a station named after `DE` with no known run station in Słucham is `?` with the reason `NeedsMode`. The runner writes
    // `?` only where a callsign candidate stands; without one it writes null (the automaton's `?` is the same reason).
    (
        "roles-sender-named-by-de",
        r#"{"card": {"sender": "?", "evidence": "none"}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1)",
    ),
    (
        "areas-unknown-run-exchange-is-forgotten-after-120-s",
        r#"{"areas": {"caller": {"call": "?"}}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1)",
    ),
    // round 8: the rule after round 4 (`QUESTIONS` 2026-12-04, "po rundzie 4"): `X DE Y 5NN` in Słucham with no known run station is
    // `?` with `NeedsMode`. This row is the tenth row of the P8 list 5.1 (not among the nine of round 5) and has the same form; its card
    // sender is `?`, as the sister row `rtty-line-break-ends-the-over`. Its zone key (`zone` "bad", W) stays unmet: see the report of round 8
    (
        "rtty-without-line-break-same-over",
        r#"{"card": {"sender": "?"}}"#,
        "QUESTIONS 2026-12-04, po rundzie 4 (X DE Y 5NN → ?, NeedsMode); round 8 adds this tenth row of the class",
    ),
    (
        "de-sender-keeps-its-exchange",
        r#"{"card": {"sender": "?"}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1); `seen` stays 2 (B, not this decision)",
    ),
    (
        "de-sender-same-card-in-next-over",
        r#"{"card": {"sender": "?"}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1); `seen` stays 4 (B, not this decision)",
    ),
    (
        "rtty-line-break-ends-the-over",
        r#"{"previous": [{"alts": [], "field": "14", "pinned": false, "report": "5NN", "seen": 1, "sender": "?", "zone": "-"}]}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1)",
    ),
    (
        "a1-bare-report-after-de-sender",
        r#"{"previous": [{"alts": [], "field": "14", "pinned": false, "report": "5NN", "seen": 1, "sender": "?", "zone": "-"}]}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1)",
    ),
    (
        "a1-bare-report-tu-after-de-sender",
        r#"{"previous": [{"alts": [], "field": "14", "pinned": false, "report": "5NN", "seen": 1, "sender": "?", "zone": "-"}]}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1)",
    ),
    (
        "a13-de-call-r-tu-keeps-its-sender",
        r#"{"card": {"sender": "?"}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1); the zone warning stays (W)",
    ),
    (
        "zone-sender-named-after-de-warns",
        r#"{"card": {"sender": null, "evidence": "none"}}"#,
        "QUESTIONS 2026-12-04, round 6, point 2 (the P8 list, 5.1); the zone warning stays (W)",
    ),
    // round 9 (QUESTIONS 2026-12-04, "runda 8: decyzje", point 1: the pin holds in an open QSO, no `TU`): after the run station
    // CQ DL1ABC and its exchange `S52AB 5NN 14`, the card stays on the run station (pinned, as the old card does while the operator is not
    // the CQ station). The bare `5NN 14 14` 60 s later is no sure sender: the automaton shows it as `?` in the caller area and in the list,
    // not on the card (its old expectation `card ?` was written for the card without the pin). The forbid is kept: no `S52AB` on the card.
    // round 10, item 6 (CRB9-6, the session's decision of 2026-12-04, `QUESTIONS` "przegląd rund 7–9"): both elements are checked: the card
    // keeps the pinned run station `DL1ABC`, and the bare report 60 s later is `?` in the caller's area. The list's last entry is not
    // checked: at this look the unnamed exchange is still in the caller's area, not in the list
    (
        "a6-agn-too-late-names-nobody",
        r#"{"card": {"sender": "DL1ABC"}, "areas": {"caller": {"call": "?"}}}"#,
        "QUESTIONS 2026-12-04, runda 8: decyzje, point 1 (pin in an open QSO) and the session's decision on the row (rounds 7-9 review, round 10 item 6)",
    ),
];

/// The expectation of a row for the automaton: its `expect` with the override merged in (objects merge, other values replace).
fn expectation(row: &Value) -> Value {
    let id = row["id"].as_str().unwrap_or("");
    let mut want = row["expect"].clone();
    for (oid, patch, _) in OVERRIDES.iter() {
        if id == *oid {
            let p: Value = serde_json::from_str(patch).unwrap();
            merge(&mut want, &p);
        }
    }
    want
}

fn merge(into: &mut Value, patch: &Value) {
    match (into, patch) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// Runs the table in one mode over the measured rows (`only` keeps the rows the filter takes) and prints what it finds.
/// Returns (ok met, ok broken in B1, ok broken outside B1, known met, known still broken, measured rows, the ids of the broken ok rows).
fn measure(
    label: &str,
    mode: Mode,
    only: fn(&Value) -> bool,
) -> (
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    BTreeMap<String, BTreeSet<String>>,
) {
    let mut sum = Summary::default();
    let mut breaks_b1 = 0usize;
    let mut breaks_outside = 0usize;
    let mut measured_rows = 0usize;
    let mut broken: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in rows() {
        let id = row["id"].as_str().unwrap_or("?").to_string();
        if !measured(&row) || !only(&row) {
            sum.not_measured.push(id);
            continue;
        }
        measured_rows += 1;
        let got = run_row(&row, mode, None);
        // the same run twice gives the same card (determinism)
        let again = run_row(&row, mode, None);
        assert_eq!(got, again, "row {id} is not deterministic");
        let mut all = check(&row, &got);
        // the timed looks (`at`): the card read at each stream time, checked against that look's expectation (CRB1-13)
        for look in row["at"].as_array().into_iter().flatten() {
            let t = look["t"].as_f64().unwrap();
            let seen = run_row(&row, mode, Some(t));
            let want = json!({"expect": look["expect"]});
            all.extend(check(&want, &seen));
        }
        let status = row["status"].as_str().unwrap_or("");
        // a row is broken in B1 when one of its mismatches is about what the automaton keeps; the rest is outside B1
        let in_b1: Vec<String> = all
            .iter()
            .filter(|(p, _, _)| scope_of(p) == "B1")
            .map(|(p, w, s)| format!("{p}: wanted {w}, automaton {s}"))
            .collect();
        let outside: Vec<String> = all
            .iter()
            .filter(|(p, _, _)| scope_of(p) != "B1")
            .map(|(p, _, _)| p.clone())
            .collect();
        let paths: BTreeSet<String> = all.iter().map(|(p, _, _)| normal_path(p)).collect();
        match status {
            "ok" if all.is_empty() => sum.ok_pass.push(id),
            "ok" if in_b1.is_empty() => {
                broken.insert(id.clone(), paths.clone());
                breaks_outside += 1;
                sum.ok_outside
                    .push((id, format!("only outside B1: {}", outside.join(", "))));
            }
            "ok" => {
                broken.insert(id.clone(), paths.clone());
                breaks_b1 += 1;
                sum.ok_break.push((id, in_b1.join("; ")));
            }
            "known_wrong" if all.is_empty() => sum.known_pass.push(id),
            "known_wrong" => sum.known_still.push(id),
            _ => {}
        }
    }
    println!("== {label}");
    println!(
        "MEASURED ok rows meeting the expectation: {}",
        sum.ok_pass.len()
    );
    println!(
        "MEASURED ok rows broken: {} (B1 scope {breaks_b1}, outside B1 {breaks_outside})",
        sum.ok_break.len()
    );
    for (id, why) in &sum.ok_break {
        println!("BROKEN ok {id}: {why}");
    }
    for (id, why) in &sum.ok_outside {
        println!("OUTSIDE ok {id}: {why}");
    }
    println!(
        "MEASURED known_wrong rows the automaton meets: {}",
        sum.known_pass.len()
    );
    for id in &sum.known_pass {
        println!("KNOWN-MET {id}");
    }
    println!(
        "MEASURED known_wrong rows still broken: {}",
        sum.known_still.len()
    );
    println!(
        "NOT MEASURED (channels, timed looks, or not this measure): {}",
        sum.not_measured.len()
    );
    for id in &sum.not_measured {
        println!("NOT-MEASURED {id}");
    }
    (
        sum.ok_pass.len(),
        breaks_b1,
        breaks_outside,
        sum.known_pass.len(),
        sum.known_still.len(),
        measured_rows,
        broken,
    )
}

/// A path of a mismatch with the list indices written as `[]` (`.previous[1].sender` is `.previous[].sender`): the paths an approved row
/// may break on (round 10, item 4, CRB9-4).
fn normal_path(p: &str) -> String {
    let mut out = String::new();
    let mut in_index = false;
    for c in p.chars() {
        match c {
            '[' => {
                in_index = true;
                out.push('[');
            }
            ']' => {
                in_index = false;
                out.push(']');
            }
            _ if in_index => {}
            _ => out.push(c),
        }
    }
    out
}

/// The `ok` rows the automaton may break in Słucham: each row is (id, the reason it is approved, the mismatch paths it may have). The
/// reasons are in the P8 list and the decisions of 2026-12-04: eight rows of the
/// Z-słaby class (a weak reading is `?` with its reason, plan B 2.5), the rows whose break is a key outside the automaton (W: `seen`,
/// `hint`, `zone`, `pinned`), and the rows of `OVERRIDES` with the zone key (W). Any other broken `ok` row fails the test and is printed
/// (CRB6-6, round 7). A row that breaks on a path outside its own list fails too (round 10, CRB9-4: the list is exact per row).
const APPROVED_LISTEN: [(&str, &str, &[&str]); 18] = [
    // Z-słaby (P8 2.1)
    (
        "roles-caller-heard-once-is-weak",
        "Z-słaby (P8 2.1)",
        &[".card.sender"],
    ),
    (
        "zone-weak-evidence-is-a-quiet-note",
        "Z-słaby (P8 2.1); the zone hint (W) too",
        &[".card.evidence", ".card.hint"],
    ),
    (
        "zone-doubled-callsign-is-a-quiet-note",
        "Z-słaby (P8 2.1); the zone hint (W) too",
        &[".card.sender", ".card.hint"],
    ),
    (
        "file-over-capture-forgets-the-run-station",
        "Z-słaby (P8 2.1)",
        &[".card.sender"],
    ),
    (
        "areas-unknown-run-keeps-its-exchange-after-the-answer",
        "Z-słaby (P8 2.1)",
        &[".areas.caller.call"],
    ),
    (
        "tu-call-in-one-over-is-not-enough",
        "Z-słaby (P8 2.1)",
        &[".previous[].sender"],
    ),
    (
        "tu-call-in-two-overs-names-the-run-station",
        "Z-słaby (P8 2.1)",
        &[".previous[].sender"],
    ),
    (
        "a2-no-cq-three-callers-three-exchanges",
        "Z-słaby (P8 2.1)",
        &[".previous[].sender"],
    ),
    // W (P8 4): the key outside the automaton
    ("zone-seen-as-the-field-is-read", "W (P8 4)", &[".card"]),
    (
        "a6-agn-then-bare-repeat-attributed-to-the-caller",
        "W (P8 4)",
        &[".card.pinned"],
    ),
    (
        "zone-addressee-evidence-is-a-quiet-note",
        "W (P8 4)",
        &[".card.hint"],
    ),
    (
        "zone-run-station-of-a-cq-warns",
        "W (P8 4)",
        &[".card.zone"],
    ),
    // OVERRIDES with the zone key (W, the zone warning stays)
    (
        "a13-de-call-r-tu-keeps-its-sender",
        "OVERRIDES, zone key (W)",
        &[".card.zone"],
    ),
    (
        "zone-sender-named-after-de-warns",
        "OVERRIDES, zone key (W)",
        &[".card.zone"],
    ),
    // T57.3 (2026-12-16): the frozen automaton (hidden flag, not the default card) does not take the fix of `ExchangeTracker::word`; the
    // row is `ok` for the default card since the fix and the automaton keeps the field it does not read after the confirmation `R`
    (
        "t573-spdx-confirmation-r-after-a-province-is-not-the-field",
        "T57.3: the fix is in the exchange tracker of the default card; the automaton is frozen (digest 0xe16b52397b44761f)",
        &[".card.field", ".card.seen"],
    ),
    // T67.46d (2026-12-28): as T57.3: the default card reads `5NN A23` as a number since the fix; the frozen automaton does not take it and shows `?`
    (
        "a12-serial-number-with-cut-numbers-is-not-a-callsign",
        "T67.46d: the fix is in the sender rule with the number of the report, which the default card gives; the automaton is frozen",
        &[".card.sender"],
    ),
    // do B5, decyzja 2026-12-04 runda 8 (the two rows differ only by the zone warning, which the engine makes, not the card)
    (
        "rtty-without-line-break-same-over",
        "do B5 (runda 8, zone key)",
        &[".card.zone"],
    ),
    (
        "demo-contest-scene",
        "do B5 (runda 8, zone key)",
        &[".previous[].zone"],
    ),
];

/// The `ok` rows the automaton may break in the Run twin: the three rows whose break is the zone hint only (W, `hint`), and the row
/// `late-warning-marks-the-exchange-that-was-wrong` (round 9: the decision of 2026-12-04 after round 8, point 2, to B5; the stan
/// „czekam” is not implemented yet).
const APPROVED_RUN: [(&str, &str, &[&str]); 4] = [
    (
        "areas-wrong-zone-in-the-callers-area",
        "W (hint only)",
        &[".card.hint"],
    ),
    (
        "wrong-zone-flagged-by-engine-and-card",
        "W (hint only)",
        &[".card.hint"],
    ),
    (
        "multi-zone-country-wrong-for-the-country",
        "W (hint only)",
        &[".card.hint"],
    ),
    // do B5, decyzja 2026-12-04 runda 8 (the stan „czekam” of D-3 is not implemented yet)
    (
        "late-warning-marks-the-exchange-that-was-wrong",
        "do B5 (runda 8, stan „czekam”)",
        &[".card", ".previous[].hint"],
    ),
];

/// The broken `ok` rows must be exactly the approved list (CRB6-6), and each approved row may break only on the paths its list entry names
/// (round 10, CRB9-4): prints the rows outside the list, the approved rows that do not break, and the paths outside the entry.
fn assert_broken_is_approved(
    label: &str,
    broken: &BTreeMap<String, BTreeSet<String>>,
    approved: &[(&str, &str, &[&str])],
) {
    let approved_ids: BTreeSet<String> = approved.iter().map(|(id, _, _)| id.to_string()).collect();
    let unapproved: Vec<&String> = broken
        .keys()
        .filter(|k| !approved_ids.contains(*k))
        .collect();
    let not_breaking: Vec<&String> = approved_ids
        .iter()
        .filter(|k| !broken.contains_key(*k))
        .collect();
    println!("UNAPPROVED broken ok rows ({label}): {}", unapproved.len());
    for id in &unapproved {
        println!("UNAPPROVED {id}");
    }
    println!(
        "APPROVED but not breaking ({label}): {}",
        not_breaking.len()
    );
    for id in &not_breaking {
        println!("NOT-BREAKING {id}");
    }
    let mut outside_paths: Vec<String> = Vec::new();
    for (id, _, allowed) in approved {
        let Some(paths) = broken.get(*id) else {
            continue;
        };
        for p in paths {
            if !allowed.contains(&p.as_str()) {
                outside_paths.push(format!("{id}: {p} (allowed {allowed:?})"));
            }
        }
    }
    println!(
        "PATHS outside the entry of an approved row ({label}): {}",
        outside_paths.len()
    );
    for line in &outside_paths {
        println!("PATH-OUTSIDE {line}");
    }
    assert!(
        unapproved.is_empty() && not_breaking.is_empty() && outside_paths.is_empty(),
        "{label}: {} broken ok row(s) outside the approved list, {} approved row(s) not breaking, {} path(s) outside an entry",
        unapproved.len(),
        not_breaking.len(),
        outside_paths.len()
    );
}

#[test]
fn the_automaton_on_the_scenario_rows_in_listen_mode() {
    let (ok, b1, outside, _, _, measured_rows, broken) =
        measure("Listen (Słucham)", Mode::Listen, listen_rows);
    println!("SUMMARY listen: ok met {ok}, ok broken B1 {b1}, ok broken outside B1 {outside}, rows {measured_rows}");
    assert!(measured_rows > 0);
    assert_broken_is_approved("Listen", &broken, &APPROVED_LISTEN);
}

#[test]
fn the_automaton_on_the_twin_rows_where_the_operator_runs() {
    let (ok, b1, outside, _, _, measured_rows, broken) = measure(
        "Run (twin: operator is the run station, and the rows moved to Run)",
        Mode::Run,
        run_rows,
    );
    println!("SUMMARY run-twin: ok met {ok}, ok broken B1 {b1}, ok broken outside B1 {outside}, rows {measured_rows}");
    assert!(measured_rows > 0);
    assert_broken_is_approved("Run", &broken, &APPROVED_RUN);
}
