//! The card on sound (T38.20, plan B step B0g): the scenes of four situations of the
//! `qso-gen-v2-draft` generator are rendered to audio (as the tempo gate does), decoded by a web `Session` with the neural model, and
//! the card the page reads is measured against the truth: M1 (identity of the exchange on the card, a decoding error in its own column),
//! and M3 (jumps of the run area per QSO). The card is read twice from the same decode: the old card (`card` empty) and the automaton
//! (`card` = `b`, the hidden flag of the page). The decoded characters of the two runs must be the same; the test records it.
//!
//! Not measured on sound: M4 (the invariants I1–I8 are checked on the bank by the data command `card-bench`; the web session does not show the
//! bank), and the operator's mode (the page has no mode of the card yet, B5: the card runs in listen mode, the default).
//!
//! Run (release; this takes minutes):
//! `cargo test --release -p cw-web --test card_sound -- --ignored --nocapture`
//! The JSON goes to `CARD_SOUND_OUT` (default `target/card_sound.json`, ignored by git).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::qsogen::{Role, Session as Truth, Situation};
use cw_sim::qsogen_v2;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{Assets, Session};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The v2 generator's positions (in `qsogen_v2::KINDS`) of the situations measured: a, e, h-wpm14, i.
const POSITIONS: [usize; 4] = [0, 4, 8, 13];
/// Sessions per situation (the first ones of the run with seed [`SEED`]).
const PER_SITUATION: usize = 20;
/// The seed of the sessions (as the card bench's `--seed 1`).
const SEED: u64 = 1;
/// The signal to noise ratio of the scenes (the tempo gate's main cell).
const SNR_DB: f64 = 14.0;
/// Worker threads (one session per job; the decoder is single-threaded).
const JOBS: usize = 4;
/// The lead-in before the first transmission (seconds of noise).
const LEAD_IN_S: f64 = 1.0;
/// The silence between two transmissions at least (seconds).
const MIN_GAP_S: f64 = 0.5;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rx() -> RxParams {
    RxParams {
        filter: None,
        agc: None,
        out_rms_dbfs: Some(-20.0),
    }
}

/// One scene: `text` keyed with `fist`, then `gap` seconds of silence.
fn scene(
    seed: u64,
    fist: &Fist,
    text: &str,
    lead_in_s: f64,
    gap: f64,
    min_content_s: f64,
) -> Scenario {
    Scenario {
        seed,
        lead_in_s,
        lead_out_s: gap,
        min_content_s,
        primary: Station {
            text: text.to_string(),
            fist: fist.clone(),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: SNR_DB,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: rx(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// The stream seconds of each heard transmission: `(start, end)` of its words, `None` when it is not in the audio.
type Spans = Vec<Option<(f64, f64)>>;

/// The session as 8 kHz samples (the tempo gate's rendering) and the span of each transmission in it.
fn render_session(t: &Truth) -> (Vec<f32>, Spans) {
    let mut rng = Rng::from_seed(SEED).fork(t.index as u64 + 77);
    let fist = if t.situation == Situation::Speed(14) {
        sample_fist(FistKind::Paddle, t.situation.wpm(), &mut rng)
    } else {
        Fist::machine(t.situation.wpm())
    };
    let mut out = Vec::new();
    let mut spans: Spans = vec![None; t.transmissions.len()];
    let lead = scene(
        SEED * 1000 + t.index as u64 * 100,
        &fist,
        "",
        LEAD_IN_S,
        0.0,
        LEAD_IN_S,
    );
    out.extend(render(&lead).0);
    let mut prev_end: Option<f64> = None;
    for (k, tx) in t.transmissions.iter().enumerate() {
        if !tx.heard {
            continue;
        }
        // the silence before the transmission is the truth's gap from the end of the last one (its word space is in `t_end`)
        let gap = prev_end.map_or(LEAD_IN_S, |p| (tx.t_start - p).max(MIN_GAP_S));
        let seed = SEED * 1000 + t.index as u64 * 100 + 1 + k as u64;
        let samples = render(&scene(seed, &fist, &tx.keyed, gap, 0.0, 0.0)).0;
        let start = out.len() as f64 / 8000.0 + gap;
        let end = (out.len() + samples.len()) as f64 / 8000.0;
        spans[k] = Some((start, end));
        out.extend(samples);
        prev_end = Some(tx.t_end);
    }
    (out, spans)
}

/// The rendered samples at 48 kHz (every sample repeated six times, as the tempo gate does).
fn to_48k(s: &[f32]) -> Vec<f32> {
    s.iter().flat_map(|&x| [x; 6]).collect()
}

/// What one decoding run gives: the cards read with their stream time, and the decoded characters with their times.
struct Decoded {
    cards: Vec<(f64, Value)>,
    chars: Vec<(f64, String)>,
}

impl Decoded {
    /// The card the page shows at stream time `t` (the last one read at or before it).
    fn card_at(&self, t: f64) -> Value {
        self.cards
            .iter()
            .rev()
            .find(|(now, _)| *now <= t)
            .map_or(Value::Null, |(_, v)| v.clone())
    }

    /// The decoded text between `from` and `to` (stream seconds), without spaces, upper case.
    fn text_between(&self, from: f64, to: f64) -> String {
        self.chars
            .iter()
            .filter(|(t, _)| *t >= from && *t <= to)
            .map(|(_, s)| s.as_str())
            .collect::<String>()
            .to_uppercase()
    }
}

/// Decodes the audio with the given card engine flag (`""` the old card, `"b"` the automaton).
fn decode(audio48: &[f32], own: &str, card: &str, assets: &Assets) -> Decoded {
    let config = json!({
        "mode": "fixed",
        "anchor_unix_s": 1_700_000_000u64,
        "workspace": "contest",
        "exchange": "RstZone",
        "decoder": "neural",
        "card": card,
        "my_call": if own.is_empty() { Value::Null } else { json!(own) },
    });
    let cfg = cw_web::parse_config(&config.to_string()).expect("config");
    let mut s = Session::new(&cfg, assets).expect("session");
    let mut d = Decoded {
        cards: Vec::new(),
        chars: Vec::new(),
    };
    let take = |ev: &str, d: &mut Decoded| {
        let v: Value = serde_json::from_str(ev.trim()).unwrap_or(Value::Null);
        for e in v.as_array().into_iter().flatten() {
            if e["type"] == "char" {
                let t = e["time_s"].as_f64().unwrap_or(0.0);
                d.chars
                    .push((t, e["text"].as_str().unwrap_or("").to_string()));
            }
        }
    };
    for chunk in audio48.chunks(2048) {
        let ev = s.push_audio(chunk);
        take(&ev, &mut d);
        if let Some(c) = s.take_cards() {
            d.cards.push((
                s.stream_time_s(),
                serde_json::from_str(&c).expect("card json"),
            ));
        }
    }
    let ev = s.finish();
    take(&ev, &mut d);
    if let Some(c) = s.take_cards() {
        d.cards.push((
            s.stream_time_s(),
            serde_json::from_str(&c).expect("card json"),
        ));
    }
    d
}

/// Same callsign for the card: equal, or one letter wrong or missing (the sender rule's reading).
fn same_call(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (long, short) = if x.len() >= y.len() {
        (&x, &y)
    } else {
        (&y, &x)
    };
    if long.len() == short.len() {
        return long
            .iter()
            .zip(short.iter())
            .filter(|(p, q)| p != q)
            .count()
            <= 1;
    }
    if long.len() != short.len() + 1 {
        return false;
    }
    (0..long.len()).any(|i| {
        let mut v = long.clone();
        v.remove(i);
        &v == short
    })
}

/// The tally of one engine on one situation (M1 with the decoder's error in its own column, M3 per QSO).
#[derive(Default, Clone, Serialize)]
struct Tally {
    sessions: u64,
    exchanges: u64,
    decode_error: u64,
    right: u64,
    wrong: u64,
    wrong_ceiling: u64,
    unknown: u64,
    unknown_ceiling: u64,
    none: u64,
    qsos: u64,
    m3a: u64,
    m3b: u64,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.sessions += o.sessions;
        self.exchanges += o.exchanges;
        self.decode_error += o.decode_error;
        self.right += o.right;
        self.wrong += o.wrong;
        self.wrong_ceiling += o.wrong_ceiling;
        self.unknown += o.unknown;
        self.unknown_ceiling += o.unknown_ceiling;
        self.none += o.none;
        self.qsos += o.qsos;
        self.m3a += o.m3a;
        self.m3b += o.m3b;
    }
}

/// Measures one decoded session on the card of one engine.
fn measure(t: &Truth, spans: &Spans, d: &Decoded) -> Tally {
    let mut tl = Tally {
        sessions: 1,
        ..Tally::default()
    };
    for e in &t.exchanges {
        let Some((s0, s1)) = spans[e.tx] else {
            continue;
        };
        if e.sender.role == Role::Operator {
            continue;
        }
        tl.exchanges += 1;
        // a reading is wrong (decoding error, its own column) when the transmission was damaged on the air, or when it names the
        // sender and the decoder did not give that callsign; a report that does not name its sender is read by the card alone
        let tx = &t.transmissions[e.tx];
        let names = tx.keyed.split_whitespace().any(|w| w == e.sender.call);
        let heard = d.text_between(s0 - 0.2, s1 + 0.5);
        if tx.damage.is_some() || (names && !heard.contains(&e.sender.call.to_ascii_uppercase())) {
            tl.decode_error += 1;
            continue;
        }
        // the card is read from 0.1 s after the transmission's ideal end (its word space, as the card bench's M1) for up to 2.5 s: the
        // decoder closes a word at the next silence, so a field can come a second or two late; the window stops at the next
        // transmission (plus 1 s). Right when the card shows the exchange at any moment of the window; otherwise the last state decides.
        let look0 = s0 + (tx.t_end - tx.t_start) + 0.1;
        let next = spans
            .iter()
            .flatten()
            .map(|s| s.0)
            .filter(|&st| st > s1 + 0.01)
            .fold(f64::INFINITY, f64::min);
        let look1 = (look0 + 2.5).min(next + 1.0).max(look0);
        // the states of the window: the one at its start (the card as it stood) and every change inside it
        let mut window: Vec<Value> = vec![d.card_at(look0)];
        window.extend(
            d.cards
                .iter()
                .filter(|(now, _)| *now > look0 && *now <= look1)
                .map(|(_, v)| v.clone()),
        );
        let exp = match e.sender.role {
            Role::Run => "run",
            _ => "caller",
        };
        let oth = if exp == "run" { "caller" } else { "run" };
        let sender = e.sender.call.as_str();
        let ceiling = e.ambiguous();
        let identity = |card: &Value| -> bool {
            let ex = &card["exchange"][exp];
            ex["call"].as_str().is_some_and(|c| same_call(c, sender))
                && ex["report"].as_str() == Some(e.report.as_str())
                && e.field
                    .as_deref()
                    .is_none_or(|f| ex["field"].as_str() == Some(f))
        };
        if window.iter().any(&identity) {
            tl.right += 1;
            continue;
        }
        let card = window.last().cloned().unwrap_or(Value::Null);
        let ex = &card["exchange"];
        let call = |a: &str| ex[a]["call"].as_str().map(str::to_string);
        let report = |a: &str| ex[a]["report"].as_str().map(str::to_string);
        if call(exp).is_some_and(|c| same_call(&c, sender)) {
            // the station is on its area with another report or field: an exchange of the card that is not the truth's
            tl.wrong += 1;
            tl.wrong_ceiling += u64::from(ceiling);
        } else if call(oth).is_some_and(|c| same_call(&c, sender)) {
            tl.wrong += 1;
            tl.wrong_ceiling += u64::from(ceiling);
        } else if call(exp).as_deref() == Some("?") {
            tl.unknown += 1;
            tl.unknown_ceiling += u64::from(ceiling);
        } else if call(exp).is_some() && report(exp).is_some() {
            tl.wrong += 1;
            tl.wrong_ceiling += u64::from(ceiling);
        } else {
            tl.none += 1;
        }
    }
    // M3: the run area's callsign inside one QSO: a jump to another station (M3a), a change of the spelling of the same one (M3b)
    for q in &t.qsos {
        let txs: Vec<usize> = t
            .transmissions
            .iter()
            .enumerate()
            .filter(|(_, tx)| tx.qso == Some(q.index) && tx.heard)
            .map(|(k, _)| k)
            .collect();
        let (Some(from), Some(to)) = (
            txs.iter()
                .filter_map(|&k| spans[k].map(|s| s.0))
                .reduce(f64::min),
            txs.iter()
                .filter_map(|&k| spans[k].map(|s| s.1))
                .reduce(f64::max),
        ) else {
            continue;
        };
        tl.qsos += 1;
        let mut prev: Option<String> = None;
        for (now, card) in &d.cards {
            if *now < from || *now > to + 0.5 {
                continue;
            }
            let Some(c) = card["exchange"]["run"]["call"].as_str() else {
                continue;
            };
            if c == "?" {
                continue;
            }
            if let Some(p) = &prev {
                if p != c {
                    if same_call(p, c) {
                        tl.m3b += 1;
                    } else {
                        tl.m3a += 1;
                    }
                }
            }
            prev = Some(c.to_string());
        }
    }
    tl
}

/// One session: the same audio decoded twice (old card, automaton). Returns the two tallies and whether the decoded text is the same.
struct Outcome {
    situation: String,
    legacy: Tally,
    automaton: Tally,
    same_text: bool,
    audio_s: f64,
}

fn one_session(index: usize, assets: &Assets) -> Outcome {
    let truth = qsogen_v2::generate(SEED, index);
    let (audio, spans) = render_session(&truth);
    let audio48 = to_48k(&audio);
    let own = truth.own_call.clone();
    let legacy = decode(&audio48, &own, "", assets);
    let automaton = decode(&audio48, &own, "b", assets);
    let same_text = legacy.chars == automaton.chars;
    let mut l = measure(&truth, &spans, &legacy);
    let mut a = measure(&truth, &spans, &automaton);
    l.sessions = 1;
    a.sessions = 1;
    Outcome {
        situation: truth.situation.name(),
        legacy: l,
        automaton: a,
        same_text,
        audio_s: audio.len() as f64 / 8000.0,
    }
}

#[derive(Serialize)]
struct SituationOut {
    legacy: Tally,
    automaton: Tally,
}

#[test]
#[ignore = "slow: decodes 80 sessions twice with the neural model (release, minutes); the result is the JSON of CARD_SOUND_OUT"]
fn the_card_on_sound_for_four_situations() {
    let model = root().join("models/cw-v1-s-v7");
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    // `CARD_SOUND_N` sets the sessions per situation for a smoke run (the default is the measurement's 20)
    let per_situation: usize = std::env::var("CARD_SOUND_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(PER_SITUATION);
    let indices: Vec<usize> = POSITIONS
        .iter()
        .flat_map(|&p| (0..per_situation).map(move |n| 16 * n + p))
        .collect();
    let chunk = indices.len().div_ceil(JOBS);
    let started = Instant::now();
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = indices
            .chunks(chunk)
            .map(|part| {
                let assets = &assets;
                scope.spawn(move || {
                    part.iter()
                        .map(|&i| one_session(i, assets))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a session worker"))
            .collect()
    });
    let mut by_situation: BTreeMap<String, SituationOut> = BTreeMap::new();
    let mut all = SituationOut {
        legacy: Tally::default(),
        automaton: Tally::default(),
    };
    let mut identical = 0usize;
    let mut audio_s = 0.0;
    for o in &outcomes {
        let e = by_situation
            .entry(o.situation.clone())
            .or_insert_with(|| SituationOut {
                legacy: Tally::default(),
                automaton: Tally::default(),
            });
        e.legacy.add(&o.legacy);
        e.automaton.add(&o.automaton);
        all.legacy.add(&o.legacy);
        all.automaton.add(&o.automaton);
        identical += usize::from(o.same_text);
        audio_s += o.audio_s;
    }
    let report = json!({
        "generator": qsogen_v2::GENERATOR,
        "seed": SEED,
        "sessions_per_situation": per_situation,
        "snr_db": SNR_DB,
        "decoder": "neural",
        "model": "models/cw-v1-s-v7",
        "mode": "listen (the page has no operator mode yet)",
        "decoded_text_identical_in_both_runs": identical,
        "sessions": outcomes.len(),
        "audio_seconds": audio_s,
        "wall_seconds": started.elapsed().as_secs_f64(),
        "all": all,
        "situations": by_situation,
        "notes": [
            "window: the card is right when any state of the window shows the exchange (lenient; the states are the card at the window's start and every change in it)",
            "M3a on sound is not comparable with card-bench: it also counts the run station's changes caused by decoding errors",
            "the sound measure is not the card-bench M1: the window and the identity are read from the decoded card (see the module notes)",
        ],
    });
    // a relative path is read from the repository root (not from the crate directory the test runs in)
    let out = std::env::var("CARD_SOUND_OUT").map_or_else(
        |_| root().join("target/card_sound.json"),
        |p| {
            let p = PathBuf::from(p);
            if p.is_relative() {
                root().join(p)
            } else {
                p
            }
        },
    );
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).expect("output directory");
    }
    std::fs::write(&out, serde_json::to_string_pretty(&report).expect("json")).expect("write");
    println!("wrote {}", out.display());
    println!(
        "{}",
        serde_json::to_string_pretty(&report["all"]).expect("json")
    );
}
