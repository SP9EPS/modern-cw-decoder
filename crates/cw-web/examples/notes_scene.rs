//! T67.44: whose data stand in the notes of the QSO. Contacts of two stations (and a third that calls in) are sent by the simulator, read
//! through the page's `Session` or written as text with times and reading errors, and every value of the notes is judged by who sent it.
//!
//!   notes_scene text <first scene> <scenes> <seed> [show]
//!   notes_scene sound <model dir> <first scene> <scenes> <seed> <out.jsonl> [threads]
//!   notes_scene replay <file.jsonl> [show]
//!
//! `docs/results/t6744-notatki.md` has the thresholds and the results.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::morse::{dit_seconds, pattern};
use cw_core::rng::{mix, Rng};
use cw_core::token::{encode, encode_lossy, token_str, SPACE};
use cw_lang::qsonotes::{NoteField, NotesView, QsoNotes};
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station as Sender};
use cw_sim::textgen::gen_callsign;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const RATE: f64 = 8000.0;
const FIELDS: [NoteField; 6] = [
    NoteField::Name,
    NoteField::Qth,
    NoteField::RstForMe,
    NoteField::Rig,
    NoteField::Ant,
    NoteField::Pwr,
];
const PAUSES: [f64; 7] = [0.5, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0];
const TONES: [f64; 6] = [0.0, 10.0, 30.0, 60.0, 120.0, 200.0];
/// How the stations sign.
const STYLES: [&str; 6] = ["both", "begin", "end", "bk", "faded", "any"];
/// What else is in the scene.
const KINDS: [&str; 7] = [
    "two",
    "mine",
    "mine-set",
    "one-heard",
    "third",
    "click",
    "many",
];

/// The values of the stations of a scene, none of them given to two.
const POOLS: [[&str; 8]; 6] = [
    [
        "TOM", "JAN", "HANS", "PIERRE", "OLEG", "MARIO", "STEVE", "BJORN",
    ],
    [
        "LONDON", "KRAKOW", "BERLIN", "PARIS", "NEW YORK", "MILANO", "DOVER", "OSLO",
    ],
    ["579", "599", "559", "449", "339", "589", "5NN", "569"],
    [
        "K3", "IC7300", "FT817", "TS590", "HOMEBREW", "FLEX", "QMX", "KENWOOD",
    ],
    [
        "DIPOLE", "3EL YAGI", "VERTICAL", "LOOP", "G5RV", "WINDOM", "LONGWIRE", "HEXBEAM",
    ],
    ["100W", "5W", "50W", "10W", "400W", "80W", "25W", "1KW"],
];

#[derive(Clone, Serialize, Deserialize)]
struct Who {
    call: String,
    values: Vec<String>,
    wpm: f64,
    tone: f64,
    hand: bool,
}

/// One transmission.
#[derive(Clone, Serialize, Deserialize)]
struct Turn {
    who: usize,
    pause_s: f64,
    text: String,
    /// The fields (of [`FIELDS`]) that are in the text.
    said: Vec<usize>,
    heard: bool,
    /// The contact it belongs to: with "many" two go on at the same time, with "click" the second is heard after the first.
    contact: usize,
    /// When it was sent (filled in by the sound or by the text).
    #[serde(default)]
    span: (f64, f64),
}

#[derive(Clone, Serialize, Deserialize)]
struct Scene {
    id: u32,
    kind: String,
    style: String,
    my_call: Option<String>,
    who: Vec<Who>,
    turns: Vec<Turn>,
    snr_db: f64,
    errors: f64,
}

fn data(w: &Who, fields: &[usize], rng: &mut Rng) -> String {
    let mut out = String::new();
    for &f in fields {
        let v = &w.values[f];
        let twice = rng.bool(0.4);
        let key = match f {
            0 => *rng.pick(&["NAME", "NAME IS", "OP", "NAME HR IS"]),
            1 => *rng.pick(&["QTH", "QTH IS", "QTH HR"]),
            2 => *rng.pick(&["UR RST", "RST", "UR RST IS", "UR"]),
            3 => *rng.pick(&["RIG", "RIG IS", "RIG HR IS"]),
            4 => *rng.pick(&["ANT", "ANT IS", "ANT HR IS"]),
            _ => *rng.pick(&["PWR", "PWR IS", "PWR ABT"]),
        };
        out.push_str(&format!("{key} {v} "));
        if twice {
            out.push_str(&format!("{v} "));
        }
        if rng.bool(0.3) {
            out.push_str(rng.pick(&["= ", "ES "]));
        }
    }
    out
}

/// The overs of a contact of `a` and `b`; `third` calls in after the fourth.
#[allow(clippy::too_many_arguments)]
fn contact(
    who: &[Who],
    (a, b): (usize, usize),
    third: Option<usize>,
    style: &str,
    b_heard: bool,
    contact: usize,
    rng: &mut Rng,
) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let call = |i: usize| who[i].call.as_str();
    let pause = |rng: &mut Rng| *rng.pick(&PAUSES);
    let mut add = |who: usize, text: String, said: Vec<usize>, pause_s: f64| {
        turns.push(Turn {
            who,
            pause_s,
            text,
            said,
            heard: who != b || b_heard,
            contact,
            span: (0.0, 0.0),
        });
    };
    let p = pause(rng);
    add(a, format!("CQ CQ DE {0} {0} K", call(a)), vec![], p);
    let p = pause(rng);
    if rng.bool(0.5) {
        add(b, format!("{} DE {1} {1} K", call(a), call(b)), vec![], p);
    } else {
        add(b, format!("DE {0} {0} K", call(b)), vec![], p);
    }
    let sets: [&[usize]; 6] = [&[2, 0, 1], &[2, 0, 1], &[3, 5, 4], &[3, 4, 5], &[], &[]];
    for (k, set) in sets.into_iter().enumerate() {
        let (me, to) = if k % 2 == 0 { (a, b) } else { (b, a) };
        if let Some(c) = third.filter(|_| k == 3) {
            // a third station breaks in, the station that called CQ answers it
            let p = pause(rng);
            add(
                c,
                format!("BK DE {0} {1}K", call(c), data(&who[c], &[0, 1], rng)),
                vec![0, 1],
                p,
            );
            let p = pause(rng);
            add(
                a,
                format!(
                    "{} DE {} GM {}K",
                    call(c),
                    call(a),
                    data(&who[a], &[0], rng)
                ),
                vec![0],
                p,
            );
        }
        let one = match style {
            "any" => *rng.pick(&STYLES[..5]),
            // the first two overs are signed before the stations go on without callsigns
            "bk" if k < 2 && rng.bool(0.6) => "both",
            s => s,
        };
        let sign = format!("{} DE {}", call(to), call(me));
        let hello = *rng.pick(&["", "R R ", "GM OM TNX FER CALL ", "OK FB OM ", "R TNX "]);
        let body = if set.is_empty() {
            "TNX FER NICE QSO 73 ".to_string()
        } else {
            data(&who[me], set, rng)
        };
        let end = *rng.pick(&["", "HW? ", "BTU "]);
        let k_word = *rng.pick(&["K", "KN", "K"]);
        let text = match one {
            "both" => format!("{sign} {hello}{body}{end}{sign} {k_word}"),
            "begin" => format!("{sign} {hello}{body}{end}{}", rng.pick(&["K", "KN", "BK"])),
            "end" => format!("{hello}{body}{end}{sign} {k_word}"),
            "bk" => format!("BK {hello}{body}{end}BK"),
            _ => {
                let begins = if rng.bool(0.5) {
                    format!("{sign} ")
                } else {
                    String::new()
                };
                let ends = ["", " D", " DE"][rng.int_range(0, 2) as usize];
                let to = if ends.is_empty() { "" } else { call(to) };
                format!("{begins}{hello}{body}{end}{to}{ends}")
            }
        };
        let p = pause(rng);
        add(me, text.trim().to_string(), set.to_vec(), p);
    }
    turns
}

fn scene(id: u32, seed: u64) -> Scene {
    let mut rng = Rng::from_seed(mix(seed ^ u64::from(id) << 16)).fork(44);
    let style = STYLES[(id % 6) as usize];
    let kind = KINDS[(id / 6 % 7) as usize];
    let orders: Vec<Vec<usize>> = (0..6)
        .map(|_| {
            let mut left: Vec<usize> = (0..8).collect();
            (0..5)
                .map(|_| left.remove(rng.int_range(0, left.len() as i64 - 1) as usize))
                .collect()
        })
        .collect();
    let base = rng.range(500.0, 700.0);
    let mut who: Vec<Who> = Vec::new();
    for i in 0..5 {
        let tone = match i {
            0 => base,
            1 | 2 => base + *rng.pick(&TONES) * if rng.bool(0.5) { 1.0 } else { -1.0 },
            _ => base + 500.0 + 60.0 * f64::from(i as u32 - 3),
        };
        let mut call = gen_callsign(&mut rng);
        while who.iter().any(|w| distance(&w.call, &call) < 3) {
            call = gen_callsign(&mut rng);
        }
        who.push(Who {
            call,
            values: (0..6).map(|f| POOLS[f][orders[f][i]].to_string()).collect(),
            wpm: *rng.pick(&[14.0, 18.0, 22.0, 26.0]),
            tone,
            hand: rng.bool(0.4),
        });
    }
    let heard = kind != "one-heard";
    let third = (kind == "third").then_some(2);
    let mut turns = contact(&who, (0, 1), third, style, heard, 0, &mut rng);
    if matches!(kind, "click" | "many") {
        let mut other = contact(&who, (3, 4), None, style, true, 1, &mut rng);
        if kind == "click" {
            // another contact is heard from the middle of one of its overs
            let from = rng.int_range(2, 4) as usize;
            other.drain(..from);
            let words: Vec<String> = other[0].text.split(' ').map(String::from).collect();
            let cut = rng.int_range(1, 4) as usize;
            other[0].text = words[cut.min(words.len() - 2)..].join(" ");
            other[0].pause_s = 0.6;
            let text = format!(" {} ", other[0].text);
            let values = who[other[0].who].values.clone();
            let keys = [" NAME", " QTH", " RST", " RIG", " ANT", " PWR"];
            other[0]
                .said
                .retain(|f| text.contains(keys[*f]) && text.contains(&format!(" {} ", values[*f])));
            let keep = rng.int_range(4, 6) as usize;
            turns.truncate(keep);
            // the click falls into the middle of an over
            let last = turns.last_mut().unwrap();
            let words: Vec<String> = last.text.split(' ').map(String::from).collect();
            let half = (words.len() / 2).max(3).min(words.len());
            last.text = words[..half].join(" ");
            let text = format!(" {} ", last.text);
            let values = who[last.who].values.clone();
            last.said
                .retain(|f| text.contains(&format!(" {} ", values[*f])));
        }
        turns.extend(other);
    }
    let b = who[1].call.clone();
    Scene {
        id,
        kind: kind.into(),
        style: style.into(),
        my_call: (kind == "mine-set").then_some(b),
        who,
        turns,
        snr_db: *rng.pick(&[12.0, 3.0, -3.0, -6.0]),
        errors: *rng.pick(&[0.0, 0.0, 0.03, 0.08]),
    }
}

/// The least number of letters to change.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = last + usize::from(x != y);
            last = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(last + 1);
        }
    }
    row[b.len()]
}

// ---------------------------------------------------------------------------------------------- the score

#[derive(Clone, Copy, Default, Debug)]
struct Sum {
    right: usize,
    mixed: usize,
    wrong: usize,
    missing: usize,
}

impl Sum {
    fn add(&mut self, o: Sum) {
        self.right += o.right;
        self.mixed += o.mixed;
        self.wrong += o.wrong;
        self.missing += o.missing;
    }
}

/// The station whose value this is (one letter in five may be misread).
fn whose(s: &Scene, field: usize, value: &str) -> Option<(usize, bool)> {
    if let Some(i) = s.who.iter().position(|w| w.values[field] == value) {
        return Some((i, true));
    }
    let near = |w: &Who| distance(&w.values[field], value);
    let i = (0..s.who.len()).min_by_key(|i| near(&s.who[*i]))?;
    (near(&s.who[i]) * 3 <= value.len()).then_some((i, false))
}

/// The station of a card: by its callsign, else by the value that was noted first.
fn station_of(s: &Scene, v: &NotesView) -> Option<usize> {
    let call = v.text(NoteField::TheirCall);
    if !call.is_empty() {
        let near = (0..s.who.len()).min_by_key(|i| distance(&s.who[*i].call, call))?;
        if distance(&s.who[near].call, call) <= 2 {
            return Some(near);
        }
    }
    let mut t: Vec<(f64, usize)> = Vec::new();
    for (k, f) in FIELDS.into_iter().enumerate() {
        let of = v.get(f).and_then(|x| whose(s, k, &x.value));
        t.extend(v.get(f).zip(of).map(|(x, o)| (x.t, o.0)));
    }
    t.sort_by(|a, b| a.0.total_cmp(&b.0));
    t.first().map(|x| x.1)
}

/// What stands in one card: right, mixed and wrong values by field.
fn judge(s: &Scene, v: &NotesView) -> (Option<usize>, [Option<u8>; 6]) {
    let who = station_of(s, v);
    let mine = |i: usize| s.my_call.as_deref() == Some(s.who[i].call.as_str());
    let mut out = [None; 6];
    for (k, f) in FIELDS.into_iter().enumerate() {
        let Some(x) = v.get(f) else { continue };
        out[k] = Some(match whose(s, k, &x.value) {
            Some((i, _)) if Some(i) != who || mine(i) => 1,
            Some((_, true)) => 0,
            _ => 2,
        });
    }
    (who, out)
}

/// The view after an over: only what stands in it, and what its station has said.
fn score_view(s: &Scene, v: &NotesView, t: f64) -> [Sum; 6] {
    let mut out = [Sum::default(); 6];
    let (who, fields) = judge(s, v);
    let said = |k: usize| {
        s.turns
            .iter()
            .any(|o| o.heard && Some(o.who) == who && o.span.1 <= t && o.said.contains(&k))
    };
    for k in 0..6 {
        match fields[k] {
            Some(0) => out[k].right = 1,
            Some(1) => out[k].mixed = 1,
            Some(_) => out[k].wrong = 1,
            None => out[k].missing = usize::from(said(k)),
        }
    }
    out
}

/// The end of the scene: the card and the finished ones. A right value of a station counts once.
fn score_end(s: &Scene, n: &QsoNotes, show: bool) -> [Sum; 6] {
    let mut out = [Sum::default(); 6];
    let mut right = [[false; 6]; 5];
    let mut cards = n.history().to_vec();
    cards.push(n.view());
    for v in &cards {
        let (who, fields) = judge(s, v);
        for k in 0..6 {
            match (fields[k], who) {
                (Some(0), Some(i)) => right[i][k] = true,
                (Some(1), _) => out[k].mixed += 1,
                (Some(_), _) => {
                    out[k].wrong += 1;
                    if show {
                        println!("   wrong {}: {}", s.errors, v.text(FIELDS[k]));
                    }
                }
                _ => {}
            }
        }
    }
    for (i, w) in s.who.iter().enumerate() {
        if s.my_call.as_deref() == Some(w.call.as_str()) {
            continue;
        }
        for k in 0..6 {
            let said = (s.turns.iter()).any(|o| o.heard && o.who == i && o.said.contains(&k));
            out[k].right += usize::from(right[i][k]);
            out[k].missing += usize::from(said && !right[i][k]);
        }
    }
    out
}

/// What the notes are given, in the order of the program.
#[derive(Clone, Serialize, Deserialize)]
enum Op {
    Char(u32, u8, f64, f32),
    Silence(u32, Option<f64>),
    Tick(f64),
    End(u32),
}

#[derive(Default)]
struct Report {
    /// By a name of the group: the views after the overs, the end of the scenes.
    groups: BTreeMap<String, (usize, Sum, Sum)>,
    fields: [(Sum, Sum); 6],
}

fn run(s: &Scene, ops: &[Op], show: bool, report: &mut Report) -> QsoNotes {
    let mut n = QsoNotes::new(s.my_call.clone());
    let mut looks: Vec<f64> = s.turns.iter().map(|t| t.span.1 + 2.5).collect();
    // before the next over begins
    for t in &s.turns {
        for l in &mut looks {
            if t.span.0 > *l - 2.5 && t.span.0 < *l {
                *l = t.span.0;
            }
        }
    }
    looks.sort_by(f64::total_cmp);
    let mut looks = looks.into_iter().peekable();
    let (mut seen, mut text) = ([Sum::default(); 6], BTreeMap::<u32, String>::new());
    let mut look = |n: &QsoNotes, t: f64, text: &mut BTreeMap<u32, String>| {
        let v = n.view();
        let one = score_view(s, &v, t);
        for (a, b) in seen.iter_mut().zip(one) {
            a.add(b);
        }
        if show {
            for (c, t) in std::mem::take(text) {
                println!("    {c}: {t}");
            }
            let (who, f) = judge(s, &v);
            let bad = f.contains(&Some(1));
            println!(
                "  {t:6.1} {} {who:?} {} [{}]",
                if bad { "MIX" } else { "   " },
                v.line(""),
                [NoteField::Rig, NoteField::Ant, NoteField::Pwr]
                    .map(|f| v.text(f).to_string())
                    .join(", ")
            );
        }
    };
    for op in ops {
        match *op {
            Op::Char(c, token, t, conf) => {
                n.push(c, &DecodedChar::new(token, t, conf));
                text.entry(c)
                    .or_default()
                    .push_str(token_str(token).unwrap_or("?"));
            }
            Op::Silence(c, x) => n.set_key_silence(c, x),
            Op::Tick(t) => {
                while let Some(l) = looks.next_if(|l| *l <= t) {
                    look(&n, l, &mut text);
                }
                n.tick(t);
            }
            Op::End(c) => n.end_channel(c),
        }
    }
    for l in looks {
        look(&n, l, &mut text);
    }
    let end = score_end(s, &n, show);
    if show {
        println!(
            "scene {} {} {} my {:?} snr {} errors {}: end {:?}",
            s.id,
            s.kind,
            s.style,
            s.my_call,
            s.snr_db,
            s.errors,
            end.iter().fold(Sum::default(), |mut a, b| {
                a.add(*b);
                a
            })
        );
        for h in n.history() {
            println!("   history {}", h.line(""));
        }
        for t in &s.turns {
            println!("   sent {} {:.1}: {}", t.who, t.span.0, t.text);
        }
    }
    let quality = if s.errors > 0.0 { "errors" } else { "clean" };
    let names = [
        "all".to_string(),
        format!("kind {}", s.kind),
        format!("style {}", s.style),
        format!("text {quality}"),
    ];
    for name in names {
        let g = report.groups.entry(name).or_default();
        g.0 += 1;
        for k in 0..6 {
            g.1.add(seen[k]);
            g.2.add(end[k]);
        }
    }
    for k in 0..6 {
        report.fields[k].0.add(seen[k]);
        report.fields[k].1.add(end[k]);
    }
    n
}

fn print(r: &Report) {
    println!("right mixed wrong missing | the card after each over | all cards at the end");
    let f = |s: &Sum| format!("{:6}{:6}{:6}{:6}", s.right, s.mixed, s.wrong, s.missing);
    for (name, (scenes, a, b)) in &r.groups {
        println!("{name:16}{scenes:6} |{} |{}", f(a), f(b));
    }
    for (k, (a, b)) in r.fields.iter().enumerate() {
        println!("{:22?} |{} |{}", FIELDS[k], f(a), f(b));
    }
}

// ---------------------------------------------------------------------------------------------- the text with times

/// Sends the overs as text: the times of the letters, some of them read wrongly. The end of the over of a faded one is in its text.
fn as_text(s: &mut Scene, seed: u64) -> Vec<Op> {
    let mut rng = Rng::from_seed(mix(seed ^ u64::from(s.id) << 20)).fork(45);
    let letters: Vec<u8> = encode("ETIANMSURWDKGOHVFLPJBXCYZQ0123456789").unwrap();
    let mut chars: Vec<(f64, u32, u8, f32)> = Vec::new();
    let mut now = [0.0, 0.0];
    let mut closes: Vec<(f64, u32)> = Vec::new();
    let many = s.kind == "many";
    let base = s.who[0].tone;
    for i in 0..s.turns.len() {
        let t = s.turns[i].clone();
        let w = &s.who[t.who];
        if s.kind == "click" && t.contact == 1 && now[1] == 0.0 {
            now[1] = now[0];
            closes.push((now[0] + 0.3, 0));
        }
        // with many signals every tone has its channel, with one the tone is followed
        let channel = match (many, t.contact) {
            (_, 1) if !many => 1,
            (true, _) if t.contact == 1 || (w.tone - base).abs() >= 50.0 => t.who as u32,
            _ => 0,
        };
        let dit = dit_seconds(w.wpm);
        let clock = &mut now[t.contact];
        *clock += t.pause_s;
        let begin = *clock;
        for (k, word) in t.text.split(' ').enumerate() {
            if k > 0 {
                *clock += 4.0 * dit;
                if t.heard && !rng.bool(s.errors / 2.0) {
                    chars.push((*clock - 2.0 * dit, channel, SPACE, 0.9));
                }
            }
            for token in encode_lossy(word) {
                let p = pattern(token).unwrap_or(".");
                let units: usize = p
                    .chars()
                    .map(|e| if e == '-' { 4 } else { 2 })
                    .sum::<usize>()
                    - 1;
                *clock += units as f64 * dit * rng.range(0.9, 1.1);
                if t.heard {
                    if rng.bool(s.errors) {
                        match rng.int_range(0, 2) {
                            0 => {}
                            1 => chars.push((*clock, channel, *rng.pick(&letters), 0.5)),
                            _ => {
                                chars.push((*clock - dit, channel, *rng.pick(&letters), 0.5));
                                chars.push((*clock, channel, token, 0.6));
                            }
                        }
                    } else {
                        chars.push((*clock, channel, token, 0.95));
                    }
                }
                *clock += 3.0 * dit;
            }
        }
        *clock -= 3.0 * dit;
        if t.heard {
            chars.push((*clock + 0.4, channel, SPACE, 0.9));
        }
        s.turns[i].span = (begin, *clock);
    }
    chars.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ops = Vec::new();
    let (mut tick, mut closes) = (0.5, closes.into_iter().peekable());
    for (t, c, token, conf) in &chars {
        while tick <= *t {
            if let Some((_, c)) = closes.next_if(|x| x.0 <= tick) {
                ops.push(Op::End(c));
            }
            ops.push(Op::Tick(tick));
            tick += 0.5;
        }
        ops.push(Op::Char(*c, *token, *t, *conf));
    }
    for _ in 0..12 {
        ops.push(Op::Tick(tick));
        tick += 0.5;
    }
    let mut open: Vec<u32> = chars.iter().map(|c| c.1).collect();
    open.sort_unstable();
    open.dedup();
    ops.extend(open.into_iter().map(Op::End));
    ops
}

fn text(a: &[String]) {
    let (first, scenes): (u32, u32) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let seed: u64 = a[2].parse().unwrap();
    let show = a.get(3).is_some_and(|x| x == "show");
    let mut report = Report::default();
    for id in first..first + scenes {
        let mut s = scene(id, seed);
        let ops = as_text(&mut s, seed);
        run(&s, &ops, show, &mut report);
    }
    print(&report);
}

// ---------------------------------------------------------------------------------------------- the sound through the program

/// The sound of one contact.
fn sound(s: &mut Scene, contact: usize, from_s: f64, seed: u64) -> Vec<f32> {
    let mut audio: Vec<f32> = Vec::new();
    let mut rng = Rng::from_seed(mix(seed ^ u64::from(s.id) << 24)).fork(46);
    let fists: Vec<Fist> = (s.who.iter())
        .map(|w| {
            let kinds = [FistKind::Paddle, FistKind::Bug, FistKind::Straight];
            if w.hand {
                cw_sim::dist::sample_fist(*rng.pick(&kinds), w.wpm, &mut rng)
            } else {
                Fist::machine(w.wpm)
            }
        })
        .collect();
    for (k, t) in s.turns.iter_mut().enumerate() {
        if t.contact != contact {
            continue;
        }
        let w = &s.who[t.who];
        let sc = Scenario {
            seed: mix(seed ^ u64::from(s.id) << 8 ^ (k as u64 + 1)),
            lead_in_s: t.pause_s,
            lead_out_s: 0.0,
            min_content_s: 0.0,
            primary: Sender {
                text: t.text.clone(),
                fist: fists[t.who].clone(),
                tx: TxParams::clean(w.tone),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db: if t.heard { s.snr_db } else { -40.0 },
            qrm: Vec::new(),
            qrn: Vec::new(),
            carriers: Vec::new(),
            rx: RxParams {
                filter: None,
                agc: None,
                out_rms_dbfs: None,
            },
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        let (mut samples, labels) = render(&sc);
        let end = labels.marks.last().unwrap().t_off;
        samples.truncate(((end * RATE) as usize + 40).min(samples.len()));
        // the noise is the same in every over, whatever the strength of its station
        let quiet = ((t.pause_s - 0.1) * RATE).max(400.0) as usize;
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let level = 0.02 / rms(&samples[..quiet.min(samples.len())]).max(1e-9);
        let t0 = from_s + audio.len() as f64 / RATE;
        t.span = (t0 + t.pause_s, t0 + end);
        audio.extend(samples.iter().map(|x| x * level));
    }
    let last = audio.len();
    for i in 0..4 * RATE as usize {
        audio.push(audio[(i % 3000).min(last - 1)]);
    }
    audio
}

fn session(model: &Path, s: &Scene, many: bool) -> Session {
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        ..Default::default()
    };
    let mode = if many { "multi" } else { "single" };
    let config = json!({"mode": mode, "max_channels": 8, "sample_rate": 8000, "decoder": "neural", "workspace": "ragchew",
        "my_call": s.my_call.clone().unwrap_or_default()});
    Session::new(&parse_config(&config.to_string()).unwrap(), &assets).unwrap()
}

/// Reads the sound of a scene as the page does: what the notes are given, and the card of the notes at the end.
fn listen(model: &Path, s: &mut Scene, seed: u64) -> (Vec<Op>, Value) {
    let many = s.kind == "many";
    let mut audio = sound(s, 0, 0.0, seed);
    let mut click = None;
    if s.kind == "click" {
        let last = s.turns.iter().rfind(|t| t.contact == 0).unwrap();
        audio.truncate(((last.span.1 + 0.2) * RATE) as usize);
        click = Some(audio.len());
        let more = sound(s, 1, audio.len() as f64 / RATE, seed);
        audio.extend(more);
    } else if many {
        let more = sound(s, 1, 0.0, seed ^ 7);
        let n = audio.len().max(more.len());
        audio.resize(n, 0.0);
        for (a, b) in audio.iter_mut().zip(&more) {
            *a += b;
        }
    }
    let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    audio.iter_mut().for_each(|x| *x *= 0.5 / peak);
    let mut se = session(model, s, many);
    let (mut ops, mut tick, mut card) = (Vec::new(), 0.5, Value::Null);
    let take = |ops: &mut Vec<Op>, events: String| {
        let v: Value = serde_json::from_str(events.trim()).unwrap();
        for e in v.as_array().unwrap() {
            let channel = e["channel"].as_u64().unwrap_or(0) as u32;
            if e["type"] == "char" {
                let t = encode(e["text"].as_str().unwrap());
                let t = t.ok().and_then(|t| t.first().copied()).unwrap_or(SPACE);
                let conf = e["conf"].as_f64().unwrap() as f32;
                ops.push(Op::Char(channel, t, e["time_s"].as_f64().unwrap(), conf));
            } else if e["type"] == "closed" {
                ops.push(Op::End(channel));
            }
        }
    };
    let cards = |card: &mut Value, se: &mut Session| {
        if let Some(c) = se.take_cards() {
            let v: Value = serde_json::from_str(&c).unwrap();
            *card = v["notes"].clone();
        }
    };
    let mut done = 0;
    for b in audio.chunks(512) {
        if click.take_if(|at| *at <= done).is_some() {
            let freq = s.who[3].tone;
            let config = json!({"mode": "single", "decoder": "neural", "freq_hz": freq, "max_channels": 8, "sample_rate": 8000});
            take(&mut ops, se.set_mode(&config.to_string()).unwrap());
        }
        done += b.len();
        take(&mut ops, se.push_audio(b));
        let now = se.stream_time_s();
        if tick <= now {
            for c in se.channels() {
                ops.push(Op::Silence(c.channel, c.key_silence_s));
            }
        }
        while tick <= now {
            ops.push(Op::Tick(tick));
            tick += 0.5;
        }
        cards(&mut card, &mut se);
    }
    take(&mut ops, se.finish());
    cards(&mut card, &mut se);
    (ops, card)
}

fn sounds(a: &[String]) {
    let model = Path::new(&a[0]);
    let (first, scenes): (u32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let seed: u64 = a[3].parse().unwrap();
    let threads: usize = a.get(5).map_or(4, |x| x.parse().unwrap());
    let next = AtomicUsize::new(0);
    let out = Mutex::new(vec![String::new(); scenes as usize]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= scenes as usize {
                    break;
                }
                let mut s = scene(first + i as u32, seed);
                let (ops, card) = listen(model, &mut s, seed);
                s.errors = if s.snr_db < 0.0 { 1.0 } else { 0.0 };
                out.lock().unwrap()[i] = json!({"scene": s, "ops": ops, "card": card}).to_string();
            });
        }
    });
    let mut f = std::fs::File::create(&a[4]).unwrap();
    for l in out.into_inner().unwrap() {
        writeln!(f, "{l}").unwrap();
    }
}

fn replay(a: &[String]) {
    let show = a.get(1).is_some_and(|x| x == "show");
    let mut report = Report::default();
    let (mut same, mut all) = (0, 0);
    for l in std::fs::read_to_string(&a[0]).unwrap().lines() {
        let mut v: Value = serde_json::from_str(l).unwrap();
        let s: Scene = serde_json::from_value(v["scene"].take()).unwrap();
        let ops: Vec<Op> = serde_json::from_value(v["ops"].take()).unwrap();
        let n = run(&s, &ops, show, &mut report);
        // the card that the program showed at the end
        let view = n.view();
        let shown = v["card"]["fields"].as_array().unwrap();
        all += 1;
        let equal = NoteField::ALL
            .into_iter()
            .zip(shown)
            .all(|(f, x)| x["value"] == view.text(f));
        same += usize::from(equal);
    }
    print(&report);
    println!("the card at the end is the one that the program showed when the sound was read: {same} of {all}");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("text") => text(&a[1..]),
        Some("sound") => sounds(&a[1..]),
        Some("replay") => replay(&a[1..]),
        _ => panic!("notes_scene text|sound|replay"),
    }
}
