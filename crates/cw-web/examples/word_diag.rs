//! Diagnostic of the word feed (T21.15): runs 8 kHz WAV files through a web `Session` and, for
//! each file, prints the `their_call` note, the raw transcript, the words that `ChannelWords`
//! delivers (replicating the stream ticks of the session: every 0.5 s of stream time, after the
//! events of a block) and, for every word closed by a tick, the time from the delivery of its
//! last character to the tick. Library code is not touched.
//!
//! `cargo run --release -p cw-web --example word_diag -- <model dir> <chunk> <mode> <wav>...`
//! Output per file: `FILE <name>`, `CALL <their_call>`, `RAW <transcript>`, `WORDS <w>|<w>|...`,
//! `TICKCLOSED <text>@<latency s>;...`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_lang::wordfeed::ChannelWords;
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default)]
struct St {
    feed: ChannelWords,
    raw: String,
    words: Vec<String>,
    /// Stream time of the block that delivered the latest character of a channel.
    delivered: BTreeMap<u32, f64>,
}

impl St {
    /// Takes the events JSON of one block (`now`: stream time at its end).
    fn events(&mut self, ev: &str, now: f64) {
        let v: serde_json::Value = serde_json::from_str(ev).unwrap();
        for e in v.as_array().unwrap() {
            match e["type"].as_str() {
                Some("char") => {
                    let ch = e["channel"].as_u64().unwrap() as u32;
                    let text = e["text"].as_str().unwrap();
                    self.raw.push_str(text);
                    let tok = if text == " " {
                        SPACE
                    } else {
                        encode(text).unwrap()[0]
                    };
                    let conf = e["conf"].as_f64().unwrap() as f32;
                    let c = DecodedChar::new(tok, e["time_s"].as_f64().unwrap(), conf);
                    self.delivered.insert(ch, now);
                    let done = self.feed.push(ch, &c);
                    self.words.extend(done.into_iter().map(|w| w.text));
                }
                Some("closed") => {
                    let ch = e["channel"].as_u64().unwrap() as u32;
                    let w = self.feed.end_channel(ch);
                    self.words.extend(w.map(|w| w.text));
                }
                _ => {}
            }
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (model, chunk, mode) = (&a[1], a[2].parse::<usize>().unwrap(), &a[3]);
    let d = Path::new(model);
    let assets = Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string("databases/cty.dat").unwrap()),
        ..Default::default()
    };
    let config = format!(r#"{{"mode":"{mode}","anchor_unix_s":1700000000,"workspace":"ragchew"}}"#);
    for wav in &a[4..] {
        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        let (audio, rate) = cw_engine::wav::read_wav(Path::new(wav)).unwrap();
        assert_eq!(rate, 8000);
        let up: Vec<f32> = audio.iter().flat_map(|&x| [x; 6]).collect();
        let mut st = St::default();
        let mut tickc = Vec::<String>::new();
        let mut next_tick = 0.5;
        let mut last_cards = String::new();
        for b in up.chunks(chunk) {
            let ev = s.push_audio(b);
            let now = s.stream_time_s();
            st.events(ev.trim(), now);
            for c in s.channels() {
                st.feed.set_key_silence(c.channel, c.key_silence_s);
            }
            while next_tick <= now {
                for (ch, w) in st.feed.tick(next_tick) {
                    let at = st.delivered.get(&ch).copied().unwrap_or(0.0);
                    tickc.push(format!("{}@{:.3}", w.text, next_tick - at));
                    st.words.push(w.text);
                }
                next_tick += 0.5;
            }
            if let Some(c) = s.take_cards() {
                last_cards = c;
            }
        }
        let ev = s.finish();
        st.events(ev.trim(), s.stream_time_s());
        if let Some(c) = s.take_cards() {
            last_cards = c;
        }
        let v: serde_json::Value = serde_json::from_str(&last_cards).unwrap();
        let call = v["notes"]["fields"]
            .as_array()
            .and_then(|f| f.iter().find(|x| x["id"] == "their_call"))
            .and_then(|x| x["value"].as_str())
            .unwrap_or("");
        println!("FILE {wav}");
        println!("CALL {call}");
        println!("RAW {}", st.raw);
        println!("WORDS {}", st.words.join("|"));
        println!("TICKCLOSED {}", tickc.join(";"));
    }
}
