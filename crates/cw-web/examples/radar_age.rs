//! Measurement of the age of the reading of a station while it keys (T50.1; procedure and thresholds in the entry of 2026-12-15 in
//! `docs/QUESTIONS.md`, "T50.1 i T50.2: pomiar bazowy i progi przed kodem"). One simulated station per clip, decoded through a web
//! `Session` exactly as the page and the program run it. For every block of audio fed, while the station is between its first and its
//! last character, the age of its reading is `stream time - time of its newest non-space character`; the latency of a character is the
//! stream time of the call that delivered it minus its own time. The Radar calls a row "live" while its age stays below a threshold,
//! so the threshold must not be crossed by a station that is still sending.
//!
//! `cargo run --release -p cw-web --example radar_age -- <model dir> cw <machine|hand> <wpm> <first seed> <clips> <snr dB>`
//! `cargo run --release -p cw-web --example radar_age -- <model dir> rtty - 45.45 <first seed> <clips> <snr dB>`
//! Output: one `CLIP` line per clip and one `POINT` line (`n`, characters, the quantiles of the age and of the latency, seconds).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rtty::{render as render_rtty, RttyScenario};
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::textgen::gen_text_for_duration;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[(((v.len() - 1) as f64) * q).round() as usize]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 8 {
        panic!("usage: radar_age <model dir> <cw|rtty> <machine|hand|-> <wpm|baud> <first seed> <clips> <snr dB>");
    }
    let model = Path::new(&a[1]);
    let rtty = a[2] == "rtty";
    let hand = a[3] == "hand";
    let rate: f64 = a[4].parse().unwrap();
    let first: u64 = a[5].parse().unwrap();
    let clips: u64 = a[6].parse().unwrap();
    let snr: f64 = a[7].parse().unwrap();

    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    let config = if rtty {
        r#"{"decoder":"rtty","sample_rate":8000,"anchor_unix_s":1700000000}"#.to_string()
    } else {
        r#"{"mode":"multi","max_channels":8,"anchor_unix_s":1700000000,"decoder":"neural"}"#
            .to_string()
    };

    let mut ages: Vec<f64> = Vec::new();
    let mut lats: Vec<f64> = Vec::new();
    let mut total_chars = 0usize;
    for k in 0..clips {
        let seed = first + k;
        let mut rng = Rng::from_seed(seed);
        let (audio, step): (Vec<f32>, usize) = if rtty {
            let text = "CQ TEST DL1ABC DL1ABC TEST\r\nSP9XYZ\r\nSP9XYZ 599 15 15 DL1ABC\r\nDL1ABC 599 14 14\r\nTU DL1ABC\r\n";
            let mut sc = RttyScenario::clean(text, seed);
            sc.snr_db = Some(snr);
            sc.tx.crlf = true;
            sc.tx.lead_s = 1.0;
            sc.tx.tail_s = 1.0;
            (render_rtty(&sc).unwrap().0, 2048)
        } else {
            let fist = if hand {
                let kind =
                    [FistKind::Paddle, FistKind::Bug, FistKind::Straight][(seed % 3) as usize];
                sample_fist(kind, rate, &mut rng)
            } else {
                Fist::machine(rate)
            };
            let msg = gen_text_for_duration(&[1.0; 8], rate, 20.0, 30.0, &mut rng);
            let sc = Scenario {
                seed,
                lead_in_s: 1.0,
                lead_out_s: 2.0,
                min_content_s: 0.0,
                primary: Station {
                    text: msg.text.clone(),
                    fist,
                    tx: TxParams::clean(600.0),
                    fading: Fading::None,
                },
                callsigns: msg.callsigns.clone(),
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
            (samples.iter().flat_map(|&x| [x; 6]).collect(), 2048)
        };

        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        // per channel: the times of its non-space characters, and the stream time at which each was delivered
        let mut chars: BTreeMap<u64, Vec<(f64, f64)>> = BTreeMap::new();
        // (stream time of the poll, channel -> newest character time known at the poll)
        let mut polls: Vec<(f64, BTreeMap<u64, f64>)> = Vec::new();
        let mut newest: BTreeMap<u64, f64> = BTreeMap::new();
        let take = |ev: &str,
                    now: f64,
                    chars: &mut BTreeMap<u64, Vec<(f64, f64)>>,
                    newest: &mut BTreeMap<u64, f64>| {
            let v: serde_json::Value = serde_json::from_str(ev).unwrap();
            for e in v.as_array().unwrap() {
                if e["type"].as_str() == Some("char") && e["text"].as_str() != Some(" ") {
                    let ch = e["channel"].as_u64().unwrap();
                    let t = e["time_s"].as_f64().unwrap();
                    chars.entry(ch).or_default().push((t, now));
                    let n = newest.entry(ch).or_insert(f64::NEG_INFINITY);
                    *n = n.max(t);
                }
            }
        };
        for b in audio.chunks(step) {
            let ev = s.push_audio(b);
            let now = s.stream_time_s();
            take(ev.trim(), now, &mut chars, &mut newest);
            polls.push((now, newest.clone()));
        }
        let now = s.stream_time_s();
        let ev = s.finish();
        take(ev.trim(), now, &mut chars, &mut newest);

        let Some((main, list)) = chars.iter().max_by_key(|(_, v)| v.len()) else {
            println!("CLIP seed={seed} no channel");
            continue;
        };
        let (t_first, t_last) = (list[0].0, list[list.len() - 1].0);
        total_chars += list.len();
        let mut clip_ages = Vec::new();
        for (now, known) in &polls {
            if *now < t_first || *now > t_last {
                continue;
            }
            if let Some(t) = known.get(main) {
                clip_ages.push(now - t);
            }
        }
        for (t, delivered) in list {
            lats.push(delivered - t);
        }
        println!(
            "CLIP seed={seed} chars={} span={:.1}-{:.1} max_age={:.2}",
            list.len(),
            t_first,
            t_last,
            clip_ages.iter().cloned().fold(0.0, f64::max)
        );
        ages.extend(clip_ages);
    }
    let q = |v: &mut Vec<f64>, p: f64| quantile(v, p);
    println!(
        "POINT kind={} key={} rate={rate} snr={snr} n={clips} chars={total_chars} polls={} age_p50={:.2} age_p95={:.2} age_p99={:.2} age_max={:.2} lat_p50={:.2} lat_p99={:.2} lat_max={:.2}",
        a[2],
        a[3],
        ages.len(),
        q(&mut ages, 0.5),
        q(&mut ages, 0.95),
        q(&mut ages, 0.99),
        q(&mut ages, 1.0),
        q(&mut lats, 0.5),
        q(&mut lats, 0.99),
        q(&mut lats, 1.0),
    );
}
