//! Baseline measurements of the E5 tasks of the Learn area (M49, T49.14 to T49.17), made before the thresholds are written
//! (`docs/QUESTIONS.md`, entry "T49.14 to T49.17"). The same simulated stations and the same neural model as the Learn area uses,
//! decoded through a web `Session` (single mode).
//!
//!   m49_e5_measure <model dir> trace  <machine|hand> <wpm> <snr dB> <none|sine20> <first seed> <clips>
//!       per clip: the speed and strength readings of the channel (every 0.5 s of stream time) after the first 6 s
//!   m49_e5_measure <model dir> repeat <snr dB> <machine|hand> <first seed>
//!       the similarity of consecutive overs of three sets (same text again, same CQ with other callsigns, the overs of one QSO)
//!   m49_e5_measure <model dir> hand   <machine|paddle|bug|straight> <wpm> <snr dB> <first seed> <clips>
//!       features of the key-down stretches the decoder's key mask reports (the base of a keying judgement)
//!
//!   m49_e5_measure <model dir> handclass <wpm> <snr dB> <first seed> <clips>
//!       T49.17: for each of the four keys of `cw-sim` the class of the hand of the whole clip (`cw_lang::hand::classify` on every stretch)
//!       and the class the Learn area ends with (the session path, window = last row), against the key
//!
//! Library code is not touched.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return f64::NAN;
    }
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn quantile(v: &[f64], q: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return f64::NAN;
    }
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn fist_for(kind: &str, wpm: f64, seed: u64, rng: &mut Rng) -> Fist {
    match kind {
        "machine" => Fist::machine(wpm),
        "hand" => sample_fist(
            [FistKind::Paddle, FistKind::Bug, FistKind::Straight][(seed % 3) as usize],
            wpm,
            rng,
        ),
        "paddle" => sample_fist(FistKind::Paddle, wpm, rng),
        "bug" => sample_fist(FistKind::Bug, wpm, rng),
        "straight" => sample_fist(FistKind::Straight, wpm, rng),
        other => panic!("key: {other}"),
    }
}

/// 48 kHz audio of one station's text.
fn clip(
    text: &str,
    fist: Fist,
    snr: f64,
    fading: Fading,
    seed: u64,
    lead_in: f64,
    lead_out: f64,
) -> Vec<f32> {
    let sc = Scenario {
        seed,
        lead_in_s: lead_in,
        lead_out_s: lead_out,
        min_content_s: 0.0,
        primary: Station {
            text: text.to_string(),
            fist,
            tx: TxParams::clean(600.0),
            fading,
        },
        callsigns: Vec::new(),
        snr_db: snr,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams {
            filter: None,
            agc: None,
            out_rms_dbfs: Some(-20.0),
        },
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (samples, _) = render(&sc);
    samples.iter().flat_map(|&x| [x; 6]).collect()
}

fn session(model: &Path) -> Session {
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    let config =
        r#"{"mode":"single","max_channels":8,"anchor_unix_s":1700000000,"decoder":"neural"}"#;
    Session::new(&parse_config(config).unwrap(), &assets).unwrap()
}

/// The overs (paragraphs of the Learn area) of the characters of the first channel that spoke: the normalised text of each.
fn overs(events: &[serde_json::Value]) -> Vec<String> {
    let mut tr = cw_lang::over::OverTracker::new();
    let mut out: Vec<String> = Vec::new();
    for e in events {
        if e["type"].as_str() != Some("char") {
            continue;
        }
        let t = e["time_s"].as_f64().unwrap();
        let text = e["text"].as_str().unwrap();
        if text == " " {
            if !out.is_empty() {
                out.last_mut().unwrap().push(' ');
            }
            continue;
        }
        if tr.advance(t, t).new_paragraph {
            out.push(String::new());
        }
        out.last_mut().unwrap().push_str(text);
    }
    out
}

fn decode_events(
    s: &mut Session,
    audio: &[f32],
    mut per_block: impl FnMut(&mut Session),
) -> Vec<serde_json::Value> {
    let mut all = Vec::new();
    for b in audio.chunks(2048) {
        let ev = s.push_audio(b);
        let v: serde_json::Value = serde_json::from_str(ev.trim()).unwrap();
        all.extend(v.as_array().unwrap().iter().cloned());
        per_block(s);
    }
    let v: serde_json::Value = serde_json::from_str(s.finish().trim()).unwrap();
    all.extend(v.as_array().unwrap().iter().cloned());
    all
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let model = Path::new(&a[1]);
    match a[2].as_str() {
        "trace" => trace(model, &a[3..]),
        "repeat" => repeat(model, &a[3..]),
        "handclass" => handclass(model, &a[3..]),
        "hand" => hand(model, &a[3..]),
        "autopace" => autopace(model, &a[3..]),
        other => panic!("mode {other}"),
    }
}

fn trace(model: &Path, a: &[String]) {
    let kind = &a[0];
    let wpm: f64 = a[1].parse().unwrap();
    let snr: f64 = a[2].parse().unwrap();
    let fading = match a[3].as_str() {
        "none" => Fading::None,
        "sine20" => Fading::Sine {
            depth_db: 20.0,
            period_s: 8.0,
            phase: 0.0,
        },
        other => panic!("fading {other}"),
    };
    let first: u64 = a[4].parse().unwrap();
    let clips: u64 = a[5].parse().unwrap();
    let text = "CQ CQ CQ DE SP9ABC SP9ABC K  CQ CQ CQ DE SP9ABC SP9ABC K  TEST DE SP9ABC 5NN 599 TU 73 SK  CQ TEST DE SP9ABC SP9ABC K  QRZ DE SP9ABC K";
    for k in 0..clips {
        let seed = first + k;
        let mut rng = Rng::from_seed(seed);
        let fist = fist_for(kind, wpm, seed, &mut rng);
        let audio = clip(text, fist, snr, fading.clone(), seed, 1.0, 2.0);
        let mut s = session(model);
        let mut reads: Vec<(f64, f64, f64)> = Vec::new();
        let mut next = 0.5;
        decode_events(&mut s, &audio, |s| {
            let now = s.stream_time_s();
            if now >= next {
                next = now + 0.5;
                // the channel with the highest strength reading follows the station
                if let Some(c) = s
                    .channels()
                    .iter()
                    .filter(|c| c.wpm.is_some() && c.snr_db.is_some())
                    .max_by(|x, y| x.snr_db.partial_cmp(&y.snr_db).unwrap())
                {
                    reads.push((now, f64::from(c.wpm.unwrap()), f64::from(c.snr_db.unwrap())));
                }
            }
        });
        // T49.15: the same readings through the board of the Learn area (median of three), as the screen draws them
        let mut board = cw_lang::trace::TraceBoard::new();
        for r in &reads {
            board.on_status(r.0, [(0, Some(r.1 as f32), Some(r.2 as f32))]);
        }
        let end = reads.last().map_or(0.0, |r| r.0);
        if let Some(tr) = board.trace(0, 6.0, end) {
            let w: Vec<f64> = tr
                .points
                .iter()
                .filter_map(|p| p.wpm.map(f64::from))
                .collect();
            let d: Vec<f64> = tr
                .points
                .iter()
                .filter_map(|p| p.snr_db.map(f64::from))
                .collect();
            let mw = median(&w);
            println!(
                "BOARD key={kind} wpm={wpm} snr={snr} fade={} seed={seed} points={} rel_err={:.4} snr_span={:.2}",
                a[3],
                tr.points.len(),
                (mw - wpm).abs() / wpm,
                quantile(&d, 0.95) - quantile(&d, 0.05)
            );
        }
        let late: Vec<&(f64, f64, f64)> = reads.iter().filter(|r| r.0 >= 6.0).collect();
        let w: Vec<f64> = late.iter().map(|r| r.1).collect();
        let d: Vec<f64> = late.iter().map(|r| r.2).collect();
        let mw = median(&w);
        let dev: Vec<f64> = w.iter().map(|x| (x - mw).abs() / mw).collect();
        let rel_err = (mw - wpm).abs() / wpm;
        let (lo, hi) = (quantile(&d, 0.05), quantile(&d, 0.95));
        println!(
            "TRACE key={kind} wpm={wpm} snr={snr} fade={} seed={seed} reads={} med_wpm={mw:.2} rel_err={rel_err:.3} p95_dev={:.3} max_dev={:.3} snr_p5={lo:.1} snr_p95={hi:.1} snr_span={:.1} snr_min={:.1} snr_max={:.1}",
            a[3],
            late.len(),
            quantile(&dev, 0.95),
            quantile(&dev, 1.0),
            hi - lo,
            quantile(&d, 0.0),
            quantile(&d, 1.0),
        );
    }
}

fn repeat(model: &Path, a: &[String]) {
    let snr: f64 = a[0].parse().unwrap();
    let kind = &a[1];
    let first: u64 = a[2].parse().unwrap();
    let wpm = 18.0;
    let calls = ["SP9ABC", "DL1XYZ", "OK1ABC", "G3XYZ", "SM5DEF", "HA3GK"];
    let same: Vec<String> = (0..6)
        .map(|_| "CQ CQ CQ DE SP9ABC SP9ABC K".to_string())
        .collect();
    let diff: Vec<String> = calls
        .iter()
        .map(|c| format!("CQ CQ CQ DE {c} {c} K"))
        .collect();
    let qso: Vec<String> = [
        "CQ CQ DE SP9ABC SP9ABC K",
        "SP9ABC DE DL1XYZ DL1XYZ K",
        "DL1XYZ DE SP9ABC UR 5NN 5NN K",
        "SP9ABC DE DL1XYZ R TNX FER CALL UR 579 579 NAME HANS HANS QTH BERLIN BK",
        "DL1XYZ DE SP9ABC R HANS NAME PIOTR QTH KRAKOW 73 K",
        "SP9ABC DE DL1XYZ TNX QSO 73 SK",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for (set, texts) in [("same", same), ("calls", diff), ("qso", qso)] {
        let mut audio: Vec<f32> = Vec::new();
        let seed = first + texts.len() as u64;
        for (i, t) in texts.iter().enumerate() {
            let sd = seed * 100 + i as u64;
            let mut rng = Rng::from_seed(sd);
            let fist = fist_for(kind, wpm, sd, &mut rng);
            let lead = if i == 0 { 1.0 } else { 5.0 };
            audio.extend(clip(t, fist, snr, Fading::None, sd, lead, 0.0));
        }
        audio.extend(vec![0.0f32; 48000 * 4]);
        let mut s = session(model);
        let ev = decode_events(&mut s, &audio, |_| {});
        let ov = overs(&ev);
        println!(
            "SET {set} snr={snr} key={kind} sent={} heard={}",
            texts.len(),
            ov.len()
        );
        let norm: Vec<Vec<char>> = ov
            .iter()
            .map(|o| cw_lang::repeat::normalize(std::iter::once(o.clone())))
            .collect();
        for i in 1..norm.len() {
            let full = cw_lang::repeat::similarity(&norm[i], &norm[i - 1]);
            let mut pre = Vec::new();
            for n in [8usize, 12, 16, 20] {
                let x: Vec<char> = norm[i].iter().take(n).copied().collect();
                let y: Vec<char> = norm[i - 1].iter().take(n).copied().collect();
                pre.push(format!("{:.2}", cw_lang::repeat::similarity(&x, &y)));
            }
            // the rules of T49.14 as the Learn area applies them: the whole over, and the over while it is being sent
            let full_rule = cw_lang::repeat::decide(&norm[i - 1], &norm[i], true);
            let early_at = (1..norm[i].len())
                .find(|&n| cw_lang::repeat::decide(&norm[i - 1], &norm[i][..n], false));
            println!(
                "DEC set={set} snr={snr} key={kind} i={i} full={full_rule} early={} len={}",
                early_at.is_some(),
                norm[i].len()
            );
            println!("PAIR set={set} snr={snr} key={kind} i={i} full={full:.3} prefix8/12/16/20={} | {} | {}", pre.join("/"), ov[i - 1].trim(), ov[i].trim());
        }
    }
}

/// Like `clip`, with the key-down intervals of the clip (seconds from its start) as well.
fn clip_with_marks(
    text: &str,
    fist: Fist,
    snr: f64,
    fading: Fading,
    seed: u64,
    lead_in: f64,
    lead_out: f64,
) -> (Vec<f32>, Vec<(f64, f64)>) {
    let sc = Scenario {
        seed,
        lead_in_s: lead_in,
        lead_out_s: lead_out,
        min_content_s: 0.0,
        primary: Station {
            text: text.to_string(),
            fist,
            tx: TxParams::clean(600.0),
            fading,
        },
        callsigns: Vec::new(),
        snr_db: snr,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams {
            filter: None,
            agc: None,
            out_rms_dbfs: Some(-20.0),
        },
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (samples, labels) = render(&sc);
    (
        samples.iter().flat_map(|&x| [x; 6]).collect(),
        labels.marks.iter().map(|m| (m.t_on, m.t_off)).collect(),
    )
}

/// What a real decode gives the automatic pace: the readings of the speed of the strongest channel every 0,5 s and the key-down stretches
/// with the stream time at which the key track delivered them.
/// The readings `(time, wpm)` and the stretches `(start, end, delivered at)` of a decode.
type Observed = (Vec<(f64, f32)>, Vec<(f64, f64, f64)>);

fn observe(model: &Path, audio: &[f32]) -> Observed {
    let mut s = session(model);
    s.set_learn(r#"{"on":true,"keys":true}"#).unwrap();
    let mut readings: Vec<(f64, f32)> = Vec::new();
    let mut runs: Vec<(f64, f64, f64)> = Vec::new();
    let mut next = 0.5;
    decode_events(&mut s, audio, |s| {
        let now = s.stream_time_s();
        if let Some(j) = s.take_keyruns() {
            let v: Vec<(u32, f64, f64)> = serde_json::from_str(&j).unwrap();
            runs.extend(v.into_iter().map(|(_, x, y)| (x, y, now)));
        }
        if now >= next {
            next = now + 0.5;
            if let Some(c) = s
                .channels()
                .iter()
                .filter(|c| c.wpm.is_some() && c.snr_db.is_some())
                .max_by(|x, y| x.snr_db.partial_cmp(&y.snr_db).unwrap())
            {
                readings.push((now, c.wpm.unwrap()));
            }
        }
    });
    (readings, runs)
}

fn dist_to_marks(t: f64, marks: &[(f64, f64)]) -> f64 {
    marks
        .iter()
        .map(|&(a, b)| {
            if t < a {
                a - t
            } else if t > b {
                t - b
            } else {
                0.0
            }
        })
        .fold(f64::INFINITY, f64::min)
}

/// T49.16: the measurements P1 to P4 of `docs/QUESTIONS.md` (P5 and P6 are unit tests of `cw_lang::autopace`).
fn autopace(model: &Path, a: &[String]) {
    use cw_lang::autopace::{sim, speed_for, Pacer};
    match a[0].as_str() {
        "p1" => {
            // the grid of the threshold: real readings of machine stations, the used speed and the ratio of the heard speed to the maximum
            for &wpm in &[
                12.0f64, 15.0, 18.0, 20.0, 22.0, 25.0, 28.0, 30.0, 35.0, 40.0,
            ] {
                let seed = 300 + wpm as u64;
                let mut rng = Rng::from_seed(seed);
                let audio = clip(
                    "CQ CQ CQ DE SP9ABC SP9ABC K CQ CQ CQ DE SP9ABC SP9ABC K",
                    fist_for("machine", wpm, seed, &mut rng),
                    20.0,
                    Fading::None,
                    seed,
                    1.0,
                    1.0,
                );
                let (readings, _) = observe(model, &audio);
                let mut p = Pacer::new();
                for r in &readings {
                    p.on_reading(Some(r.1));
                }
                let used = p.used_wpm().unwrap();
                for &max in &[10.0f32, 18.0, 28.0] {
                    let r = speed_for(used, max);
                    if used > max && r >= 0.35 {
                        println!(
                            "P1 wpm={wpm} used={used:.2} max={max} r={r:.2} ratio={:.3}",
                            used * r / max
                        );
                    }
                }
            }
            // information, not a threshold: a grid of 0,1 WPM of the function alone
            let mut worst = (f32::INFINITY, 0.0f32);
            for max in [10.0f32, 18.0, 28.0] {
                let mut w = max + 0.1;
                while w < max * 2.85 {
                    let r = speed_for(w, max);
                    if r >= 0.35 {
                        let q = w * r / max;
                        if q < worst.0 {
                            worst = (q, w);
                        }
                    }
                    w += 0.1;
                }
            }
            println!("P1GRID worst_ratio={:.3} at wpm={:.1}", worst.0, worst.1);
        }
        "p2" | "p3" => {
            let p3 = a[0] == "p3";
            let (kind, wpm, snr, fade, max_wpm) = if p3 {
                (
                    "machine",
                    a[1].parse::<f64>().unwrap(),
                    10.0,
                    "sine20",
                    12.0f32,
                )
            } else {
                (
                    "machine",
                    a[1].parse::<f64>().unwrap(),
                    20.0,
                    "none",
                    10.0f32,
                )
            };
            let fading = if fade == "sine20" {
                Fading::Sine {
                    depth_db: 20.0,
                    period_s: 8.0,
                    phase: 0.0,
                }
            } else {
                Fading::None
            };
            let first: u64 = a[2].parse().unwrap();
            let n: u64 = a[3].parse().unwrap();
            for k in 0..n {
                let seed = first + k;
                let mut rng = Rng::from_seed(seed);
                let one =
                    "CQ CQ CQ DE SP9ABC SP9ABC K TEST DE SP9ABC 5NN 599 TU 73 SK QRZ DE SP9ABC K ";
                let mut text = String::new();
                while text.len() < 800 {
                    text.push_str(one);
                }
                let audio = clip(
                    &text,
                    fist_for(kind, wpm, seed, &mut rng),
                    snr,
                    fading.clone(),
                    seed,
                    1.0,
                    1.0,
                );
                let secs: f64 = 120.0;
                let audio = &audio[..(secs * 48000.0).min(audio.len() as f64) as usize];
                let (readings, runs) = observe(model, audio);
                let mut p = Pacer::new();
                let mut wanted: Vec<f32> = Vec::new();
                for r in &readings {
                    p.on_reading(Some(r.1));
                    if p.used_wpm().is_some() {
                        // the speed the pace asks for, with the hysteresis, without the limit of the delay (the readings alone)
                        wanted.push(p.wanted_speed(max_wpm, 0.0));
                    }
                }
                if std::env::var("P3_DUMP").is_ok() {
                    let v: Vec<String> = readings.iter().map(|r| format!("{:.0}", r.1)).collect();
                    println!("READINGS {}", v.join(" "));
                }
                let changes_after_first = wanted
                    .windows(2)
                    .filter(|w| (w[0] - w[1]).abs() > 1e-3)
                    .count();
                let res = sim::simulate(&sim::SimInput {
                    max_wpm,
                    runs: &runs,
                    readings: &readings,
                    duration_s: secs,
                });
                println!(
                    "{} wpm={wpm} snr={snr} fade={fade} max={max_wpm} seed={seed} readings={} wanted_changes_after_first={changes_after_first} total_speed_changes_incl_limit={} max_lag={:.1}",
                    a[0].to_uppercase(),
                    readings.len(),
                    res.speed_changes.len().saturating_sub(1),
                    res.max_lag
                );
            }
        }
        "p4" => {
            let kind = a[1].as_str();
            let wpm: f64 = a[2].parse().unwrap();
            let snr: f64 = a[3].parse().unwrap();
            let first: u64 = a[4].parse().unwrap();
            let n: u64 = a[5].parse().unwrap();
            for k in 0..n {
                let seed = first + k;
                let texts = [
                    "CQ CQ CQ DE SP9ABC SP9ABC K",
                    "SP9ABC DE DL1XYZ DL1XYZ K",
                    "DL1XYZ DE SP9ABC UR 5NN 5NN K",
                    "SP9ABC DE DL1XYZ R TNX FER CALL UR 579 579 BK",
                    "DL1XYZ DE SP9ABC R TNX 73 K",
                    "SP9ABC DE DL1XYZ TNX QSO 73 SK",
                    "CQ CQ DE DL1XYZ K",
                    "DL1XYZ DE SP9ABC 73 EE",
                ];
                let gaps = [1.0, 1.6, 2.0, 3.0, 5.0, 2.5, 4.0, 1.8];
                let mut audio: Vec<f32> = Vec::new();
                let mut marks: Vec<(f64, f64)> = Vec::new();
                for (i, t) in texts.iter().enumerate() {
                    let sd = seed * 10 + i as u64;
                    let mut rng = Rng::from_seed(sd);
                    let (au, mk) = clip_with_marks(
                        t,
                        fist_for(kind, wpm, sd, &mut rng),
                        snr,
                        Fading::None,
                        sd,
                        gaps[i],
                        0.0,
                    );
                    let off = audio.len() as f64 / 48000.0;
                    marks.extend(mk.into_iter().map(|(x, y)| (x + off, y + off)));
                    audio.extend(au);
                }
                audio.extend(vec![0.0f32; 48000 * 6]);
                let (readings, runs) = observe(model, &audio);
                let secs = audio.len() as f64 / 48000.0;
                let res = sim::simulate(&sim::SimInput {
                    max_wpm: 10.0,
                    runs: &runs,
                    readings: &readings,
                    duration_s: secs,
                });
                let mut worst = f64::INFINITY;
                let mut inside = 0;
                for sk in &res.skips {
                    worst = worst
                        .min(dist_to_marks(sk.from, &marks))
                        .min(dist_to_marks(sk.to, &marks));
                    inside += marks
                        .iter()
                        .filter(|m| m.0 >= sk.from && m.1 <= sk.to)
                        .count();
                }
                println!(
                    "P4 key={kind} wpm={wpm} snr={snr} seed={seed} skips={} min_dist_boundary_to_element={worst:.3} elements_inside_skips={inside} max_lag={:.1}",
                    res.skips.len(),
                    res.max_lag
                );
            }
        }
        other => panic!("autopace {other}"),
    }
}

/// Features of the stretches of one channel: marks and gaps in seconds.
fn hand(model: &Path, a: &[String]) {
    let kind = &a[0];
    let wpm: f64 = a[1].parse().unwrap();
    let snr: f64 = a[2].parse().unwrap();
    let first: u64 = a[3].parse().unwrap();
    let clips: u64 = a[4].parse().unwrap();
    let text = "CQ CQ CQ DE SP9ABC SP9ABC K TEST DE SP9ABC 5NN 599 TU 73 SK QRZ DE SP9ABC K HELLO OM TNX FER CALL UR RST 579 NAME PIOTR QTH KRAKOW";
    for k in 0..clips {
        let seed = first + k;
        let mut rng = Rng::from_seed(seed);
        let fist = fist_for(kind, wpm, seed, &mut rng);
        let audio = clip(text, fist, snr, Fading::None, seed, 1.0, 2.0);
        let mut s = session(model);
        s.set_learn(r#"{"on":true,"keys":true}"#).unwrap();
        let mut runs: Vec<(f64, f64)> = Vec::new();
        decode_events(&mut s, &audio, |s| {
            if let Some(j) = s.take_keyruns() {
                let v: Vec<(u32, f64, f64)> = serde_json::from_str(&j).unwrap();
                runs.extend(v.into_iter().map(|(_, x, y)| (x, y)));
            }
        });
        let marks: Vec<f64> = runs.iter().map(|r| r.1 - r.0).collect();
        let gaps: Vec<f64> = runs.windows(2).map(|w| w[1].0 - w[0].1).collect();
        // dot estimate: the median of the shorter half of the marks
        let mut sm = marks.clone();
        sm.sort_by(f64::total_cmp);
        let half = &sm[..(sm.len() / 2).max(1)];
        let dot = median(half);
        let dots: Vec<f64> = marks.iter().copied().filter(|m| *m < 2.0 * dot).collect();
        let dashes: Vec<f64> = marks.iter().copied().filter(|m| *m >= 2.0 * dot).collect();
        let intra: Vec<f64> = gaps.iter().copied().filter(|g| *g < 2.0 * dot).collect();
        let chr: Vec<f64> = gaps
            .iter()
            .copied()
            .filter(|g| *g >= 2.0 * dot && *g < 5.0 * dot)
            .collect();
        let cv = |v: &[f64]| {
            if v.len() < 3 {
                return f64::NAN;
            }
            let m = v.iter().sum::<f64>() / v.len() as f64;
            (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt() / m
        };
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        println!(
            "HAND kind={kind} wpm={wpm} snr={snr} seed={seed} runs={} dot_ms={:.0} dots={} dashes={} dot_cv={:.3} dash_cv={:.3} dash_ratio={:.2} intra_cv={:.3} chargap_ratio={:.2} chargap_cv={:.3}",
            runs.len(),
            dot * 1000.0,
            dots.len(),
            dashes.len(),
            cv(&dots),
            cv(&dashes),
            mean(&dashes) / mean(&dots),
            cv(&intra),
            mean(&chr) / mean(&dots),
            cv(&chr),
        );
    }
}

/// T49.17: the class of the hand against the key of the simulator, for the whole clip and through the session (the last row).
fn handclass(model: &Path, a: &[String]) {
    let wpm: f64 = a[0].parse().unwrap();
    let snr: f64 = a[1].parse().unwrap();
    let first: u64 = a[2].parse().unwrap();
    let clips: u64 = a[3].parse().unwrap();
    let text = "CQ CQ CQ DE SP9ABC SP9ABC K TEST DE SP9ABC 5NN 599 TU 73 SK QRZ DE SP9ABC K HELLO OM TNX FER CALL UR RST 579 NAME PIOTR QTH KRAKOW";
    for kind in ["machine", "paddle", "bug", "straight"] {
        let want = if kind == "machine" || kind == "paddle" {
            "even"
        } else {
            "manual"
        };
        for k in 0..clips {
            let seed = first + k;
            let mut rng = Rng::from_seed(seed);
            let fist = fist_for(kind, wpm, seed, &mut rng);
            let audio = clip(text, fist, snr, Fading::None, seed, 1.0, 2.0);
            let mut s = session(model);
            s.set_learn(r#"{"on":true,"unit":"words","lag":0,"keys":true,"hand":true}"#)
                .unwrap();
            let mut runs: Vec<(f64, f64)> = Vec::new();
            let mut last = String::from("null");
            let mut take = |s: &mut Session, runs: &mut Vec<(f64, f64)>| {
                if let Some(j) = s.take_keyruns() {
                    let v: Vec<(u32, f64, f64)> = serde_json::from_str(&j).unwrap();
                    runs.extend(v.into_iter().map(|(_, x, y)| (x, y)));
                }
                if let Some(h) = s.take_hand() {
                    last = h;
                }
            };
            decode_events(&mut s, &audio, |s| take(s, &mut runs));
            take(&mut s, &mut runs);
            let whole = cw_lang::hand::classify(&runs);
            let v: serde_json::Value = serde_json::from_str(&last).unwrap();
            println!(
                "HANDCLASS kind={kind} want={want} wpm={wpm} snr={snr} seed={seed} whole={} whole_cv={:.3} session={} session_cv={:.3} session_dots={}",
                whole.map_or("none", |h| h.class.name()),
                whole.map_or(f64::NAN, |h| h.dot_cv),
                v["class"].as_str().unwrap_or("none"),
                v["dot_cv"].as_f64().unwrap_or(f64::NAN),
                v["dots"].as_u64().unwrap_or(0)
            );
        }
    }
}
