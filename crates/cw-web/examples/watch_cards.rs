//! T67.46d: what the cards of the page show while a scene runs, without a browser: the page's `Session` with the network, the contest context and the
//! second opinion, as the page starts it.
//!
//!   watch_cards <config.json|-> <book file|-> <scene.wav> > <out.jsonl>
//!
//! `config.json` holds keys of the session's configuration that differ from those below. The scene has 8 kHz, 16 bit, one channel. One line comes out
//! each time the cards change: the second of the sound and the JSON of the cards; each decoded character and each callsign of the list has a line too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_web::{parse_config, Assets, Session};
use serde_json::{json, Value};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let read = |p: &str| std::fs::read_to_string(p).unwrap();
    let model = "models/cw-v1-s-v7";
    let lm = read("models/lm-v1.json");
    let assets = Assets {
        model_meta: read(&format!("{model}/model.json")),
        model_stream: std::fs::read(format!("{model}/model-stream.onnx")).unwrap(),
        lm_json: Some(lm.clone()),
        second_lm_json: Some(lm),
        scp: (a[2] != "-").then(|| std::fs::read(&a[2]).unwrap()),
        cty: Some(read("databases/cty.dat")),
        ..Default::default()
    };
    let mut config = json!({"mode": "single", "freq_hz": 600.0, "sample_rate": 8000, "my_call": "SP9ABC", "workspace": "contest",
        "exchange": "RstSerial", "collect_channels": true,
        "context": {"lm_weight": 0.1, "call_bonus": 4.0, "second": true, "profile": {"Contest": {"exchange": "RstSerial"}}}});
    if a[1] != "-" {
        let more: Value = serde_json::from_str(&read(&a[1])).unwrap();
        for (k, v) in more.as_object().unwrap() {
            config[k] = v.clone();
        }
    }
    let mut s = Session::new(&parse_config(&config.to_string()).unwrap(), &assets).unwrap();
    let wav = std::fs::read(&a[3]).unwrap();
    let audio: Vec<f32> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect();
    let mut last = String::new();
    let mut look = |s: &mut Session, events: String, at: f64| {
        let events: Value = serde_json::from_str(&events).unwrap();
        for e in events.as_array().unwrap() {
            if matches!(
                e["type"].as_str().unwrap(),
                "char" | "call" | "revised" | "revision"
            ) {
                println!("{}", json!({"at": at, "event": e}));
            }
        }
        if let Some(cards) = s.take_cards().filter(|c| *c != last) {
            let v: Value = serde_json::from_str(&cards).unwrap();
            println!("{}", json!({"at": at, "cards": v}));
            last = cards;
        }
    };
    for (i, b) in audio.chunks(256).enumerate() {
        let events = s.push_audio(b);
        look(&mut s, events, (i + 1) as f64 * 256.0 / 8000.0);
    }
    let events = s.finish();
    look(&mut s, events, audio.len() as f64 / 8000.0);
}
