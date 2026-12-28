//! T67.38r: a callsign at slow keying stands in one row of the text, and the row has its sender, through a whole session on the sound of the
//! simulator (finding 3 of `docs/results/ux-v005-2026-12-27.md`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use serde_json::Value;
use std::path::Path;

/// The sound of `text`, 8 kHz, between `lead_in_s` and `lead_out_s` of noise.
fn sound(text: &str, fist: Fist, lead_in_s: f64, lead_out_s: f64) -> Vec<f32> {
    let sc = Scenario {
        seed: 6738,
        lead_in_s,
        lead_out_s,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist,
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: 12.0,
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
    render(&sc).0
}

/// The rows of a session as the page gets them: the text and the sender of each.
fn rows(mode: &str, decoder: &str, audio: &[f32]) -> Vec<(String, String)> {
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7");
    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        ..Default::default()
    };
    let config =
        format!(r#"{{"mode":"{mode}","max_channels":8,"sample_rate":8000,"decoder":"{decoder}"}}"#);
    let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
    let mut events: Vec<Value> = Vec::new();
    let mut take = |json: String| {
        let v: Value = serde_json::from_str(json.trim()).unwrap();
        events.extend(v.as_array().unwrap().iter().cloned());
    };
    for b in audio.chunks(800) {
        take(s.push_audio(b));
    }
    take(s.finish());
    let mut out: Vec<(f64, String, String)> = Vec::new();
    for e in &events {
        match e["type"].as_str().unwrap() {
            "paragraph" => out.push((e["t_start"].as_f64().unwrap(), String::new(), String::new())),
            "char" => out
                .last_mut()
                .unwrap()
                .1
                .push_str(e["text"].as_str().unwrap()),
            "sender" => {
                let t = e["t_start"].as_f64().unwrap();
                let row = out.iter_mut().find(|r| (r.0 - t).abs() < 1e-9).unwrap();
                row.2 = e["label"].as_str().unwrap().to_string();
            }
            _ => {}
        }
    }
    out.into_iter()
        .map(|(_, text, sender)| (text.trim().to_string(), sender))
        .collect()
}

#[test]
fn a_callsign_at_8_wpm_is_one_row_with_its_sender() {
    let hand = Fist {
        char_gap: 3.6,
        word_gap: 6.5,
        ..Fist::machine(8.0)
    };
    let audio = [
        sound("CQ CQ DE SP9ABC SP9ABC K", hand.clone(), 2.0, 0.5),
        // the other station answers after 4 s
        sound("SP9ABC DE DL1XYZ K", hand, 3.5, 5.0),
    ]
    .concat();
    for decoder in ["neural", "classic"] {
        let got = rows("single", decoder, &audio);
        assert_eq!(got.len(), 2, "{decoder}: {got:?}");
        assert_eq!(got[0].0, "CQ CQ DE SP9ABC SP9ABC K", "{decoder}");
        assert_eq!(got[1].0, "SP9ABC DE DL1XYZ K", "{decoder}");
        assert_eq!(got[0].1, "SP9ABC", "{decoder}");
        assert_eq!(got[1].1, "DL1XYZ", "{decoder}");
    }
}

/// The sender that the program shows for a row: it reads the text of the row.
fn of_text(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    cw_lang::qsonotes::paragraph_sender(&words).unwrap_or_default()
}

#[test]
fn a_slow_callsign_that_the_key_silence_cut_has_the_sender_of_the_program() {
    // a word whose letters are far apart ends by the key silence and goes on: it was kept in two pieces, `SP5X` and `SP5XYZ`
    for (wpm, text, sender) in [
        (6.0, "CQ CQ DE SP5XYZ SP5XYZ K", "SP5XYZ"),
        (8.0, "SP9ABC DE DL1XYZ GM UR RST 579", "DL1XYZ"),
    ] {
        let audio = sound(text, Fist::machine(wpm), 2.0, 5.0);
        let got = rows("single", "neural", &audio);
        for (row, label) in &got {
            assert_eq!(*label, of_text(row), "{got:?}");
        }
        assert!(got.iter().any(|r| r.1 == sender), "{got:?}");
        // the text itself is whole, no word is cut
        let whole: Vec<&str> = got.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(whole.join(" "), text);
    }
}

#[test]
fn the_rows_of_a_slow_station_are_whole_in_the_multi_mode_too() {
    let audio = sound("CQ CQ DE SP9ABC SP9ABC K", Fist::machine(8.0), 2.0, 5.0);
    let got = rows("multi", "neural", &audio);
    let of: Vec<_> = got.iter().filter(|r| r.0.contains("9ABC")).collect();
    assert_eq!(of.len(), 1, "{got:?}");
    assert!(of[0].0.ends_with("DE SP9ABC SP9ABC K"), "{got:?}");
    assert_eq!(of[0].1, "SP9ABC", "{got:?}");
}
