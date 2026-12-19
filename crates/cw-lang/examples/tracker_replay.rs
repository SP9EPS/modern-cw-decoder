//! Replays the characters of a `cw-cli decode --events-out` log through the callsign tracker and
//! prints, per candidate, the final view and the raw words it merged (JSON Lines on stdout).
//!
//! Usage: `cargo run --release -p cw-lang --example tracker_replay -- LOG.jsonl`
//!
//! The channel frequency is the one of the `channel_opened` event (the log has no AFC updates),
//! so the replay can differ from the engine's own `call` events for words near the 50 Hz limit.
//! The last line (`"ev":"summary"`) counts the candidates and tells whether the final texts
//! agree with the last `call` event of every id in the log.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_lang::calltracker::{CallTracker, TrackerConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn tok(s: &str) -> Option<u8> {
    encode(s).ok().and_then(|v| v.first().copied())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: tracker_replay LOG.jsonl")?;
    let text = std::fs::read_to_string(&path)?;
    let mut tracker = CallTracker::new(TrackerConfig::default(), None);
    let mut freqs: BTreeMap<u32, f64> = BTreeMap::new();
    // raw word per candidate id: (word, per-character confidence, time of the word end)
    let mut raw: BTreeMap<u32, Vec<Value>> = BTreeMap::new();
    let mut cur: BTreeMap<u32, (String, Vec<f32>, u32)> = BTreeMap::new();
    let mut logged: BTreeMap<u64, String> = BTreeMap::new();
    let note = |raw: &mut BTreeMap<u32, Vec<Value>>,
                cur: &mut BTreeMap<u32, (String, Vec<f32>, u32)>,
                ch: u32,
                up: Option<cw_lang::calltracker::CallCandidate>,
                t: f64| {
        let w = cur.remove(&ch);
        if let (Some(c), Some((s, confs, _))) = (up, w) {
            raw.entry(c.id)
                .or_default()
                .push(json!({"w": s, "conf": confs, "ch": ch, "t": t}));
        }
    };
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let ch = v["channel"].as_u64().unwrap_or(0) as u32;
        match v["ev"].as_str() {
            Some("channel_opened") => {
                freqs.insert(ch, v["freq_hz"].as_f64().unwrap_or(0.0));
            }
            Some("char") => {
                let t = v["t"].as_f64().unwrap_or(0.0);
                let token = v["tok"].as_u64().unwrap_or(0) as u8;
                let mut d = DecodedChar::new(token, t, v["conf"].as_f64().unwrap_or(0.0) as f32);
                if let Some(a) = v["alt"].as_str().and_then(tok) {
                    d.alt_token = a;
                    d.alt_prob = v["alt_p"].as_f64().unwrap_or(0.0) as f32;
                }
                let f = freqs.get(&ch).copied().unwrap_or(0.0);
                let e = cur.entry(ch).or_default();
                if token != SPACE {
                    e.0.push_str(v["c"].as_str().unwrap_or("?"));
                    e.1.push(d.confidence);
                }
                let up = tracker.push(ch, f, &d);
                if token == SPACE {
                    note(&mut raw, &mut cur, ch, up, t);
                }
            }
            Some("channel_closed") => {
                let up = tracker.end_channel(ch);
                note(&mut raw, &mut cur, ch, up, v["t"].as_f64().unwrap_or(0.0));
                freqs.remove(&ch);
            }
            Some("call") => {
                logged.insert(
                    v["id"].as_u64().unwrap_or(0),
                    v["text"].as_str().unwrap_or("").to_string(),
                );
            }
            _ => {}
        }
    }
    for c in tracker.finish() {
        raw.entry(c.id).or_default();
    }
    let cands = tracker.candidates();
    let mut agree = 0;
    for c in &cands {
        if logged.get(&(c.id as u64)).is_some_and(|t| *t == c.text) {
            agree += 1;
        }
        println!(
            "{}",
            json!({"ev":"cand","id":c.id,"text":c.text,"seen":c.seen,"min_conf":c.min_conf,
                   "mean_conf":c.mean_conf,"agree":c.agree,"pos_conf":c.pos_conf,"t_first":c.t_first,"fmin":c.freq_min_hz,
                   "fmax":c.freq_max_hz,"alts":c.alts,"raw":raw.get(&c.id)})
        );
    }
    println!(
        "{}",
        json!({"ev":"summary","candidates":cands.len(),"logged":logged.len(),"same_text_as_log":agree})
    );
    Ok(())
}
