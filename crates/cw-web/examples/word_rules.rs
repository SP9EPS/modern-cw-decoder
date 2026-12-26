//! T34.31 comparison: when does the last word of a text become "finished" (coloured)?
//!   W  page before T34.31:    a space, a new paragraph, the channel closing
//!   A  program before T34.31: the above, or 1.5 s of stream time after the stamp of the last character
//!   T  cw_lang::wordfeed::ChannelWords (space, prosign, tick every 0.5 s with the tempo-dependent
//!      pause and the key silence), as the cards use it
//!   P  page now: the `words` events of the web `Session` itself
//!   Q  program now: `WordEnds` and `OverTracker` fed as `cw-app`'s `AppState::apply` feeds them,
//!      ticked by a status every 0.5 s of stream time (the worker's period)
//! Output: one line per scenario with latencies (s, from the delivery of the last character)
//! and premature closes (a word declared finished and then continued without a space).
//! `cargo run --release -p cw-web --example word_rules -- <model dir> <contest|ragchew> <wpm>
//! <machine|paddle|straight|bug> <snr dB> <clips>`; `RAW=1` prints the transcript, `DBG=1` the
//! stamps and deliveries of the words rule A closes too early.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::over::OverTracker;
use cw_lang::wordfeed::{ChannelWords, WordEnds};
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::textgen::gen_callsign;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const APP_S: f64 = 1.5;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scene(seed: u64, text: &str, gap: f64, fist: &Fist, snr: f64, lead: f64) -> Scenario {
    Scenario {
        seed,
        lead_in_s: 0.0,
        lead_out_s: gap,
        min_content_s: lead,
        primary: Station {
            text: text.to_string(),
            fist: fist.clone(),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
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
    }
}

fn contest(rng: &mut Rng) -> Vec<String> {
    let a = gen_callsign(rng);
    let b = gen_callsign(rng);
    vec![
        "CQ TEST DL1ABC TEST".into(),
        a.clone(),
        format!("{a} 5NN 14"),
        "R 5NN 15 TU".into(),
        "CQ TEST DL1ABC TEST".into(),
        b.clone(),
        format!("{b} 5NN 15"),
        "TU 5NN 15".into(),
    ]
}

fn ragchew(rng: &mut Rng) -> Vec<String> {
    let a = gen_callsign(rng);
    vec![
        format!("{a} DE SP9XYZ GM OM TNX FER CALL"),
        "UR RST 579 579 QTH KRAKOW KRAKOW".into(),
        "NAME JAN JAN HW CPY".into(),
        format!("SP9XYZ DE {a} R FB JAN TNX"),
        "RIG IC7300 ES DIPOLE WX SUNNY 5C".into(),
        "73 ES GL SK".into(),
    ]
}

#[derive(Clone, Copy, Debug)]
struct C {
    space: bool,
    para: bool,
    stamp: f64,
    deliv: f64,
}

#[derive(Default)]
struct Stats {
    words: usize,
    last_words: usize,
    lat: [Vec<f64>; 5],
    lat_last: [Vec<f64>; 5],
    premature: [usize; 5],
}

fn pct(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * q).round() as usize]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    // <model> <contest|ragchew> <wpm> <machine|paddle|straight|bug> <snr dB> <clips> (seeds 5000…)
    let model = Path::new(&a[1]);
    let kind = a[2].as_str();
    let wpm: f64 = a[3].parse().unwrap();
    let key = a[4].as_str();
    let snr: f64 = a[5].parse().unwrap();
    let clips: u64 = a[6].parse().unwrap();
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    let ws = if kind == "contest" {
        "contest"
    } else {
        "ragchew"
    };
    let config = format!(
        r#"{{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"{ws}","exchange":"RstZone"}}"#
    );
    let mut st = Stats::default();
    let mut raw_all = String::new();
    for seed in 5000..5000 + clips {
        let mut rng = Rng::from_seed(seed);
        let fist = match key {
            "machine" => Fist::machine(wpm),
            "paddle" => sample_fist(FistKind::Paddle, wpm, &mut rng),
            "straight" => sample_fist(FistKind::Straight, wpm, &mut rng),
            "bug" => sample_fist(FistKind::Bug, wpm, &mut rng),
            o => panic!("{o}"),
        };
        let texts = if kind == "contest" {
            contest(&mut rng)
        } else {
            ragchew(&mut rng)
        };
        let mut audio = Vec::new();
        let (s0, _) = render(&scene(seed * 100, "", 0.0, &fist, snr, 5.0));
        audio.extend(s0);
        for (i, t) in texts.iter().enumerate() {
            let gap = rng.range(3.2, 3.5);
            let (s, _) = render(&scene(seed * 100 + 1 + i as u64, t, gap, &fist, snr, 0.0));
            audio.extend(s);
        }
        let up: Vec<f32> = audio.iter().flat_map(|&x| [x; 6]).collect();

        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        let mut feed = ChannelWords::new();
        // the program now: as AppState::apply
        let mut wends = WordEnds::new();
        let mut paras: BTreeMap<u32, OverTracker> = BTreeMap::new();
        let mut q_close: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        // the page now: (delivery, t_start, t_end) of its words events
        let mut p_words: BTreeMap<u32, Vec<(f64, f64, f64)>> = BTreeMap::new();
        let mut chars: BTreeMap<u32, Vec<C>> = BTreeMap::new();
        let mut ends: BTreeMap<u32, f64> = BTreeMap::new();
        let mut ticks: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        let mut pending_para: BTreeMap<u32, bool> = BTreeMap::new();
        let mut next_tick = 0.5;
        let mut next_status = 0.5;
        let mut handle = |ev: &str,
                          now: f64,
                          feed: &mut ChannelWords,
                          wends: &mut WordEnds,
                          raw: &mut String| {
            let v: serde_json::Value = serde_json::from_str(ev.trim()).unwrap();
            for e in v.as_array().unwrap() {
                let ch = e["channel"].as_u64().unwrap_or(0) as u32;
                match e["type"].as_str() {
                    Some("words") => {
                        for w in e["words"].as_array().unwrap() {
                            let c = w["channel"].as_u64().unwrap() as u32;
                            p_words.entry(c).or_default().push((
                                now,
                                w["t_start"].as_f64().unwrap(),
                                w["t_end"].as_f64().unwrap(),
                            ));
                        }
                    }
                    Some("paragraph") => {
                        pending_para.insert(ch, true);
                    }
                    Some("char") => {
                        let text = e["text"].as_str().unwrap();
                        raw.push_str(text);
                        let space = text == " ";
                        let tok = if space {
                            SPACE
                        } else {
                            encode(text).unwrap()[0]
                        };
                        let stamp = e["time_s"].as_f64().unwrap();
                        let c = DecodedChar::new(tok, stamp, e["conf"].as_f64().unwrap() as f32);
                        feed.push(ch, &c);
                        let over = paras.entry(ch).or_default();
                        if !space && over.advance(stamp, stamp).new_paragraph {
                            wends.end_word(ch);
                        }
                        wends.push(ch, &c);
                        let para = pending_para.remove(&ch).unwrap_or(false);
                        chars.entry(ch).or_default().push(C {
                            space,
                            para,
                            stamp,
                            deliv: now,
                        });
                    }
                    Some("closed") => {
                        feed.end_channel(ch);
                        wends.forget(ch);
                        paras.remove(&ch);
                        ends.insert(ch, now);
                    }
                    _ => {}
                }
            }
        };
        for b in up.chunks(2048) {
            let ev = s.push_audio(b);
            let now = s.stream_time_s();
            handle(&ev, now, &mut feed, &mut wends, &mut raw_all);
            for c in s.channels() {
                feed.set_key_silence(c.channel, c.key_silence_s);
            }
            // the worker's status: at most one per block, when stream time crossed the next half second
            if now >= next_status {
                for c in s.channels() {
                    wends.set_key_silence(c.channel, c.key_silence_s);
                }
                for ch in wends.tick(now) {
                    q_close.entry(ch).or_default().push(now);
                }
                next_status = (now / 0.5).floor() * 0.5 + 0.5;
            }
            while next_tick <= now {
                for (ch, _w) in feed.tick(next_tick) {
                    ticks.entry(ch).or_default().push(next_tick);
                }
                next_tick += 0.5;
            }
        }
        let ev = s.finish();
        let end_t = s.stream_time_s();
        handle(&ev, end_t, &mut feed, &mut wends, &mut raw_all);
        raw_all.push('\n');

        for (ch, cs) in &chars {
            let close_t = ends.get(ch).copied().unwrap_or(end_t);
            let tk = ticks.get(ch).cloned().unwrap_or_default();
            let qk = q_close.get(ch).cloned().unwrap_or_default();
            let pw = p_words.get(ch).cloned().unwrap_or_default();
            // true words: runs of non-space chars, broken by a space or a new paragraph
            let mut i = 0;
            while i < cs.len() {
                if cs[i].space {
                    i += 1;
                    continue;
                }
                let start = i;
                let mut j = i + 1;
                while j < cs.len() && !cs[j].space && !cs[j].para {
                    j += 1;
                }
                let w = &cs[start..j];
                // the boundary that ends it: a space or a new paragraph (deliveries), else the close
                let e_t = if j < cs.len() { cs[j].deliv } else { close_t };
                let last_of_para = j >= cs.len()
                    || cs[j].para
                    || (cs[j].space && cs.get(j + 1).is_none_or(|n| n.para));
                let n = w.len();
                let dl = w[n - 1].deliv;
                // W
                let lw = e_t - dl;
                // A: complete from max(deliv, stamp + 1.5), unless the boundary comes first
                let a_done = |k: usize| w[k].deliv.max(w[k].stamp + APP_S);
                let la = e_t.min(a_done(n - 1)) - dl;
                let pa = (0..n - 1).any(|k| a_done(k) < w[k + 1].deliv);
                if pa && std::env::var("DBG").is_ok() {
                    let d: Vec<String> = w
                        .iter()
                        .map(|c| format!("s{:.2}/d{:.2}", c.stamp, c.deliv))
                        .collect();
                    println!("PREM {}", d.join(" "));
                }
                // T: the first tick close at or after the delivery of the last char
                let tclose = |from: f64, to: f64| tk.iter().copied().find(|&t| t >= from && t < to);
                let lt = tclose(dl, e_t).unwrap_or(e_t) - dl;
                let pt = (0..n - 1).any(|k| tclose(w[k].deliv, w[k + 1].deliv).is_some());
                // Q: the program now (its closes by status ticks)
                let qclose = |from: f64, to: f64| qk.iter().copied().find(|&t| t >= from && t < to);
                let lq = qclose(dl, e_t).unwrap_or(e_t) - dl;
                let pq = (0..n - 1).any(|k| qclose(w[k].deliv, w[k + 1].deliv).is_some());
                // P: the page now; the first words event that covers the last character's stamp
                let eps = 1e-6;
                let covers = |x: &(f64, f64, f64), t: f64| x.1 - eps <= t && t <= x.2 + eps;
                let sl = w[n - 1].stamp;
                let lp = pw
                    .iter()
                    .filter(|x| covers(x, sl))
                    .map(|x| x.0)
                    .fold(f64::INFINITY, f64::min)
                    .min(e_t.max(dl))
                    - dl;
                // premature: an event covering an earlier character of the word came before its last character
                let pp = pw
                    .iter()
                    .any(|x| x.0 < dl && w[..n - 1].iter().any(|c| covers(x, c.stamp)));
                st.words += 1;
                for (r, l) in [lw, la, lt, lp, lq].into_iter().enumerate() {
                    st.lat[r].push(l);
                    if last_of_para {
                        st.lat_last[r].push(l);
                    }
                }
                if last_of_para {
                    st.last_words += 1;
                }
                st.premature[1] += usize::from(pa);
                st.premature[2] += usize::from(pt);
                st.premature[3] += usize::from(pp);
                st.premature[4] += usize::from(pq);
                i = j;
            }
        }
    }
    let name = format!("{kind} {wpm} WPM {key} {snr:+} dB");
    let mut out = format!("SCEN {name} | words {} last {}", st.words, st.last_words);
    for (r, tag) in ["W", "A", "T", "P", "Q"].iter().enumerate() {
        let mut v = st.lat_last[r].clone();
        let (m, p9) = (pct(&mut v, 0.5), pct(&mut v, 0.9));
        let mut all = st.lat[r].clone();
        let am = pct(&mut all, 0.5);
        out.push_str(&format!(
            " | {tag}: last med {m:.2} p90 {p9:.2} all med {am:.2} premature {}",
            st.premature[r]
        ));
    }
    println!("{out}");
    if std::env::var("RAW").is_ok() {
        println!("{raw_all}");
    }
}
