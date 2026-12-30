//! What the operator sees while the dial of the radio is turned fast (T39.36, FUNC6.4): the callsign at the trace, the exchange card, the queue of the
//! Radar, the channels and the words beside the traces, on the sound of the scenes of `docs/design/func6-makieta/band.py`. The sound and the readings of
//! the radio go the way of the page into one [`Session`]. A reading may come up to 1.2 s before its sound (the sound card, the filters of an SDR) or
//! 0.5 s after it, and at any moment of the quarter of a second between two readings: every case runs with all of these.
//!
//! - **scene A**: the five stations of the contest, the dial +360 Hz in 18-19.8 s and back in 34-35.8 s, with many signals and with the one at 640 Hz;
//! - **scene B**: the one station of the ragchew at 620 Hz, the dial −60 Hz in 12-13 s and back in 28-30 s.
//!
//! The thresholds are the ones recorded before the code in `docs/QUESTIONS.md` (2026-12-23, the UX review of the dial); the tests fail beyond any of
//! them. The last results: `docs/results/t406-przesuniecie-torow.md` and `docs/results/func6-widok-pionowy.md`.
//!
//! With the numbers: `cargo test --release -p cw-web --test dial_scenes -- --nocapture --test-threads 1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_core::token::encode;
use cw_sim::keying::{key_text, Fist};
use cw_web::{parse_config, Assets, Session};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const RATE: f64 = 8000.0;
const BLOCK: usize = 400;
const BLOCK_S: f64 = BLOCK as f64 / RATE;
/// The tone that is listened to in scene A, and the pitch of the radio.
const TONE: f64 = 640.0;
/// How much later than its sound a reading of the radio comes, s; below 0 it comes before it.
const LAGS_S: [f64; 7] = [-1.2, -0.9, -0.6, -0.3, 0.0, 0.2, 0.5];
/// When in the quarter of a second the readings come, s.
const PHASES_S: [f64; 3] = [0.0, 0.1, 0.2];

// ---------- the band ----------

/// A station as in `band.py`: tone, WPM, amplitude, the start of its first over, the pause between the overs, the overs in turn.
struct Plan {
    hz: f64,
    wpm: f64,
    amp: f64,
    first_s: f64,
    pause_s: f64,
    overs: &'static [&'static str],
}

impl Plan {
    /// Its own callsign.
    fn call(&self) -> &'static str {
        let words = self.overs[0].split(' ');
        let mut calls = words.filter(|w| w.len() > 4);
        calls.next().unwrap()
    }

    /// Whether a word of a card is one that this station sends.
    fn sends(&self, word: &str) -> bool {
        self.overs.iter().any(|o| o.split(' ').any(|w| w == word))
    }
}

const fn plan(
    hz: f64,
    wpm: f64,
    amp: f64,
    first_s: f64,
    pause_s: f64,
    overs: &'static [&'static str],
) -> Plan {
    Plan {
        hz,
        wpm,
        amp,
        first_s,
        pause_s,
        overs,
    }
}

const CONTEST: &[Plan] = &[
    plan(
        460.0,
        28.0,
        0.16,
        0.3,
        2.6,
        &[
            "CQ TEST SP5QTH SP5QTH TEST",
            "DL5QSL 5NN 14",
            "TU SP5QTH TEST",
            "OK1QRV 5NN 14",
            "TU SP5QTH TEST",
        ],
    ),
    plan(
        640.0,
        32.0,
        0.09,
        1.2,
        2.2,
        &[
            "CQ TEST OH2QTH OH2QTH",
            "I2QSB 5NN 15",
            "TU OH2QTH",
            "CQ TEST OH2QTH OH2QTH",
        ],
    ),
    plan(
        820.0,
        24.0,
        0.035,
        0.8,
        3.0,
        &["TEST F6QTH F6QTH TEST", "G4QRN 5NN 14", "TU F6QTH TEST"],
    ),
    plan(
        1000.0,
        34.0,
        0.20,
        2.0,
        2.4,
        &[
            "CQ WW K1QRZ K1QRZ",
            "SP9QSO 5NN 5",
            "TU K1QRZ",
            "CQ WW K1QRZ K1QRZ",
            "ON6QSD 5NN 5",
            "TU K1QRZ",
        ],
    ),
    plan(
        1130.0,
        26.0,
        0.06,
        0.5,
        2.8,
        &["TEST LZ3QRP LZ3QRP", "YO5QTR 5NN 20", "TU LZ3QRP TEST"],
    ),
];
const RAGCHEW: &[Plan] = &[plan(
    620.0,
    18.0,
    0.12,
    0.5,
    3.0,
    &[
        "GM ADAM TNX FER CALL UR RST 579 579 NAME EWA EWA QTH KRAKOW",
        "RIG IC7300 ANT DIPOLE WX SUNNY 12C HW CPY",
    ],
)];

/// The sound of the scene with the dial at `dial(t)`; the radio passes 150 to 3400 Hz.
fn sound(stations: &[Plan], seconds: f64, dial: &dyn Fn(f64) -> f64) -> Vec<f32> {
    let n = (seconds * RATE) as usize;
    let mut rng = Rng::from_seed(6);
    let mut out: Vec<f64> = (0..n).map(|_| 0.02 * rng.normal()).collect();
    for (k, s) in stations.iter().enumerate() {
        let mut gate = vec![0.0f64; n];
        let (mut at, mut i) = (s.first_s, 0);
        while at < seconds - 2.0 {
            let tokens = encode(s.overs[i % s.overs.len()]).unwrap();
            let marks = key_text(&tokens, &Fist::machine(s.wpm), &mut rng).marks;
            for m in &marks {
                let (a, b) = (
                    ((at + m.t_on) * RATE) as usize,
                    ((at + m.t_off) * RATE) as usize,
                );
                gate[a.min(n)..b.min(n)].fill(1.0);
            }
            at += marks.last().unwrap().t_off + s.pause_s;
            i += 1;
        }
        // edges of 10 ms
        let edge: Vec<f64> = (0..80)
            .map(|j| 0.5 - 0.5 * (std::f64::consts::TAU * f64::from(j) / 79.0).cos())
            .collect();
        let sum: f64 = edge.iter().sum();
        let mut phase = 0.0f64;
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f64 / RATE;
            let hz = s.hz - dial(t);
            phase = (phase + hz / RATE).fract();
            if !(150.0..=3400.0).contains(&hz) || i < 40 || i + 40 >= n {
                continue;
            }
            let near = &gate[i - 40..i + 40];
            let g = if near.iter().all(|x| *x == near[0]) {
                near[0]
            } else {
                near.iter().zip(&edge).map(|(a, b)| a * b).sum::<f64>() / sum
            };
            let k = k as f64;
            let turn = std::f64::consts::TAU * (0.11 + 0.03 * k) * t + 4.0 * k;
            let fade = 1.0 - 0.25 * (0.5 + 0.5 * turn.sin());
            *o += s.amp * g * fade * (std::f64::consts::TAU * phase).sin();
        }
    }
    out.into_iter()
        .map(|x| x.clamp(-0.99, 0.99) as f32)
        .collect()
}

/// The dial goes `way` Hz in `out` (from, to) and back in `back`.
fn there_and_back(way: f64, out: (f64, f64), back: (f64, f64)) -> impl Fn(f64) -> f64 {
    move |t| {
        let part = |(a, b): (f64, f64)| ((t - a) / (b - a)).clamp(0.0, 1.0);
        way * (part(out) - part(back))
    }
}

// ---------- the session ----------

/// How a run is made.
#[derive(Clone, Copy, Debug)]
struct Case {
    many: bool,
    lag_s: f64,
    phase_s: f64,
    /// The program is switched on at this time of the band, s.
    from_s: f64,
    linked: bool,
}

/// All the readings of the radio for `many` and `from_s`.
fn cases(many: bool, from_s: f64) -> Vec<Case> {
    let lags = LAGS_S.iter();
    lags.flat_map(|&lag_s| {
        PHASES_S.map(|phase_s| Case {
            many,
            lag_s,
            phase_s,
            from_s,
            linked: true,
        })
    })
    .collect()
}

/// What an open channel shows.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    id: u64,
    hz: f64,
    /// The callsign at its trace, as the page and the program put it together.
    label: Option<String>,
}

/// What a card shows: the words in its two areas.
type Card = Vec<String>;

/// The screen after a block, on the time of the band.
struct Frame {
    t: f64,
    open: Vec<Shown>,
    /// The one card.
    card: Card,
    /// The run station of the one card and its caller.
    who: [Option<String>; 2],
    /// The cards of the channels: tone, how long closed, words.
    cards: Vec<(f64, Option<f64>, Card)>,
    /// The run station and the caller of each of these cards.
    whos: Vec<[Option<String>; 2]>,
    /// The queue: the callsigns of its places.
    queue: Vec<String>,
}

#[derive(Default)]
struct Run {
    frames: Vec<Frame>,
    /// The words of the text and when their last letter came.
    text: Vec<(f64, String)>,
    /// Channels opened, with the time.
    opened: Vec<f64>,
    /// The words that stood beside a trace, and since when.
    words: Vec<(f64, String)>,
    /// The words with the colour of a callsign, by channel and time of the first letter, us: the time of the last letter and the word.
    calls: BTreeMap<(u64, i64), (f64, String)>,
    /// The same beside the traces, by the time of the place, s.
    trace_calls: Vec<(f64, String)>,
}

fn assets() -> Assets {
    let mut assets = Assets::default();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7");
    assets.model_meta = std::fs::read_to_string(dir.join("model.json")).unwrap();
    assets.model_stream = std::fs::read(dir.join("model-stream.onnx")).unwrap();
    assets
}

/// The words of an area or of a card.
fn card_words(card: &Value) -> Card {
    let areas = [&card["run"], &card["caller"]];
    let fields = areas
        .iter()
        .flat_map(|a| [&a["call"], &a["report"], &a["field"]]);
    fields
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

/// The run station of a card and its caller.
fn who(card: &Value) -> [Option<String>; 2] {
    ["run", "caller"].map(|a| card[a]["call"].as_str().map(str::to_owned))
}

fn run(stations: &[Plan], seconds: f64, dial: &dyn Fn(f64) -> f64, case: &Case) -> Run {
    let config = format!(
        r#"{{"sample_rate":8000,"mode":"{}","freq_hz":{TONE},"decoder":"neural","workspace":"contest","exchange":"RstZone","per_channel":{},"collect_channels":true}}"#,
        if case.many { "multi" } else { "single" },
        case.many
    );
    let mut s = Session::new(&parse_config(&config).unwrap(), &assets()).unwrap();
    s.set_letters(
        r#"{"columns_per_s":16,"picture":null,"lines":{"letter_w":7.2,"width":1280,"lo_hz":300,"hi_hz":1200,"row_h":0.4140625,"uncertain_below":0.6,"unreadable_below":0.3,"revised":true,"front":[]}}"#,
    )
    .unwrap();
    let mut r = Run::default();
    let (mut cards, mut radar) = (Value::Null, Value::Null);
    let mut told: BTreeSet<(u64, u64, String)> = BTreeSet::new();
    let mut open_words: BTreeMap<u64, String> = BTreeMap::new();
    let audio = sound(stations, seconds, dial);
    let from = (case.from_s * RATE) as usize;
    for (i, block) in audio[from..].chunks(BLOCK).enumerate() {
        let stream_s = (i + 1) as f64 * BLOCK_S;
        let t = case.from_s + stream_s;
        let mut heard = vec![s.push_audio(block)];
        let readings = |t: f64| ((t - case.phase_s) / 0.25 + 1e-9).floor();
        if case.linked && readings(stream_s) > readings(stream_s - BLOCK_S) {
            let hz = 7_030_000.0 + dial(t - case.lag_s).round();
            let radio = format!(
                r#"{{"freq_hz":{hz},"mode":"cw","ptt":false,"display":"signal","pitch_hz":{TONE}}}"#
            );
            heard.push(s.read_dial(&radio, t).unwrap());
        }
        for json in heard {
            for e in serde_json::from_str::<Vec<Value>>(&json).unwrap() {
                let id = e["channel"].as_u64().unwrap_or(u64::MAX);
                let mut done = false;
                match e["type"].as_str().unwrap() {
                    "opened" => r.opened.push(t),
                    "closed" => done = true,
                    "words" => {
                        for w in e["words"].as_array().unwrap() {
                            let from = w["t_start"].as_f64().unwrap() + case.from_s;
                            let to = w["t_end"].as_f64().unwrap() + case.from_s;
                            let key = (w["channel"].as_u64().unwrap(), (from * 1e6) as i64);
                            let text = w["text"].as_str().unwrap().to_owned();
                            r.calls.remove(&key);
                            if w["kind"] == "call" {
                                r.calls.insert(key, (to, text));
                            }
                        }
                    }
                    "char" => {
                        let text = e["text"].as_str().unwrap();
                        done = text == " ";
                        open_words.entry(id).or_default().push_str(text.trim());
                    }
                    _ => {}
                }
                if done {
                    let word = open_words.remove(&id).unwrap_or_default();
                    if !word.is_empty() {
                        r.text.push((t, word));
                    }
                }
            }
        }
        if let Some(json) = s.take_cards() {
            cards = serde_json::from_str(&json).unwrap();
        }
        if let Some(json) = s.take_radar() {
            radar = serde_json::from_str(&json).unwrap();
        }
        if let Some(json) = s.take_letters() {
            for line in serde_json::from_str::<Vec<Value>>(&json).unwrap() {
                let at = (line["at_s"].as_f64().unwrap() * 100.0) as u64;
                for w in line["words"].as_array().unwrap() {
                    let letters = w["letters"].as_array().unwrap().iter();
                    let text: String = letters.map(|l| l["text"].as_str().unwrap()).collect();
                    if w["kind"] == "call" {
                        let place = line["at_s"].as_f64().unwrap() + case.from_s;
                        r.trace_calls.push((place, text.clone()));
                    }
                    if told.insert((line["channel"].as_u64().unwrap(), at, text.clone())) {
                        r.words.push((t, text));
                    }
                }
            }
        }
        let empty = Vec::new();
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let (calls, rows) = (list(&cards["channel_calls"]), list(&radar["rows"]));
        let of = |rows: &[Value], id: u64| rows.iter().find(|x| x["channel"] == id).cloned();
        let row_call = |id: u64| {
            let call = of(&rows, id)?["call"].clone();
            let doubt = if call["uncertain"] == true { "?" } else { "" };
            Some(format!("{}{doubt}", call["text"].as_str()?))
        };
        let channels = serde_json::from_str::<Vec<Value>>(&s.channels_json()).unwrap();
        let open = channels.iter().map(|c| {
            let id = c["channel"].as_u64().unwrap();
            let (row, card) = (row_call(id), of(&calls, id));
            let card = card.as_ref().and_then(|x| x["call"].as_str());
            Shown {
                id,
                hz: c["freq_hz"].as_f64().unwrap(),
                label: cw_lang::wf_label::label_call(row.as_deref(), card).map(str::to_owned),
            }
        });
        let slots = radar["sap"]["queue"]["slots"].as_array().unwrap_or(&empty);
        r.frames.push(Frame {
            t,
            open: open.collect(),
            card: card_words(&cards["exchange"]),
            who: who(&cards["exchange"]),
            whos: list(&cards["exchange"]["channels"])
                .iter()
                .map(who)
                .collect(),
            cards: list(&cards["exchange"]["channels"])
                .iter()
                .map(|c| {
                    (
                        c["hz"].as_f64().unwrap(),
                        c["closed_for"].as_f64(),
                        card_words(c),
                    )
                })
                .collect(),
            queue: slots.iter().filter_map(|c| row_call(c.as_u64()?)).collect(),
        });
    }
    r
}

/// Works the cases out four at a time, in their order.
fn each<C: Sync, R: Send>(cases: &[C], row: impl Fn(&C) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(c) = cases.get(i) else { break };
                let r = row(c);
                done.lock().unwrap().push((i, r));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|x| x.0);
    done.into_iter().map(|x| x.1).collect()
}

fn scene_a() -> impl Fn(f64) -> f64 {
    there_and_back(360.0, (18.0, 19.8), (34.0, 35.8))
}

/// The callsign of a label without what stands around it, `CQ OH2QTH`, `OH2QTH?`.
fn bare(label: &str) -> &str {
    label.trim_start_matches("CQ ").trim_end_matches('?')
}

/// The seconds of `[from_s, to_s)` in which `wrong` holds.
fn seconds(r: &Run, from_s: f64, to_s: f64, wrong: impl Fn(&Frame) -> bool) -> f64 {
    let now = r.frames.iter().filter(|f| (from_s..to_s).contains(&f.t));
    now.filter(|f| wrong(f)).count() as f64 * BLOCK_S
}

/// The dial rests, its last reading has come at any of [`LAGS_S`], and the engine has opened the channel at the tone, s after the turn.
const READ_S: f64 = 1.3;
/// The same with a second for the channels to settle.
const SETTLED_S: f64 = 2.5;
/// The ends of the two turns of scene A, s.
const THERE_S: f64 = 19.8;
const BACK_S: f64 = 35.8;
/// The dial leaves this much before the sound at the latest, s.
const EARLY_S: f64 = 1.2;

/// What went wrong for one signal, s, after the first turn and after the second one.
#[derive(Debug, Default, Clone, Copy)]
struct One {
    /// The card shows what only the station before sent.
    before: [f64; 2],
    /// Until the callsign that was at the trace before the first turn is there again.
    label: f64,
    /// It was there.
    had: bool,
    /// The card says `?` for the station whose callsign is at the trace, without doubt.
    nameless: f64,
}

fn one(r: &Run) -> One {
    let (ours, other) = (&CONTEST[1], &CONTEST[3]);
    let left = |gone: &'static Plan, here: &'static Plan| {
        move |f: &Frame| f.card.iter().any(|w| gone.sends(w) && !here.sends(w))
    };
    let named = |f: &Frame| {
        let own = f.open.iter().filter_map(|c| c.label.as_deref());
        own.map(bare).any(|l| l == ours.call())
    };
    One {
        before: [
            seconds(r, THERE_S + READ_S, 34.0 - EARLY_S, left(ours, other)),
            seconds(r, BACK_S + READ_S, 52.0, left(other, ours)),
        ],
        label: seconds(r, BACK_S + READ_S, 60.0, |f| !named(f)),
        had: seconds(r, 16.0, 16.75, |f| !named(f)) < BLOCK_S,
        nameless: seconds(r, 0.0, 62.0, |f| {
            let sure = |c: &Shown| {
                let label = c.label.as_deref().filter(|l| !l.ends_with('?'));
                label.is_some_and(|l| f.who[1].as_deref() != Some(bare(l)))
            };
            f.who[0].as_deref() == Some("?") && f.open.iter().any(sure)
        }),
    }
}

/// What went wrong with many signals, s, over both turns.
#[derive(Debug, Default, Clone, Copy)]
struct Many {
    /// More open channels than stations that are heard: the sum over the time, so two too many for a second are 2.
    extra: f64,
    /// A station twice in the queue, or on two cards of open channels.
    twice: f64,
    /// A callsign at the trace of a station that is not its own one, for each station.
    label: f64,
    /// The queue names a station that is not on the band.
    queue: f64,
    /// A card has a word that its station does not send.
    card: f64,
    /// SP5QTH, that was not heard during the turn, stands without its callsign.
    unnamed: f64,
    /// A card says `?` for the station whose own callsign is at its trace, without doubt.
    nameless: f64,
    /// A card names another run station than the one at its tone.
    misnamed: f64,
    /// Seconds with a wrong callsign without a `?` at a trace, and with the right one (summed over the traces).
    sure: f64,
    right: f64,
}

/// After the turns of scene A.
fn many(r: &Run, parts: std::ops::Range<usize>) -> Many {
    let after = [
        (THERE_S + SETTLED_S, 34.0 - EARLY_S, 360.0),
        (BACK_S + SETTLED_S, 60.0, 0.0),
    ];
    many_in(r, &after[parts])
}

/// The same in the stretches `after`: from, to and the dial, Hz.
fn many_in(r: &Run, after: &[(f64, f64, f64)]) -> Many {
    let mut m = Many::default();
    for &(from_s, to_s, dial) in after {
        let tone = |p: &Plan| p.hz - dial;
        let at = |hz: f64| CONTEST.iter().find(|p| (tone(p) - hz).abs() <= 20.0);
        let heard = CONTEST.iter().filter(|p| tone(p) >= 200.0).count();
        for f in r.frames.iter().filter(|f| (from_s..to_s).contains(&f.t)) {
            m.extra += f.open.len().saturating_sub(heard) as f64 * BLOCK_S;
            let calls: Vec<&str> = f.queue.iter().map(|c| bare(c)).collect();
            let near = |a: &str, b: &str| a.get(..4) == b.get(..4);
            let twins = |i: usize| calls[..i].iter().any(|c| near(c, calls[i]));
            let own_card = |c: &(f64, Option<f64>, Card), p: &Plan| {
                c.1.is_none() && (c.0 - tone(p)).abs() <= 20.0
            };
            let two = (1..calls.len()).any(twins)
                || CONTEST
                    .iter()
                    .any(|p| f.cards.iter().filter(|c| own_card(c, p)).count() > 1);
            m.twice += f64::from(u8::from(two)) * BLOCK_S;
            for c in &f.open {
                let own = at(c.hz).map(Plan::call);
                let wrong = c.label.as_deref().is_some_and(|l| Some(bare(l)) != own);
                m.label += f64::from(u8::from(wrong)) * BLOCK_S;
                let doubt = c.label.as_deref().is_none_or(|l| l.ends_with('?'));
                m.sure += f64::from(u8::from(wrong && !doubt)) * BLOCK_S;
                m.right += f64::from(u8::from(c.label.is_some() && !wrong)) * BLOCK_S;
            }
            let known = |c: &&str| CONTEST.iter().any(|p| p.call() == *c);
            m.queue += f64::from(u8::from(!calls.iter().all(known))) * BLOCK_S;
            let odd = |c: &&(f64, Option<f64>, Card)| {
                let own = at(c.0);
                c.1.is_none()
                    && c.2
                        .iter()
                        .any(|w| w != "?" && own.is_none_or(|p| !p.sends(w)))
            };
            m.card += f.cards.iter().filter(odd).count() as f64 * BLOCK_S;
            for (c, [run, caller]) in f.cards.iter().zip(&f.whos) {
                if c.1.is_some() {
                    continue;
                }
                let at_tone = f.open.iter().filter(|o| (o.hz - c.0).abs() <= 1.0);
                let mut labels = at_tone.filter_map(|o| o.label.as_deref());
                let own = at(c.0).map(Plan::call);
                let known =
                    |l: &str| own == Some(bare(l)) && caller.as_deref() != own && !l.ends_with('?');
                let no_name = run.as_deref() == Some("?") && labels.any(known);
                m.nameless += f64::from(u8::from(no_name)) * BLOCK_S;
                let name = run.as_deref().filter(|r| !r.contains('?'));
                let wrong = name.is_some_and(|r| Some(r) != at(c.0).map(Plan::call));
                m.misnamed += f64::from(u8::from(wrong)) * BLOCK_S;
            }
            let first = &CONTEST[0];
            let silent = |c: &Shown| (c.hz - tone(first)).abs() <= 20.0 && c.label.is_none();
            m.unnamed += f64::from(u8::from(f.open.iter().any(silent))) * BLOCK_S;
        }
    }
    m
}

/// The words finished in the text in `[from_s, to_s)` and how many of them stood beside the trace.
fn beside(r: &Run, from_s: f64, to_s: f64) -> (usize, usize) {
    let text = r
        .text
        .iter()
        .filter(|w| (from_s..to_s).contains(&w.0) && w.1.len() > 1);
    let text: Vec<&(f64, String)> = text.collect();
    let shown = text.iter().filter(|w| {
        r.words
            .iter()
            .any(|x| x.1 == w.1 && (x.0 - w.0).abs() < 3.0)
    });
    (shown.count(), text.len())
}

/// The dial of scene A turned and left there.
fn turned_away(t: f64) -> f64 {
    there_and_back(360.0, (18.0, 19.8), (90.0, 91.0))(t)
}

/// The one trace of scene B, with the dial moved by 60 Hz and back.
fn tuned(t: f64) -> f64 {
    there_and_back(-60.0, (12.0, 13.0), (28.0, 30.0))(t)
}

/// `Jeden`, remarks 1, 3 and 5 of the entry: after a turn nothing of the station before is on the card, and the callsign comes back with its station.
#[test]
fn one_signal_keeps_nothing_of_the_station_before_and_knows_the_one_that_comes_back() {
    for from_s in [0.0, 1.7, 3.5] {
        let c = cases(false, from_s);
        let rows = each(&c, |c| one(&run(CONTEST, 62.0, &scene_a(), c)));
        for (c, r) in c.iter().zip(&rows) {
            println!("from {from_s} {c:?}: {r:?}");
            let ok = r.before[0].max(r.before[1]).max(r.label).max(r.nameless) < BLOCK_S / 2.0;
            assert!(ok, "from {from_s}, {c:?}: {r:?}");
        }
        assert!(rows.iter().all(|r| r.had), "from {from_s}");
    }
}

/// `Wiele`, remarks 2, 5 and 6: one station is one channel, one card and one row of the queue, by its own callsign.
#[test]
fn many_signals_are_one_channel_each_with_their_own_callsigns_after_a_fast_turn() {
    let c = cases(true, 0.0);
    let rows = each(&c, |c| many(&run(CONTEST, 62.0, &scene_a(), c), 0..2));
    for (c, m) in c.iter().zip(&rows) {
        println!("{c:?}: {m:.1?}");
        let none = [m.twice, m.queue, m.nameless, m.misnamed];
        let none = none.iter().all(|x| *x < BLOCK_S / 2.0);
        let few = m.extra <= 5.0 && m.label <= 3.0 && m.card <= 3.0 && m.unnamed <= 1.0;
        assert!(none && few, "{c:?}: {m:.1?}");
    }
}

/// The same tones without a turn: the numbers of the test above count only what a turn does.
#[test]
fn a_still_band_has_none_of_that() {
    let c = Case {
        many: true,
        lag_s: 0.0,
        phase_s: 0.0,
        from_s: 0.0,
        linked: true,
    };
    for (dial, part) in [(360.0, 0..1), (0.0, 1..2)] {
        let m = many(&run(CONTEST, 62.0, &|_| dial, &c), part);
        let all = [m.extra, m.twice, m.label, m.queue, m.card, m.unnamed];
        assert!(all.iter().all(|x| *x < BLOCK_S / 2.0), "{dial}: {m:.1?}");
    }
}

/// Remark 4: the words go on beside the trace after a turn, with a radio that tells of it and, but for two, without one.
#[test]
fn the_words_go_on_beside_the_trace_after_a_turn() {
    let mut c = cases(false, 0.0);
    c.push(Case {
        linked: false,
        ..c[0]
    });
    let rows = each(&c, |c| {
        let a = beside(&run(CONTEST, 42.0, &turned_away, c), 21.0, 40.0);
        let b = beside(&run(RAGCHEW, 60.0, &tuned, c), 31.0, 58.0);
        (a, b)
    });
    for (c, (a, b)) in c.iter().zip(&rows) {
        println!("{c:?}: {a:?} {b:?}");
        let missing = if c.linked { 1 } else { 2 };
        for (shown, of) in [a, b] {
            assert!(*of >= 6 && shown + missing >= *of, "{c:?}: {shown} of {of}");
        }
    }
}

/// The words with the colour of a callsign: those of which a part was heard while the dial turned, in the text and beside the traces, and those of the
/// text that no reading of the turn can reach.
fn coloured(r: &Run) -> [Vec<String>; 3] {
    let near = |from: f64, to: f64, before: f64, after: f64| {
        let turns = [(18.0, THERE_S), (34.0, BACK_S)];
        turns
            .iter()
            .any(|s| from < s.1 + after && to > s.0 - before)
    };
    let words = |keep: &dyn Fn(f64, f64) -> bool| -> Vec<String> {
        let words = r.calls.iter().filter(|(k, w)| keep(k.1 as f64 / 1e6, w.0));
        words.map(|(_, w)| w.1.clone()).collect()
    };
    let beside = r.trace_calls.iter().filter(|w| near(w.0, w.0, 0.0, 0.0));
    let beside: BTreeSet<String> = beside.map(|w| w.1.clone()).collect();
    [
        words(&|a, b| near(a, b, 0.0, 0.0)),
        beside.into_iter().collect(),
        words(&|a, b| !near(a, b, 2.3, 2.9)),
    ]
}

/// The decision of 2026-12-24: a word of a fast turn looks like any other, not like a callsign.
#[test]
fn a_word_of_a_fast_turn_has_not_the_colour_of_a_callsign() {
    let c = cases(true, 0.0);
    let rows = each(&c, |c| {
        let r = run(CONTEST, 62.0, &scene_a(), c);
        let [text, trace, other] = coloured(&r);
        (text.join(" "), trace.join(" "), other.len())
    });
    for (c, (text, trace, other)) in c.iter().zip(&rows) {
        println!("{c:?}: text [{text}] trace [{trace}] other {other}");
    }
    for (c, (text, trace, other)) in c.iter().zip(&rows) {
        assert!(text.is_empty() && trace.is_empty(), "{c:?}");
        // (33 before T67.69: with a `TF6QTH` that nobody sent, the end of a `TEST` and `F6QTH`)
        assert_eq!(*other, 32, "{c:?}: the callsigns away from the turns");
    }
}

/// The band heard from the middle of a transmission, without a turn: the cards of `Wiele` name the station that is at their trace.
#[test]
fn the_cards_of_many_signals_have_the_callsigns_of_their_labels() {
    let c: Vec<Case> = (0..12)
        .map(|k| Case {
            many: true,
            lag_s: 0.0,
            phase_s: 0.0,
            from_s: 0.9 * f64::from(k),
            linked: true,
        })
        .collect();
    let dials = [0.0, 360.0];
    let rows = each(&c, |c| {
        dials.map(|d| many_in(&run(CONTEST, 62.0, &|_| d, c), &[(12.0, 60.0, d)]))
    });
    for (c, m) in c.iter().zip(&rows) {
        let of = m.map(|m| [m.nameless, m.misnamed, m.label]);
        println!("from {:.1}: {of:.1?}", c.from_s);
        assert!(
            m.iter().all(|m| m.nameless < BLOCK_S / 2.0),
            "{c:?}: {of:.1?}"
        );
        // heard from 7.2 s on, the first word is a `TEST` and the next one the callsign that is called: the report after it says so
        let first_test = if (c.from_s - 7.2).abs() < 0.01 {
            2.0
        } else {
            0.0
        };
        let more = [m[0].misnamed - first_test, m[1].misnamed];
        assert!(more.iter().all(|x| *x < BLOCK_S), "{c:?}: {of:.1?}");
    }
}

#[test]
fn a_start_inside_a_transmission_names_no_wrong_station_for_sure() {
    let c: Vec<Case> = (0..24)
        .map(|k| Case {
            many: true,
            lag_s: 0.0,
            phase_s: 0.0,
            from_s: 0.45 * f64::from(k),
            linked: true,
        })
        .collect();
    let rows = each(&c, |c| {
        many_in(&run(CONTEST, 62.0, &|_| 0.0, c), &[(0.0, 60.0, 0.0)])
    });
    for (c, m) in c.iter().zip(&rows) {
        println!(
            "from {:.2}: sure {:.1} wrong {:.1} right {:.1} queue {:.1}",
            c.from_s, m.sure, m.label, m.right, m.queue
        );
        let sure = if (c.from_s - 7.2).abs() < 0.01 {
            2.0
        } else {
            BLOCK_S / 2.0
        };
        assert!(m.sure <= sure && m.queue < BLOCK_S, "{c:?}: {m:.1?}");
    } // before the rule 168.5 s; what is left are callsigns cut to a form that a callsign can have (`H2QTH?`)
    let wrong: f64 = rows.iter().map(|m| m.label).sum();
    assert!(wrong <= 101.0, "{wrong:.1}");
}
