//! T67.38r: where the rows of the text begin at slow keying. Two stations of the simulator in turn, decoded by the page's `Session`; the letters
//! that the decoder wrote are aligned with the letters that were sent, and the beginnings of the rows are judged against the words and the overs.
//!
//!   slow_rows decode <model dir> <first clip> <clips> <seed> <out.jsonl> [threads] [classic]
//!   slow_rows score <file.jsonl>
//!
//! `docs/results/t6738r-wolne-wiersze.md` has the thresholds and the results.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::rng::{mix, Rng};
use cw_core::token::{encode, token_str, SPACE};
use cw_lang::over::{OverTracker, RowTracker};
use cw_lang::qsonotes::paragraph_sender;
use cw_lang::wf_letters::Stamp;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::ragchew_open::gen_open_text;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::textgen::gen_callsign;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const SPEEDS: [f64; 7] = [6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0];
/// The silences between two overs, seconds, from the last key-up to the first key-down.
const PAUSES: [f64; 4] = [2.0, 3.0, 5.0, 8.0];
const RATE: f64 = 8000.0;

/// One over of a scene: who sends, how, and the silence before it.
struct Over {
    text: String,
    fist: Fist,
    pause_s: f64,
}

fn fist(hand: bool, wpm: f64, rng: &mut Rng) -> Fist {
    if !hand {
        return Fist::machine(wpm);
    }
    let kinds = [FistKind::Paddle, FistKind::Bug, FistKind::Straight];
    sample_fist(*rng.pick(&kinds), wpm, rng)
}

/// Whole words of `text`, at most `most` characters.
fn short(text: &str, most: usize) -> String {
    let mut out = String::new();
    for w in text.split_whitespace() {
        if out.len() + w.len() >= most {
            break;
        }
        out.push_str(w);
        out.push(' ');
    }
    out.trim().to_string()
}

/// Three overs of two stations, the first of them a CQ. `second` = the speed of the second station.
fn scene(wpm: f64, second: f64, hand: bool, clip: u32, seed: u64) -> Vec<Over> {
    let mut text_rng = Rng::from_seed(mix(u64::from(clip) ^ 0x51_0E)).fork(1);
    let mut rng = Rng::from_seed(mix(seed ^ u64::from(clip) << 8 ^ wpm as u64)).fork(2);
    let mut say = || {
        let t = gen_open_text(40, 90, &mut text_rng, &|_| false).unwrap();
        short(&t.text, 45)
    };
    let (one, two) = (say(), say());
    let (a, b) = (gen_callsign(&mut rng), gen_callsign(&mut rng));
    let fists = [fist(hand, wpm, &mut rng), fist(hand, second, &mut rng)];
    let pause = |k: u32| PAUSES[((clip + k) % 4) as usize];
    let of = |text: String, who: usize, pause_s: f64| Over {
        text,
        fist: fists[who].clone(),
        pause_s,
    };
    vec![
        of(format!("CQ CQ DE {a} {a} K"), 0, 2.0),
        of(format!("{a} DE {b} {two} K"), 1, pause(0)),
        of(format!("{b} DE {a} {one} K"), 0, pause(1 + clip / 4 % 3)),
    ]
}

/// The sound of the overs one after another and what was sent: `[letter, start, end, word, over]`.
fn sound(overs: &[Over], snr_db: f64, seed: u64) -> (Vec<f32>, Vec<Value>) {
    let (mut audio, mut sent, mut word) = (Vec::new(), Vec::new(), 0);
    for (k, o) in overs.iter().enumerate() {
        let sc = Scenario {
            seed: mix(seed ^ (k as u64 + 1)),
            lead_in_s: o.pause_s,
            lead_out_s: 0.0,
            min_content_s: 0.0,
            primary: Station {
                text: o.text.clone(),
                fist: o.fist.clone(),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db,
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
        let (samples, labels) = render(&sc);
        let t0 = audio.len() as f64 / RATE;
        let mut spans = labels.chars.iter().filter(|c| c.token != SPACE);
        word += 1;
        for t in &labels.tokens {
            if *t == SPACE {
                word += 1;
                continue;
            }
            let c = spans.next().unwrap();
            assert_eq!(c.token, *t);
            sent.push(json!([t, t0 + c.t_start, t0 + c.t_end, word, k]));
        }
        let end = labels.marks.last().unwrap().t_off;
        audio.extend_from_slice(&samples[..((end * RATE) as usize + 40).min(samples.len())]);
    }
    let last = audio.len();
    audio.resize(last + 4 * RATE as usize, 0.0);
    // the noise of the end: that of the beginning again
    for i in 0..4 * RATE as usize {
        audio[last + i] = audio[i % (RATE as usize)];
    }
    let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    audio.iter_mut().for_each(|x| *x *= 0.5 / peak);
    (audio, sent)
}

fn session(model: &Path, classic: bool) -> Session {
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        ..Default::default()
    };
    let decoder = if classic { "classic" } else { "neural" };
    let config =
        format!(r#"{{"mode":"single","max_channels":8,"sample_rate":8000,"decoder":"{decoder}"}}"#);
    Session::new(&parse_config(&config).unwrap(), &assets).unwrap()
}

/// A row as the page gets it.
#[derive(Default)]
struct PageRow {
    t_start: f64,
    text: String,
    sender: String,
}

fn decode(a: &[String]) {
    let model = Path::new(&a[0]);
    let (first, clips): (u32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let seed: u64 = a[3].parse().unwrap();
    let threads: usize = a.get(5).map_or(4, |x| x.parse().unwrap());
    let classic = a.get(6).is_some_and(|x| x == "classic");
    let mut jobs: Vec<(f64, f64, bool, u32)> = Vec::new();
    for hand in [false, true] {
        for clip in first..first + clips {
            jobs.extend(SPEEDS.map(|w| (w, w, hand, clip)));
            // a slow station and a fast one in turn
            for slow in [6.0, 8.0] {
                jobs.extend([(slow, 25.0, hand, clip), (25.0, slow, hand, clip)]);
            }
        }
    }
    let next = AtomicUsize::new(0);
    let out = Mutex::new(vec![String::new(); jobs.len()]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(&(wpm, second, hand, clip)) = jobs.get(i) else {
                    break;
                };
                let snr = if clip % 2 == 0 { 12.0 } else { 3.0 };
                let overs = scene(wpm, second, hand, clip, seed);
                let (audio, sent) = sound(&overs, snr, mix(seed ^ u64::from(clip)));
                let mut s = session(model, classic);
                let mut read: Vec<Value> = Vec::new();
                let mut page: Vec<PageRow> = Vec::new();
                let mut take = |events: String| {
                    let v: Value = serde_json::from_str(events.trim()).unwrap();
                    for e in v.as_array().unwrap() {
                        if e["type"] == "char" {
                            let t = encode(e["text"].as_str().unwrap());
                            let t = t.ok().and_then(|t| t.first().copied()).unwrap_or(SPACE);
                            read.push(json!([e["channel"], t, e["time_s"]]));
                            if let Some(row) = page.last_mut() {
                                row.text.push_str(e["text"].as_str().unwrap());
                            }
                        } else if e["type"] == "paragraph" {
                            page.push(PageRow {
                                t_start: e["t_start"].as_f64().unwrap(),
                                ..PageRow::default()
                            });
                        } else if e["type"] == "sender" {
                            let t = e["t_start"].as_f64().unwrap();
                            let row = page.iter_mut().find(|r| (r.t_start - t).abs() < 1e-6);
                            row.unwrap().sender = e["label"].as_str().unwrap().to_string();
                        }
                    }
                };
                for b in audio.chunks(512) {
                    take(s.push_audio(b));
                }
                take(s.finish());
                // the program finds the sender in the text of the row
                let senders: Vec<Value> = (page.iter())
                    .map(|r| {
                        let words: Vec<&str> = r.text.split_whitespace().collect();
                        json!([r.sender, paragraph_sender(&words).unwrap_or_default(), r.text])
                    })
                    .collect();
                let line = json!({"senders": senders, "wpm": wpm, "second": second, "hand": hand, "clip": clip, "classic": classic,
                    "pauses": overs.iter().map(|o| o.pause_s).collect::<Vec<_>>(), "sent": sent, "read": read});
                out.lock().unwrap()[i] = line.to_string();
            });
        }
    });
    let mut f = std::fs::File::create(&a[4]).unwrap();
    for l in out.into_inner().unwrap() {
        writeln!(f, "{l}").unwrap();
    }
}

/// A letter that was sent.
struct Sent {
    token: u8,
    end: f64,
    word: u64,
    over: usize,
}

/// For every letter that was read the letter that was sent, as the edit distance pairs them; only equal letters at most 3 s apart.
fn pair(sent: &[Sent], read: &[(u8, f64)]) -> Vec<Option<usize>> {
    let (n, m) = (read.len(), sent.len());
    let same = |i: usize, j: usize| {
        read[i].0 == sent[j].token && (read[i].1 - sent[j].end).abs() < 3.0 + 20.0 * 0.05
    };
    let mut best = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = best[i + 1][j].max(best[i][j + 1]);
            if same(i, j) {
                best[i][j] = best[i][j].max(best[i + 1][j + 1] + 1);
            }
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if same(i, j) && best[i][j] == best[i + 1][j + 1] + 1 {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The beginnings of the rows by a rule: for every letter whether it begins one.
fn rows(read: &[(u32, u8, f64)], rule: &str, classic: bool) -> Vec<bool> {
    let stamp = if classic {
        Stamp::Start
    } else {
        Stamp::AfterEnd
    };
    let mut today: BTreeMap<u32, OverTracker> = BTreeMap::new();
    let mut new: BTreeMap<u32, RowTracker> = BTreeMap::new();
    let mut out = Vec::new();
    for &(channel, token, t) in read {
        let row = new
            .entry(channel)
            .or_insert_with(|| RowTracker::new(Some(stamp)));
        let begins = row.on_char(&DecodedChar::new(token, t, 1.0));
        if token != SPACE {
            let today = today.entry(channel).or_default().advance(t, t);
            out.push(if rule == "today" {
                today.new_paragraph
            } else {
                begins
            });
        }
    }
    out
}

#[derive(Default)]
struct Sum {
    letters: usize,
    sent: usize,
    words: usize,
    /// Rows that begin inside a word, by whether the decoder wrote a space there.
    inside: [usize; 2],
    /// Rows that begin at another word of the same over.
    between: usize,
    /// Per silence between two overs: overs, and those that stand in the row of the over before.
    joined: BTreeMap<u32, (usize, usize)>,
    /// Two words of an over in one row by the new rule alone, with no space written between them.
    glued: usize,
    overs: usize,
    /// Overs whose rows begin elsewhere than by the rule of today.
    moved: usize,
}

fn score(a: &[String]) {
    let text = std::fs::read_to_string(&a[0]).unwrap();
    let mut senders: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for l in text.lines() {
        let v: Value = serde_json::from_str(l).unwrap();
        let slowest = v["wpm"]
            .as_f64()
            .unwrap()
            .min(v["second"].as_f64().unwrap());
        for r in v["senders"].as_array().unwrap() {
            let n = senders.entry(slowest as u32).or_default();
            n.0 += 1;
            n.1 += usize::from(r[0] == r[1]);
            if r[0] != r[1] {
                println!(
                    "clip {} {}/{}: page {}, program {}: {}",
                    v["clip"], v["wpm"], v["second"], r[0], r[1], r[2]
                );
            }
        }
    }
    println!("rows with the sender of the program, by the slower speed: {senders:?} (rows, equal)");
    for rule in ["today", "new"] {
        let mut sums: BTreeMap<(bool, u32, u32), Sum> = BTreeMap::new();
        for l in text.lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            let f = |x: &Value| x.as_f64().unwrap();
            let u = |x: &Value| x.as_u64().unwrap();
            let sent: Vec<Sent> = (v["sent"].as_array().unwrap().iter())
                .map(|x| Sent {
                    token: u(&x[0]) as u8,
                    end: f(&x[2]),
                    word: u(&x[3]),
                    over: u(&x[4]) as usize,
                })
                .collect();
            let read: Vec<(u32, u8, f64)> = (v["read"].as_array().unwrap().iter())
                .map(|x| (u(&x[0]) as u32, u(&x[1]) as u8, f(&x[2])))
                .collect();
            let classic = v["classic"].as_bool().unwrap();
            let begins = rows(&read, rule, classic);
            let today = rows(&read, "today", classic);
            // the letters, and whether a space stands before them
            let mut spaced = Vec::new();
            let mut last = SPACE;
            for c in &read {
                if c.1 != SPACE {
                    spaced.push(last == SPACE);
                }
                last = c.1;
            }
            let letters: Vec<(u8, f64)> = (read.iter().filter(|c| c.1 != SPACE))
                .map(|c| (c.1, c.2))
                .collect();
            let pairs = pair(&sent, &letters);
            let key = (
                v["hand"].as_bool().unwrap(),
                f(&v["wpm"]) as u32,
                f(&v["second"]) as u32,
            );
            let sum = sums.entry(key).or_default();
            sum.sent += sent.len();
            sum.letters += pairs.iter().flatten().count();
            sum.words += sent.last().map_or(0, |s| s.word as usize);
            let mut moved = [false; 8];
            let mut before: Option<usize> = None;
            let mut row = false; // a row began since the last letter with a pair
            for (i, p) in pairs.iter().enumerate() {
                row |= begins[i];
                let near = p.or(before).map_or(0, |j| sent[j].over);
                moved[near] |= begins[i] != today[i];
                let Some(j) = *p else { continue };
                if let Some(b) = before {
                    let (b, s) = (&sent[b], &sent[j]);
                    if b.over == s.over && b.word != s.word {
                        sum.glued += usize::from(today[i] && !begins[i] && !spaced[i]);
                    }
                    if b.over != s.over {
                        let pause = f(&v["pauses"][s.over]) as u32;
                        let e = sum.joined.entry(pause).or_default();
                        e.0 += 1;
                        e.1 += usize::from(!row);
                    } else if row && b.word == s.word {
                        sum.inside[usize::from(spaced[i])] += 1;
                        if a.get(1).is_some_and(|x| x == "show") {
                            let from = i.saturating_sub(6);
                            let show: Vec<String> = (from..(i + 3).min(letters.len()))
                                .map(|k| {
                                    let mark = if begins[k] {
                                        " | "
                                    } else if spaced[k] {
                                        "_"
                                    } else {
                                        ""
                                    };
                                    format!("{mark}{}", token_str(letters[k].0).unwrap_or("?"))
                                })
                                .collect();
                            println!(
                                "{rule} {key:?} clip {} at {:.2}: {} gap {:.2}",
                                v["clip"],
                                letters[i].1,
                                show.concat(),
                                letters[i].1 - letters[i - 1].1
                            );
                        }
                    } else if row {
                        sum.between += 1;
                    }
                }
                row = false;
                before = Some(j);
            }
            sum.overs += sent.last().map_or(0, |s| s.over + 1);
            sum.moved += moved.iter().filter(|m| **m).count();
        }
        println!("rule {rule}: read/sent; rows inside a word (no space + space written) of words; rows at another word of the over; overs in the row of the one before, by silence; overs with other rows than today; words glued");
        for ((hand, wpm, second), s) in &sums {
            let key = if *hand { "hand" } else { "machine" };
            let joined: Vec<String> = (s.joined.iter())
                .map(|(p, (n, j))| format!("{p}s {j}/{n}"))
                .collect();
            println!(
                "{key:8}{wpm:3}/{second:<3} {:.3} | {}+{} of {} | {} | {} | {}/{} | {}",
                s.letters as f64 / s.sent as f64,
                s.inside[0],
                s.inside[1],
                s.words,
                s.between,
                joined.join(", "),
                s.moved,
                s.overs,
                s.glued
            );
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("decode") => decode(&a[1..]),
        Some("score") => score(&a[1..]),
        _ => panic!("slow_rows decode|score"),
    }
}
