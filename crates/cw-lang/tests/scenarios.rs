#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The scenario table of the sender / exchange / zone logic (R4-A0): rows of timed words per channel plus explicit events, from
//! `testdata/scenarios/*.json`; the runner derives from each row the character stream the cards see (`QsoBank`) and the transmissions the engine's zone check runs on, and asserts both against the
//! row's expectations.
//!
//! A row lists what is right as `expect` (a partial view: only the keys it names are compared) and `forbid` (partial card views that
//! must not appear). A row may also list `at`: expectations for the card at a stream time (`{"t": 6.2, "expect": {...}, "forbid": [...]}`),
//! taken after every character whose stamp is at or before `t`, not only at the end. A row is `ok` (the expectation is what the program
//! does and should do) or `known_wrong` (the expectation is the CORRECT behaviour, `current` is what the program does today, with the
//! finding id and a reference `ref` to the defect and its source file).
//!
//! The eight invariants I1–I8 (`testdata/scenarios/INVARIANTS.md`) are checked on every look at the cards: after every character and
//! every event, on the main card and on every channel card. A violation is not a failure of the row: each (row, invariant) pair that
//! occurs must be on `testdata/scenarios/known_wrong.txt` as `I<n> w scenie <row id>` with its reference. The list is the ratchet: a
//! listed violation that no longer occurs fails the test (`naprawiony — usuń z listy`); a `known_wrong` row must be on the list; an
//! `ok` row must be on `testdata/scenarios/ok_rows.txt` and cannot be on the known list. Removing a row from `ok_rows.txt` is the
//! visible step of a retreat and is reviewed as such (INVARIANTS.md).
//!
//! `SCENARIOS_PRINT=1 cargo test -p cw-lang --test scenarios -- --nocapture` prints what every row does now, as JSON.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_lang::cty::CtyTable;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::exchtracker::ExchangeView;
use cw_lang::invariants::{check_look, look, CardLook, Looks, Watch};
use cw_lang::over::OVER_GAP_S;
use cw_lang::qso::{Area, Areas, QsoBank};
use cw_lang::zonecheck::ZoneChecker;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Seconds per token of the derived character stream (letters and spaces).
const TOKEN_S: f64 = 0.1;

/// The engine's zone warning reaches the card this long after the last letter of a transmission (the decoder ends it after
/// 94 blank frames).
const ENGINE_DELAY_S: f64 = OVER_GAP_S;

/// A test hook on what the invariant checks see of the cards at a stream time (the look). The runner's own cards are not changed:
/// the hook makes a false card for the checks only, which is how the positive controls show that the runner reports a violation.
type Tamper<'a> = &'a dyn Fn(&mut Looks, f64);

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn table() -> Arc<CtyTable> {
    Arc::new(CtyTable::load(&root().join("databases/cty.dat")).unwrap())
}

fn format_of(name: &str) -> ExchangeFormat {
    match name {
        "rst_zone" => ExchangeFormat::RstZone,
        "rst_serial" => ExchangeFormat::RstSerial,
        "rst_any" => ExchangeFormat::RstAny,
        // the exchange of a catalogue contest, by id (T63.2: `spdx` has the list of provinces next to the serial number)
        id if id.starts_with("catalogue:") => {
            let p = root().join("contests/contests.json");
            let c = cw_lang::contest::Catalogue::from_file(&p).unwrap();
            c.get(&id["catalogue:".len()..]).unwrap().exchange.clone()
        }
        other => panic!("unknown format {other}"),
    }
}

/// One transmission of the engine's check: the words of a channel that follow each other within [`OVER_GAP_S`].
struct Transmission {
    channel: u32,
    start: f64,
    end: f64,
    words: Vec<String>,
}

/// The card as the page and the program read it: the areas, the channels, the current exchange and the previous ones.
fn view_json(v: &ExchangeView) -> Value {
    json!({
        "sender": v.sender_text(),
        "report": v.report,
        "field": v.field,
        "seen": v.field_seen,
        "alts": v.field_alts,
        "zone": match v.zone_ok { Some(false) => "bad", Some(true) => "ok", None => "-" },
        "pinned": v.pinned,
        "hint": v.zone_hint().is_some(),
        "role": format!("{:?}", v.role).to_lowercase(),
        "evidence": format!("{:?}", v.evidence).to_lowercase(),
    })
}

fn area_json(a: &Area) -> Value {
    json!({
        "call": a.call,
        "to": a.to,
        "report": a.exchange.as_ref().and_then(|v| v.report.clone()),
        "field": a.exchange.as_ref().and_then(|v| v.field.clone()),
        "zone": match a.exchange.as_ref().and_then(|v| v.zone_ok) { Some(false) => "bad", _ => "-" },
    })
}

/// The state of the card now (without the engine's check).
fn snapshot(card: &QsoBank, checked: Option<&CtyTable>) -> Value {
    let (cur, prev) = (card.view(checked), card.previous(50, checked));
    let areas = card.areas(checked);
    let swap = card.swap_state(None);
    json!({
        "areas": {"run": area_json(&areas.run), "caller": area_json(&areas.caller)},
        "swap": {"swapped": swap.swapped, "swappable": swap.swappable},
        "channels": card.channel_cards(checked).iter().map(|c| json!({
            "channel": c.channel, "hz": c.hz, "run": area_json(&c.areas.run), "caller": area_json(&c.areas.caller),
            "closed": c.closed_for.is_some(),
            "swap": {"swapped": card.swap_state(Some(c.channel)).swapped},
        })).collect::<Vec<_>>(),
        "selected": {
            "follow": card.selected_channel(&card.channel_cards(checked), None),
        },
        "card": cur.as_ref().map(view_json),
        "previous": prev.iter().map(view_json).collect::<Vec<_>>(),
    })
}

/// The runner's side of the card while a row plays: the invariant check, the timed looks (`at`) and the stream clock.
struct Probe<'a> {
    checked: Option<&'a CtyTable>,
    /// The timed looks of the row by stream time, and the index of the next one to take.
    looks: Vec<(f64, usize)>,
    next: usize,
    /// The state at each timed look, in the row's order.
    at: Vec<Value>,
    /// The stream clock: the latest time the card has seen.
    now: f64,
    w: Watch,
    tamper: Option<Tamper<'a>>,
}

impl Probe<'_> {
    /// The stream clock moves to `t` (never back).
    fn clock(&mut self, t: f64) {
        self.now = self.now.max(t);
    }

    /// Before a change of the card at `t`: every timed look before `t` is taken, the card ticked to the look's time.
    fn advance(&mut self, card: &mut QsoBank, t: f64) {
        while self.next < self.looks.len() && self.looks[self.next].0 < t {
            let (lt, idx) = self.looks[self.next];
            card.tick(lt);
            self.clock(lt);
            self.at[idx] = snapshot(card, self.checked);
            self.check(card);
            self.next += 1;
        }
    }

    /// The stations on the cards are forgotten now: the cards as they stand are the ones that are forgotten.
    fn forget(&mut self, card: &QsoBank) {
        let looks = look(card, self.checked);
        self.w.forget(&looks, self.now);
    }

    /// The invariants on the cards now (through the hook, when the row has one).
    fn check(&mut self, card: &QsoBank) {
        let mut looks = look(card, self.checked);
        if let Some(t) = self.tamper {
            t(&mut looks, self.now);
        }
        check_look(&mut self.w, &looks, self.now);
    }
}

/// What a row does: the card and the engine's check.
fn run(row: &Value, zones: &Arc<CtyTable>) -> Value {
    run_with(row, zones, None)
}

/// [`run`] with a hook on what the invariant checks see (the positive controls of the runner, see [`Tamper`]).
fn run_with(row: &Value, zones: &Arc<CtyTable>, tamper: Option<Tamper>) -> Value {
    let format = format_of(row["format"].as_str().unwrap_or("rst_zone"));
    let own = row["own_call"].as_str().unwrap_or("");
    let card_zones = row["zones"].as_bool().unwrap_or(true);
    let checked: Option<&CtyTable> = card_zones.then_some(&**zones);
    let mut card = QsoBank::new(format.clone(), own);
    card.set_zones(card_zones.then_some(zones));
    // the cards per channel are a switch that is OFF unless the row says so
    card.set_per_channel(row["per_channel"].as_bool().unwrap_or(false));
    for (ch, hz) in row["channel_freqs"].as_object().into_iter().flatten() {
        card.set_channel_freq(ch.parse().unwrap(), hz.as_f64().unwrap());
    }
    let mut timed: Vec<(f64, usize)> = row["at"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, c)| (c["t"].as_f64().unwrap(), i))
        .collect();
    timed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n_at = row["at"].as_array().map_or(0, Vec::len);
    let mut probe = Probe {
        checked,
        looks: timed,
        next: 0,
        at: vec![Value::Null; n_at],
        now: 0.0,
        w: Watch::default(),
        tamper,
    };
    let mut checkers: BTreeMap<u32, ZoneChecker> = BTreeMap::new();
    let mut open: Vec<u32> = Vec::new();
    // the transmissions being collected, per channel
    let mut pending: BTreeMap<u32, Transmission> = BTreeMap::new();
    let mut engine_log: Vec<String> = Vec::new();
    let mut last_t = 0.0f64;

    // the engine side: a finished transmission is checked (its warnings are for the journal and the text, not for the card: R4-A2)
    let close =
        |tx: Transmission, checkers: &mut BTreeMap<u32, ZoneChecker>, log: &mut Vec<String>| {
            let z = checkers
                .entry(tx.channel)
                .or_insert_with(|| ZoneChecker::new(zones.clone()));
            let text = tx.words.join(" ");
            for w in z.check(&text, tx.start) {
                log.push(format!("{} {}", w.zone, w.call));
            }
        };

    for ev in row["events"].as_array().unwrap() {
        let t = ev["t"].as_f64().unwrap();
        // transmissions that ended long enough ago are checked first (their warning arrives before what comes next)
        let ch = ev["ch"].as_u64().unwrap_or(0) as u32;
        let due: Vec<u32> = pending
            .iter()
            .filter(|(_, p)| t - p.end > ENGINE_DELAY_S)
            .map(|(c, _)| *c)
            .collect();
        for c in due {
            if let Some(tx) = pending.remove(&c) {
                close(tx, &mut checkers, &mut engine_log);
            }
        }
        if let Some(text) = ev["words"].as_str() {
            if !open.contains(&ch) {
                open.push(ch);
            }
            let mut toks = encode(text.trim_end()).unwrap();
            if text.ends_with(' ') {
                toks.push(SPACE);
            }
            // the stamps of the characters: a fixed step, or (a row with `wpm`) the keying of the speed: a character is stamped at its
            // end (`"stamps": "start"`: at its start), three dots follow it, a space is four dots more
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
                                // `"stamps": "start"`: the classic decoder stamps a character at its start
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
            // the words of the event with their own times, for the engine side
            let mut at = t;
            let mut idx = 0usize;
            for word in text.split(' ').filter(|w| !w.is_empty()) {
                let n = word.chars().count();
                let (start, end) = if row["wpm"].is_null() {
                    (at, at + n as f64 * TOKEN_S)
                } else {
                    (times[idx], times[idx + n - 1])
                };
                idx += n + 1;
                at = end + TOKEN_S;
                let gap_ok = pending
                    .get(&ch)
                    .is_some_and(|p| start - p.end <= OVER_GAP_S);
                if !gap_ok {
                    if let Some(tx) = pending.remove(&ch) {
                        close(tx, &mut checkers, &mut engine_log);
                    }
                }
                let p = pending.entry(ch).or_insert_with(|| Transmission {
                    channel: ch,
                    start,
                    end,
                    words: Vec::new(),
                });
                p.words.push(word.to_string());
                p.end = end;
            }
            probe
                .w
                .spoken
                .extend(text.split_whitespace().map(str::to_uppercase));
            for (tok, &time) in toks.into_iter().zip(&times) {
                probe.advance(&mut card, time);
                probe.clock(time);
                card.push(ch, &DecodedChar::new(tok, time, 0.9));
                probe.check(&card);
            }
            last_t = last_t.max(at);
        } else if let Some(call) = ev.get("call").and_then(Value::as_str) {
            // a candidate names the channel of its newest word (`ch`, 0 when the row does not say, RC-4)
            probe.advance(&mut card, t);
            probe.clock(t);
            card.set_call_for(call, ch);
        } else if let Some(c) = ev.get("own_call") {
            probe.advance(&mut card, t);
            probe.clock(t);
            card.set_own_call(c.as_str().unwrap_or(""));
        } else if ev.get("retune").is_some() {
            probe.advance(&mut card, t);
            card.tick(t);
            probe.clock(t);
            open.retain(|c| *c != ch);
            // the stations are forgotten when the channel that closed is the last one open: a retune of one of several channels
            // forgets nothing of the others (the QsoBank keeps them the same way)
            if open.is_empty() {
                probe.forget(&card);
            }
            card.end_channel(ch);
            if let Some(tx) = pending.remove(&ch) {
                close(tx, &mut checkers, &mut engine_log);
            }
            // a channel that closed has its check forgotten; the next signal has a new one
            checkers.remove(&ch);
            probe.check(&card);
        } else if ev.get("forget").is_some() {
            // the CQ station, the addressee and the sender the text named are forgotten (a new file, a retune)
            probe.advance(&mut card, t);
            card.tick(t);
            probe.clock(t);
            probe.forget(&card);
            card.forget_station();
            for c in checkers.values_mut() {
                c.forget_station();
            }
            probe.check(&card);
        } else if ev.get("swap").is_some() {
            // the operator swaps the roles on the card (the key X, the button)
            probe.advance(&mut card, t);
            probe.clock(t);
            card.swap_roles(None);
        } else if ev.get("clear").is_some() {
            probe.advance(&mut card, t);
            card.tick(t);
            probe.clock(t);
            probe.forget(&card);
            card = card.fresh();
            for c in checkers.values_mut() {
                c.forget_station();
            }
        } else if ev.get("new_file").is_some() {
            // a file opened over a capture (R4-A3): the text stays, the cards start fresh, the engine session is a new one
            probe.advance(&mut card, t);
            card.tick(t);
            probe.clock(t);
            probe.forget(&card);
            card = card.fresh();
            checkers.clear();
            pending.clear();
            open.clear();
        } else if ev.get("tick").is_some() {
            // time passes with nothing heard
            probe.advance(&mut card, t);
            card.tick(t);
            probe.clock(t);
            last_t = last_t.max(t);
        } else if ev.get("line_break").is_some() {
            probe.advance(&mut card, t);
            probe.clock(t);
            card.push(ch, &DecodedChar::line_break(t, 0.9));
        } else {
            panic!("unknown event {ev}");
        }
        probe.check(&card);
    }
    for (_, tx) in std::mem::take(&mut pending) {
        close(tx, &mut checkers, &mut engine_log);
    }
    // the timed looks before the end are taken, then the card is ticked to the end and read as it stands
    let end = last_t + 5.0;
    probe.advance(&mut card, end);
    card.tick(end);
    probe.clock(end);
    probe.check(&card);
    let mut out = snapshot(&card, checked);
    // the timed looks after the end (a row may name a time after the last word): ticks only go forward
    probe.advance(&mut card, f64::INFINITY);
    out["engine"] = json!(engine_log);
    out["at"] = Value::Array(probe.at.clone());
    out["violations"] = Value::Array(
        probe
            .w
            .found
            .iter()
            .map(|(inv, msg)| json!({"inv": inv, "msg": msg}))
            .collect(),
    );
    out
}

/// True when every key of `want` is in `got` with an equal value (a row lists only what it is about).
fn covers(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| covers(x, v))),
        // a list: as long as wanted, each element a partial view of the one at its place
        (Value::Array(g), Value::Array(w)) => {
            g.len() == w.len() && g.iter().zip(w).all(|(x, y)| covers(x, y))
        }
        _ => got == want,
    }
}

/// True when a view of the card (the current one or a previous one) is one the row forbids (`forbid`: partial views).
fn forbidden(got: &Value, forbid: &Value) -> bool {
    let Some(list) = forbid.as_array() else {
        return false;
    };
    let mut views: Vec<&Value> = got["previous"].as_array().unwrap().iter().collect();
    views.push(&got["card"]);
    list.iter().any(|f| views.iter().any(|v| covers(v, f)))
}

/// `want` holds in `got`; a missing `want` holds trivially.
fn holds(got: &Value, want: &Value) -> bool {
    want.is_null() || covers(got, want)
}

/// What the row says is right: its `expect` and `forbid` hold for the card at the end, and its `at` looks hold at their times.
fn expectations_hold(got: &Value, row: &Value) -> bool {
    let at_end = holds(got, &row["expect"]) && !forbidden(got, &row["forbid"]);
    let timed = match row["at"].as_array() {
        None => true,
        Some(looks) => looks.iter().enumerate().all(|(i, c)| {
            holds(&got["at"][i], &c["expect"]) && !forbidden(&got["at"][i], &c["forbid"])
        }),
    };
    at_end && timed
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
        for r in v.as_array().unwrap() {
            all.push(r.clone());
        }
    }
    all
}

/// The list of `testdata/scenarios/known_wrong.txt`: (id, reference). Ids are row ids or `I<n> w scenie <row id>`.
fn known_list() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(root().join("testdata/scenarios/known_wrong.txt")).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (id, r) = l.split_once('\t').unwrap_or((l, ""));
            (id.trim().to_string(), r.trim().to_string())
        })
        .collect()
}

/// The registry of the `ok` rows, `testdata/scenarios/ok_rows.txt`: one row id per line, in file order.
fn ok_registry() -> Vec<String> {
    let text = std::fs::read_to_string(root().join("testdata/scenarios/ok_rows.txt")).unwrap();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Splits `I<n> w scenie <row id>` into (invariant, row id); `None` for a row id.
fn violation_id(id: &str) -> Option<(&str, &str)> {
    let (inv, row) = id.split_once(" w scenie ")?;
    Some((inv, row))
}

/// True for a defect or item id as the reviews write them: `a12`, `L8-a3`, `RC-2`, `RC6-10`, `RU5-4`.
fn is_defect_id(t: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(n) = t.strip_prefix('a') {
        return digits(n);
    }
    let Some((left, right)) = t.split_once('-') else {
        return false;
    };
    // `L8-a3`: an L-item with an a-number
    if let (Some(l), Some(a)) = (left.strip_prefix('L'), right.strip_prefix('a')) {
        return digits(l) && digits(a);
    }
    // `RC-2`, `RC6-10`: upper-case letters, optional digits, a dash, digits
    let letters = left.trim_end_matches(|c: char| c.is_ascii_digit());
    letters.len() >= 2
        && letters.bytes().all(|b| b.is_ascii_uppercase())
        && (letters.len() == left.len() || digits(&left[letters.len()..]))
        && digits(right)
}

/// Why a reference is not good, `None` when it is good: every token with a `/` names a file of the repository (it must exist and be a
/// file, not a directory), there is at least one, and every defect id the reference names (`a12`, `RC-2`, `L8-a3`) occurs in one of
/// those files.
fn ref_problem(r: &str) -> Option<String> {
    let tokens: Vec<&str> = r
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| "(),;`„”\"".contains(c)))
        .filter(|t| !t.is_empty())
        .collect();
    let mut files: Vec<(String, String)> = Vec::new();
    for t in &tokens {
        if !t.contains('/') {
            continue;
        }
        let path = t.split(':').next().unwrap_or("");
        match std::fs::read_to_string(root().join(path)) {
            Ok(text) => files.push((path.to_string(), text)),
            Err(_) => return Some(format!("`{path}` is not a file of the repository")),
        }
    }
    if files.is_empty() {
        return Some("the reference names no repository file".to_string());
    }
    for t in &tokens {
        let t = t.split(':').next().unwrap_or("");
        if is_defect_id(t) && !files.iter().any(|(_, text)| text.contains(t)) {
            return Some(format!("the id {t} is not in the named files"));
        }
    }
    None
}

#[test]
fn every_row_does_what_it_says() {
    let zones = table();
    let rows = rows();
    assert!(!rows.is_empty());
    let print = std::env::var("SCENARIOS_PRINT").is_ok();
    let list = known_list();
    let mut bad: Vec<String> = Vec::new();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut known_rows: BTreeSet<String> = BTreeSet::new();
    let mut status_of: BTreeMap<String, String> = BTreeMap::new();
    // row id -> invariant -> what was seen
    let mut violated: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for r in &rows {
        let id = r["id"].as_str().unwrap().to_string();
        assert!(ids.insert(id.clone()), "row {id} twice");
        let status = r["status"].as_str().unwrap_or("ok").to_string();
        status_of.insert(id.clone(), status.clone());
        let got = run(r, &zones);
        if print {
            println!("{id}: {got}");
        }
        for v in got["violations"].as_array().unwrap() {
            violated.entry(id.clone()).or_default().insert(
                v["inv"].as_str().unwrap().to_string(),
                v["msg"].as_str().unwrap().to_string(),
            );
        }
        let holds_now = expectations_hold(&got, r);
        match status.as_str() {
            "ok" => {
                if !holds_now {
                    bad.push(format!(
                        "{id}: expected {} (forbid {}) got {got}",
                        r["expect"], r["forbid"]
                    ));
                }
            }
            "known_wrong" => {
                known_rows.insert(id.clone());
                assert!(
                    r["finding"].as_str().is_some_and(|f| !f.is_empty()),
                    "{id}: a known_wrong row names its finding"
                );
                if let Some(p) = ref_problem(r["ref"].as_str().unwrap_or("")) {
                    bad.push(format!("{id}: a known_wrong row needs a good `ref`: {p}"));
                }
                // the correct behaviour is not what the program does (else the row is fixed: make it ok)
                if holds_now {
                    bad.push(format!(
                        "{id}: naprawiony — usuń z listy (the program does the expected now: make the row ok)"
                    ));
                }
                if !covers(&got, &r["current"]) {
                    bad.push(format!(
                        "{id}: the program changed: current {} got {got}",
                        r["current"]
                    ));
                }
                // the timed looks as the program shows them now (`current_at`, the same length as `at`)
                if r["current_at"].is_array() && !covers(&got["at"], &r["current_at"]) {
                    bad.push(format!(
                        "{id}: the program changed at a timed look: current_at {} got {}",
                        r["current_at"], got["at"]
                    ));
                }
            }
            other => panic!("{id}: unknown status {other}"),
        }
    }

    // the registry of the ok rows: every ok row is on it, every listed id is an ok row now (a row that goes from ok to known_wrong
    // must leave the registry, which the diff shows; a row that is removed from the files is listed here and fails)
    let registry = ok_registry();
    let registry_set: BTreeSet<&str> = registry.iter().map(String::as_str).collect();
    if registry_set.len() != registry.len() {
        bad.push("ok_rows.txt lists an id twice".to_string());
    }
    for (id, status) in &status_of {
        if status == "ok" && !registry_set.contains(id.as_str()) {
            bad.push(format!(
                "{id}: an ok row is not on ok_rows.txt (add it; a retreat is removing a row from the registry, which review checks)"
            ));
        }
    }
    for id in &registry {
        match status_of.get(id) {
            None => bad.push(format!("{id}: on ok_rows.txt but there is no such row")),
            Some(s) if s != "ok" => bad.push(format!(
                "{id}: on ok_rows.txt but its status is {s} (a row that turns known_wrong must leave the registry, visibly)"
            )),
            Some(_) => {}
        }
    }

    // the ratchet: the list names exactly the known_wrong rows and the invariant violations that occur
    let listed: BTreeSet<&str> = list.iter().map(|(id, _)| id.as_str()).collect();
    for (id, r) in &list {
        if let Some(p) = ref_problem(r) {
            bad.push(format!("{id}: on the list with a bad reference: {p}"));
        }
        match violation_id(id) {
            Some((inv, row)) => {
                if !ids.contains(row) {
                    bad.push(format!("{id}: no such row {row}"));
                } else if !violated.get(row).is_some_and(|m| m.contains_key(inv)) {
                    bad.push(format!(
                        "{id}: naprawiony — usuń z listy (the violation does not occur now)"
                    ));
                }
            }
            None => {
                if !known_rows.contains(id) {
                    bad.push(format!(
                        "{id}: on the list but not a known_wrong row (an ok row cannot be on the list)"
                    ));
                }
            }
        }
    }
    for id in &known_rows {
        if !listed.contains(id.as_str()) {
            bad.push(format!("{id}: known_wrong, but not on known_wrong.txt"));
        }
    }
    let mut violation_count = 0;
    for (row, m) in &violated {
        for (inv, msg) in m {
            violation_count += 1;
            let key = format!("{inv} w scenie {row}");
            if !listed.contains(key.as_str()) {
                bad.push(format!(
                    "{key}: invariant violated, put it on known_wrong.txt: {msg}"
                ));
            }
        }
    }
    println!(
        "rows {}, ok {}, known_wrong {}, listed {}, invariant violations (row x invariant) {violation_count}",
        ids.len(),
        registry.len(),
        known_rows.len(),
        list.len()
    );
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// The checker, on cards it is given (no runner): a broken card shows its invariant, the right card of the same shape does not.
#[test]
fn the_checker_sees_a_broken_card() {
    let area = |c: &str| Area {
        call: Some(c.to_string()),
        to: None,
        exchange: None,
    };
    let card = |label: &str, areas: Areas, starts: u64, swapped: bool| CardLook {
        label: label.to_string(),
        areas,
        starts,
        swapped,
    };
    let with = |c: &str, sender: &str, t_start: f64, t_last: f64| Area {
        call: Some(c.to_string()),
        to: None,
        exchange: Some(ExchangeView {
            call: Some(sender.to_string()),
            report: Some("5NN".to_string()),
            field: Some("14".to_string()),
            field_seen: 1,
            field_alts: Vec::new(),
            t_last,
            t_start,
            zone_ok: None,
            zone_note: None,
            call_is_sender: true,
            pinned: false,
            role: cw_lang::roles::Role::Caller,
            evidence: cw_lang::roles::Evidence::Named,
            lead: None,
            ..Default::default()
        }),
    };
    let main = |areas: Areas, starts: u64| vec![card("main", areas, starts, false)];
    let seen = |w: &Watch, inv: &str| w.found.contains_key(inv);

    // I1: the same station in both areas (clean: two stations)
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: area("DL1ABC"),
    };
    check_look(&mut w, &main(a, 1), 0.0);
    assert!(seen(&w, "I1"), "I1 must be seen");
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: area("S52AB"),
    };
    check_look(&mut w, &main(a, 1), 0.0);
    assert!(w.found.is_empty(), "a right card: {:?}", w.found);

    // I2: the caller's area shows the exchange of the run station (clean: the caller's own exchange)
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: with("S52AB", "DL1ABC", 1.0, 2.0),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(seen(&w, "I2"), "I2 must be seen");
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: with("S52AB", "S52AB", 1.0, 2.0),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(
        w.found.is_empty(),
        "the caller's own exchange: {:?}",
        w.found
    );

    // I7: the exchange of one station under the callsign of another (clean: the same callsign)
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: with("S52AB", "OK1AA", 1.0, 2.0),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(seen(&w, "I7"), "I7 must be seen");
    let mut w = Watch::default();
    let a = Areas {
        run: area("DL1ABC"),
        caller: with("S52AB", "S52AB", 1.0, 2.0),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(!seen(&w, "I7"), "the same callsign is right");

    // I8: an exchange that ends after the look (clean: it ended before the look)
    let mut w = Watch::default();
    let a = Areas {
        run: with("DL1ABC", "DL1ABC", 1.0, 9.0),
        caller: Area::default(),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(seen(&w, "I8"), "I8 must be seen");
    let mut w = Watch::default();
    let a = Areas {
        run: with("DL1ABC", "DL1ABC", 1.0, 2.0),
        caller: Area::default(),
    };
    check_look(&mut w, &main(a, 1), 2.0);
    assert!(w.found.is_empty(), "an exchange that ended: {:?}", w.found);

    // I3, run branch: the run station of the QSO is `?` at the next look of the same QSO (clean: the QSO has ended, the starts changed)
    let known = Areas {
        run: area("DL1ABC"),
        caller: Area::default(),
    };
    let unknown = Areas {
        run: area("?"),
        caller: Area::default(),
    };
    let mut w = Watch::default();
    check_look(&mut w, &main(known.clone(), 1), 0.0);
    check_look(&mut w, &main(unknown.clone(), 1), 0.0);
    assert!(seen(&w, "I3"), "I3 (run) must be seen");
    let mut w = Watch::default();
    check_look(&mut w, &main(known.clone(), 1), 0.0);
    check_look(&mut w, &main(unknown, 2), 0.0);
    assert!(!seen(&w, "I3"), "a new QSO may show `?`: {:?}", w.found);

    // I3, caller branch: the caller is `?` but its exchange is the run station's (clean: the QSO ended)
    let caller_q = Areas {
        run: area("DL1ABC"),
        caller: with("?", "DL1ABC", 6.0, 7.0),
    };
    let mut w = Watch::default();
    check_look(&mut w, &main(known.clone(), 1), 0.0);
    check_look(&mut w, &main(caller_q.clone(), 1), 7.0);
    assert!(seen(&w, "I3"), "I3 (caller) must be seen");
    let mut w = Watch::default();
    check_look(&mut w, &main(known, 1), 0.0);
    check_look(&mut w, &main(caller_q, 2), 7.0);
    assert!(!seen(&w, "I3"), "a new QSO: {:?}", w.found);

    // I4, main card: after a forget, the exchange that began before it stays (clean: nothing stays)
    let before = Areas {
        run: with("DL1ABC", "DL1ABC", 1.0, 2.0),
        caller: Area::default(),
    };
    let mut w = Watch::default();
    check_look(&mut w, &main(before.clone(), 1), 2.0);
    w.forget(&main(before.clone(), 1), 5.0);
    check_look(&mut w, &main(before.clone(), 1), 6.0);
    assert!(seen(&w, "I4"), "I4 (kept exchange) must be seen");
    let mut w = Watch::default();
    check_look(&mut w, &main(before.clone(), 1), 2.0);
    w.forget(&main(before.clone(), 1), 5.0);
    check_look(&mut w, &main(Areas::default(), 1), 6.0);
    assert!(
        w.found.is_empty(),
        "nothing stays after a forget: {:?}",
        w.found
    );

    // I4: a station forgotten at the retune, named again in a new exchange that was not spoken since (clean: it was heard again)
    let carried = Areas {
        run: with("DL1ABC", "DL1ABC", 6.0, 7.0),
        caller: Area::default(),
    };
    let mut w = Watch::default();
    w.forget(&main(before.clone(), 1), 5.0);
    check_look(&mut w, &main(carried.clone(), 1), 7.0);
    assert!(seen(&w, "I4"), "I4 (carried) must be seen");
    let mut w = Watch::default();
    w.forget(&main(before.clone(), 1), 5.0);
    w.spoken.insert("DL1ABC".to_string());
    check_look(&mut w, &main(carried, 1), 7.0);
    assert!(
        !seen(&w, "I4"),
        "heard again is not carried over: {:?}",
        w.found
    );

    // I4 on a channel card: the same, on `ch0` (clean: the channel's card is empty)
    let ch_before = [card("ch0", before.clone(), 1, false)];
    let mut w = Watch::default();
    w.forget(&ch_before, 5.0);
    check_look(&mut w, &ch_before, 6.0);
    assert!(seen(&w, "I4"), "I4 on a channel card must be seen");
    let mut w = Watch::default();
    w.forget(&ch_before, 5.0);
    check_look(&mut w, &[card("ch0", Areas::default(), 1, false)], 6.0);
    assert!(!seen(&w, "I4"), "{:?}", w.found);

    // I5: a swap on at the previous look and still on after the QSO starts changed (clean: the swap is off)
    let mut w = Watch::default();
    check_look(&mut w, &[card("main", Areas::default(), 1, true)], 9.0);
    check_look(&mut w, &[card("main", Areas::default(), 2, true)], 12.0);
    assert!(seen(&w, "I5"), "I5 must be seen");
    let mut w = Watch::default();
    check_look(&mut w, &[card("main", Areas::default(), 1, true)], 9.0);
    check_look(&mut w, &[card("main", Areas::default(), 2, false)], 12.0);
    assert!(!seen(&w, "I5"), "the swap ended: {:?}", w.found);
    // I5 on a channel card
    let mut w = Watch::default();
    check_look(&mut w, &[card("ch1", Areas::default(), 3, true)], 9.0);
    check_look(&mut w, &[card("ch1", Areas::default(), 4, true)], 12.0);
    assert!(seen(&w, "I5"), "I5 on a channel card must be seen");

    // the real card: a swap, then the CQ of the next QSO; the card's own rule ends the swap and the checks see it so
    let mut real = QsoBank::new(ExchangeFormat::RstZone, "");
    feed(&mut real, "CQ TEST DL1ABC TEST ", 1.0);
    feed(&mut real, "S52AB 5NN 14 ", 6.0);
    real.tick(9.0);
    real.swap_roles(None);
    let mut w = Watch::default();
    check_look(&mut w, &look(&real, None), 9.0);
    assert!(look(&real, None)[0].swapped, "the swap is on the card");
    feed(&mut real, "CQ TEST OK1AA TEST ", 12.0);
    real.tick(13.0);
    check_look(&mut w, &look(&real, None), 13.0);
    assert!(!look(&real, None)[0].swapped, "the CQ ended the swap");
    assert!(w.found.is_empty(), "{:?}", w.found);
}

/// Positive controls through the runner: a row that is right at its end can break an invariant midway (a hook makes the checks see
/// a false card at a stream time), and the runner reports it. The same row without the hook reports nothing.
#[test]
fn the_runner_reports_a_broken_card() {
    let zones = table();
    let qso = |extra: Vec<Value>| {
        let mut events = vec![
            json!({"t": 1, "ch": 0, "words": "CQ TEST DL1ABC TEST "}),
            json!({"t": 1.8, "call": "DL1ABC"}),
            json!({"t": 6, "ch": 0, "words": "S52AB 5NN 14 "}),
            json!({"t": 6.5, "call": "S52AB"}),
        ];
        events.extend(extra);
        json!({"id": "control", "status": "ok", "events": events})
    };
    let names = |out: &Value| -> Vec<String> {
        out["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["inv"].as_str().unwrap().to_string())
            .collect()
    };
    let clean = run(&qso(vec![json!({"t": 12, "tick": true})]), &zones);
    assert!(
        names(&clean).is_empty(),
        "a right row: {}",
        names(&clean).join(",")
    );

    // I1: the caller's area takes the run station's callsign at a look
    let i1 = |got: &mut Looks, now: f64| {
        if now >= 8.0 {
            got[0].areas.caller.call = got[0].areas.run.call.clone();
        }
    };
    let out = run_with(
        &qso(vec![json!({"t": 12, "tick": true})]),
        &zones,
        Some(&i1),
    );
    assert!(names(&out).contains(&"I1".to_string()), "I1: {out}");

    // I3, run branch: the run station becomes `?` in the same QSO
    let i3 = |got: &mut Looks, now: f64| {
        if now >= 8.0 {
            got[0].areas.run.call = Some("?".to_string());
        }
    };
    let out = run_with(
        &qso(vec![json!({"t": 12, "tick": true})]),
        &zones,
        Some(&i3),
    );
    assert!(names(&out).contains(&"I3".to_string()), "I3: {out}");

    // I5: the swap stays on across the next QSO's start (the hook keeps it on after the CQ)
    let i5 = |got: &mut Looks, now: f64| {
        if now >= 12.0 {
            got[0].swapped = true;
        }
    };
    let cq = qso(vec![
        json!({"t": 9, "swap": true}),
        json!({"t": 12, "ch": 0, "words": "CQ TEST OK1AA TEST "}),
        json!({"t": 13, "tick": true}),
    ]);
    let out = run_with(&cq, &zones, Some(&i5));
    assert!(names(&out).contains(&"I5".to_string()), "I5: {out}");
    let out = run(&cq, &zones);
    assert!(
        names(&out).is_empty(),
        "the swap ends with the CQ: {}",
        names(&out).join(",")
    );

    // I4 (real card, no hook): a retune forgets the stations, the exchange of the caller stays on the card
    let forget = run(
        &qso(vec![
            json!({"t": 9, "forget": true}),
            json!({"t": 10, "tick": true}),
        ]),
        &zones,
    );
    assert!(
        names(&forget).contains(&"I4".to_string()),
        "I4 on the real card: {}",
        names(&forget).join(",")
    );
}

/// The read-only functions of the cards for the checks (`QsoModel::qso_starts`, `QsoBank::card_probes`): the starts count each CQ
/// and each first exchange after a QSO, and the swap is on until the next start.
#[test]
fn the_card_probes_count_the_qso_starts_and_the_swap() {
    let mut card = QsoBank::new(ExchangeFormat::RstZone, "");
    let main = |c: &QsoBank| c.card_probes()[0];
    feed(&mut card, "CQ TEST DL1ABC TEST ", 1.0);
    assert_eq!(main(&card).qso_starts, 1, "a CQ starts a QSO");
    feed(&mut card, "S52AB 5NN 14 ", 6.0);
    card.tick(9.0);
    card.swap_roles(None);
    assert!(main(&card).swapped, "the swap is on");
    assert_eq!(main(&card).qso_starts, 1, "the exchange is the same QSO");
    feed(&mut card, "CQ TEST OK1AA TEST ", 12.0);
    assert_eq!(main(&card).qso_starts, 2, "the next CQ starts a QSO");
    assert!(!main(&card).swapped, "the next QSO is not swapped");
    assert!(
        card.card_probes().iter().all(|p| p.channel.is_none()),
        "without channel cards only the main card is probed"
    );
}

/// Feeds the characters of `text` to `card` as the runner does: one stamp every [`TOKEN_S`] from `t0`, channel 0.
#[cfg(test)]
fn feed(card: &mut QsoBank, text: &str, t0: f64) {
    let mut toks = encode(text.trim_end()).unwrap();
    if text.ends_with(' ') {
        toks.push(SPACE);
    }
    for (i, tok) in toks.into_iter().enumerate() {
        card.push(0, &DecodedChar::new(tok, t0 + TOKEN_S * i as f64, 0.9));
    }
}

#[test]
fn the_defect_ids_and_the_references_are_checked() {
    assert!(is_defect_id("a12"));
    assert!(is_defect_id("L8-a3"));
    assert!(is_defect_id("RC-2"));
    assert!(is_defect_id("RC6-10"));
    assert!(!is_defect_id("SPEC18-lost-cq"));
    assert!(!is_defect_id("DL1ABC"));
    assert!(
        ref_problem("RC-2 (testdata/scenarios/REFERENCES.md), crates/cw-lang/src/sender.rs")
            .is_none()
    );
    assert!(
        ref_problem("RC-2 (testdata/scenarios/NO-SUCH-FILE.md), crates/cw-lang/src/sender.rs")
            .is_some(),
        "the named file does not exist"
    );
    assert!(
        ref_problem("L8-a99 (nie ma), testdata/scenarios/REFERENCES.md").is_some(),
        "the id is not in that file"
    );
    assert!(
        ref_problem("RC-2 (testdata/scenarios)").is_some(),
        "a directory is not a file"
    );
    assert!(ref_problem("RC-2 without a file").is_some());
}
