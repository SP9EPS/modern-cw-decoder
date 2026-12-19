//! Measurement of the signal-strength thresholds S5 and S10 of the "Stations" card (T49.8; rule and procedure of the entry of
//! 2026-12-14 in `docs/QUESTIONS.md`). One simulated station per clip (AWGN, SNR of the 2500 Hz band from `--snrs`), decoded by the
//! neural model through a web `Session`, with the same settings as the program uses in the Learn area. Per clip: the CER of the
//! channel that carried the most characters (spaces ignored on neither side), and `snr_db` of that channel read from `ChannelInfo`
//! (median over the polls once the channel has `WPM_MIN_CHARS` characters, as the card shows a reading from then on).
//!
//! `cargo run --release -p cw-web --example grade_thresholds -- <model dir> <multi|single> <machine|hand> <wpm> <first seed> <clips> <snr dB>...`
//! Output: one `CLIP` line per clip and one `POINT` line per SNR (`n`, clips with a channel, median `snr_db`, median CER, mean CER).
//! `hand` takes the keying of the clip from paddle, bug and straight key in turn (`seed % 3`). Library code is not touched.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_core::score::CerAccum;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::textgen::gen_text_for_duration;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Letters and digits a channel has reported before the card shows a reading (`cw_engine::engine::WPM_MIN_CHARS`).
const WPM_MIN_CHARS: usize = 3;
/// A clip has at least this much keying (seconds): long enough for the median of `snr_db` to settle.
const MIN_S: f64 = 20.0;
/// ... and at most this much.
const MAX_S: f64 = 30.0;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    })
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 8 {
        panic!("usage: grade_thresholds <model dir> <multi|single> <machine|hand> <wpm> <first seed> <clips> <snr dB>...");
    }
    let model = Path::new(&a[1]);
    let mode = match a[2].as_str() {
        m @ ("multi" | "single") => m,
        other => panic!("mode: multi or single, not {other}"),
    };
    let hand = match a[3].as_str() {
        "machine" => false,
        "hand" => true,
        other => panic!("key: machine or hand, not {other}"),
    };
    let wpm: f64 = a[4].parse().unwrap();
    let first: u64 = a[5].parse().unwrap();
    let clips: u64 = a[6].parse().unwrap();
    let snrs: Vec<f64> = a[7..].iter().map(|s| s.parse().unwrap()).collect();

    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    let config = format!(
        r#"{{"mode":"{mode}","max_channels":8,"anchor_unix_s":1700000000,"decoder":"neural"}}"#
    );

    for &snr in &snrs {
        let mut cers: Vec<f64> = Vec::new();
        let mut snr_dbs: Vec<f64> = Vec::new();
        let mut with_channel = 0usize;
        for k in 0..clips {
            // the same texts, keying and noise for every SNR of one clip number: only the level differs
            let seed = first + k;
            let mut rng = Rng::from_seed(seed);
            let fist = if hand {
                let kind =
                    [FistKind::Paddle, FistKind::Bug, FistKind::Straight][(seed % 3) as usize];
                sample_fist(kind, wpm, &mut rng)
            } else {
                Fist::machine(wpm)
            };
            let msg = gen_text_for_duration(&[1.0; 8], wpm, MIN_S, MAX_S, &mut rng);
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
            let audio: Vec<f32> = samples.iter().flat_map(|&x| [x; 6]).collect();

            let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
            // characters per channel, in the order of the events
            let mut text: BTreeMap<u64, String> = BTreeMap::new();
            // `snr_db` readings per channel, taken after every block once the channel has a speed reading
            let mut reads: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
            let take = |ev: &str, text: &mut BTreeMap<u64, String>| {
                let v: serde_json::Value = serde_json::from_str(ev).unwrap();
                for e in v.as_array().unwrap() {
                    if e["type"].as_str() == Some("char") {
                        let ch = e["channel"].as_u64().unwrap();
                        text.entry(ch)
                            .or_default()
                            .push_str(e["text"].as_str().unwrap());
                    }
                }
            };
            for b in audio.chunks(2048) {
                let ev = s.push_audio(b);
                take(ev.trim(), &mut text);
                for c in s.channels() {
                    let n = text
                        .get(&u64::from(c.channel))
                        .map_or(0, |t| t.chars().filter(|c| *c != ' ').count());
                    if n >= WPM_MIN_CHARS {
                        if let Some(db) = c.snr_db {
                            reads
                                .entry(u64::from(c.channel))
                                .or_default()
                                .push(f64::from(db));
                        }
                    }
                }
            }
            let ev = s.finish();
            take(ev.trim(), &mut text);

            // the channel that carried the most characters
            let main = text
                .iter()
                .max_by_key(|(_, t)| t.chars().filter(|c| *c != ' ').count())
                .map(|(k, _)| *k);
            let hyp = main.and_then(|k| text.get(&k)).cloned().unwrap_or_default();
            let mut acc = CerAccum::default();
            acc.add_no_space(&msg.text, &hyp);
            let cer = acc.cer();
            let med = main.and_then(|k| reads.get_mut(&k)).and_then(|r| median(r));
            if main.is_some() {
                with_channel += 1;
            }
            if let Some(m) = med {
                snr_dbs.push(m);
            }
            cers.push(cer);
            println!(
                "CLIP key={} wpm={wpm} sim_snr={snr} seed={seed} cer={cer:.4} snr_db={} channels={} reads={}",
                a[3],
                med.map_or("-".to_string(), |m| format!("{m:.2}")),
                text.len(),
                main.and_then(|k| reads.get(&k)).map_or(0, Vec::len),
            );
        }
        let mean = cers.iter().sum::<f64>() / cers.len().max(1) as f64;
        let med_cer = median(&mut cers.clone()).unwrap_or(f64::NAN);
        let med_snr = median(&mut snr_dbs);
        println!(
            "POINT mode={mode} key={} wpm={wpm} sim_snr={snr} n={clips} with_channel={with_channel} with_snr_db={} median_snr_db={} median_cer={med_cer:.4} mean_cer={mean:.4}",
            a[3],
            snr_dbs.len(),
            med_snr.map_or("-".to_string(), |m| format!("{m:.2}")),
        );
    }
}
