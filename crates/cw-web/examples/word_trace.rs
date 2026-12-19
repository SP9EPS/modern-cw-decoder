//! Trace of the word feed for offline replay (T38.6): runs 8 kHz WAV
//! files through a web `Session` in blocks of `chunk` samples at 48 kHz (as the page), and writes for
//! each file a JSON trace `<out dir>/<stem>.json`:
//! `{"file", "decoder", "run", "blocks": [{"now": <stream time at the end of the block>, "ev": [...], "k": [[channel, key silence s]]}]}`
//! where `ev` holds, in the order the session delivers them, `["c", channel, text, time_s, conf]` for a
//! decoded character and `["x", channel]` for a closed channel. `run` is the card's run station.
//! The tick grid of the session (every 0.5 s after each block) is not in the trace: the replay makes it.
//!
//! `cargo run --release -p cw-web --example word_trace -- <model dir> <neural|classic> <chunk> <out dir> <wav>...`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_web::{parse_config, Assets, Session};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (model, decoder) = (&a[1], &a[2]);
    let chunk: usize = a[3].parse().unwrap();
    let out_dir = Path::new(&a[4]);
    let d = Path::new(model);
    let assets = Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string("databases/cty.dat").unwrap()),
        lm_json: Some(std::fs::read_to_string("models/lm-v1.json").unwrap()),
        ..Default::default()
    };
    let config = format!(
        r#"{{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone","decoder":"{decoder}"}}"#
    );
    for wav in &a[5..] {
        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        let (audio, rate) = cw_engine::wav::read_wav(Path::new(wav)).unwrap();
        assert_eq!(rate, 8000);
        let up: Vec<f32> = audio.iter().flat_map(|&x| [x; 6]).collect();
        let mut blocks: Vec<serde_json::Value> = Vec::new();
        let mut last_cards = String::new();
        for b in up.chunks(chunk) {
            let ev = s.push_audio(b);
            let now = s.stream_time_s();
            blocks.push(serde_json::json!({"now": now, "ev": events(&ev), "k": keys(&s)}));
            if let Some(c) = s.take_cards() {
                last_cards = c;
            }
        }
        let ev = s.finish();
        blocks
            .push(serde_json::json!({"now": s.stream_time_s(), "ev": events(&ev), "k": keys(&s)}));
        if let Some(c) = s.take_cards() {
            last_cards = c;
        }
        let v: serde_json::Value = serde_json::from_str(&last_cards).unwrap();
        let run = v["exchange"]["run"]["call"]
            .as_str()
            .unwrap_or("-")
            .to_string();
        let stem = Path::new(wav)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let trace = serde_json::json!({"file": wav, "decoder": decoder, "chunk": chunk,
            "run": run, "blocks": blocks});
        std::fs::write(
            out_dir.join(format!("{stem}.json")),
            serde_json::to_string(&trace).unwrap(),
        )
        .unwrap();
        // the exchange of the card (the run station, the caller and the sender), for diagnosis
        eprintln!("EXCH {wav} {}", v["exchange"]);
        println!("TRACE {wav} run={run}");
    }
}

/// The key silence of every open channel that has a key mask: `[channel, seconds]`.
fn keys(s: &Session) -> Vec<serde_json::Value> {
    s.channels()
        .iter()
        .filter_map(|c| c.key_silence_s.map(|k| serde_json::json!([c.channel, k])))
        .collect()
}

/// The character and closed-channel events of one block, in order (`["c", ch, text, time_s, conf]`,
/// `["x", ch]`).
fn events(json: &str) -> Vec<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).unwrap();
    let mut out = Vec::new();
    for e in v.as_array().unwrap() {
        match e["type"].as_str() {
            Some("char") => out.push(serde_json::json!([
                "c",
                e["channel"],
                e["text"],
                e["time_s"],
                e["conf"]
            ])),
            Some("closed") => out.push(serde_json::json!(["x", e["channel"]])),
            _ => {}
        }
    }
    out
}
