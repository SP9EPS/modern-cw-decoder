//! Diagnostic: runs a WAV (8 kHz) through a web `Session` and prints every event and the last
//! cards JSON. `cargo run --release -p cw-web --example scene_diag -- <model dir> <wav> <chunk> <mode> [workspace]`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_web::{parse_config, Assets, Session};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (model, wav, chunk, mode) = (&a[1], &a[2], a[3].parse::<usize>().unwrap(), &a[4]);
    let ws = a.get(5).map_or("ragchew", |s| s.as_str());
    let d = Path::new(model);
    let assets = Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string("databases/cty.dat").unwrap()),
        ..Default::default()
    };
    let config = format!(r#"{{"mode":"{mode}","anchor_unix_s":1700000000,"workspace":"{ws}"}}"#);
    let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
    let (audio, rate) = cw_engine::wav::read_wav(Path::new(wav)).unwrap();
    assert_eq!(rate, 8000);
    let up: Vec<f32> = audio.iter().flat_map(|&x| [x; 6]).collect();
    let mut last = String::new();
    for b in up.chunks(chunk) {
        let ev = s.push_audio(b);
        println!("EV {ev}");
        println!("AT {:.3}", s.stream_time_s());
        if let Some(c) = s.take_cards() {
            let v: serde_json::Value = serde_json::from_str(&c).unwrap();
            println!(
                "NOTES {:.3} {}",
                s.stream_time_s(),
                v["notes"]["line"].as_str().unwrap_or("")
            );
            last = c;
        }
    }
    println!("EV {}", s.finish());
    if let Some(c) = s.take_cards() {
        last = c;
    }
    println!("CARDS {last}");
}
