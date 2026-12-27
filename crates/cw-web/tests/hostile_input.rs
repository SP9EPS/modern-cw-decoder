#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2: everything the page hands to the wasm module (configuration JSON, model,
//! language model, `cty.dat`, SCP bytes, notes and marks, audio) must give an error or a sane
//! value, never a panic. The wasm wrappers are thin; these tests call what they call.

use cw_testkit::hostile;
use cw_web::config::{check_my_call, parse_config, parse_view, MAX_CONFIG_JSON_BYTES};
use cw_web::{Assets, Session, WebConfig, WebDecoder};

fn session() -> Session {
    let cfg = WebConfig {
        decoder: WebDecoder::Classic,
        ..WebConfig::default()
    };
    Session::new(&cfg, &Assets::default()).unwrap()
}

#[test]
fn configuration_json_hostile() {
    let valid = br#"{"sample_rate":12000,"mode":"single","freq_hz":600,"capture_hz":100,"max_channels":4,"my_call":"SP9XYZ","dx_call":"3Y0J","exchange":"RstZone"}"#;
    assert!(parse_config(std::str::from_utf8(valid).unwrap()).is_ok());
    for c in hostile::all_for(valid, 81) {
        let t = String::from_utf8_lossy(&c);
        if let Ok(cfg) = parse_config(&t) {
            // whatever passes the check must start a session without a panic
            let _ = Session::new(&cfg, &Assets::default());
        }
        let _ = parse_view(&t);
    }
    for (k, vals) in [
        (
            "sample_rate",
            ["0", "1", "4294967295", "-1", "1e999", "\"x\""],
        ),
        ("freq_hz", ["0", "-1", "1e308", "1e999", "null", "\"600\""]),
        ("capture_hz", ["0", "-1", "1e308", "1e999", "null", "[]"]),
        (
            "max_channels",
            ["0", "-1", "4294967295", "18446744073709551615", "1.5", "{}"],
        ),
        ("anchor_unix_s", ["-1", "1e308", "1e999", "null", "0", "[]"]),
    ] {
        for v in vals {
            if let Ok(cfg) = parse_config(&format!("{{\"{k}\":{v}}}")) {
                let _ = Session::new(&cfg, &Assets::default());
            }
        }
    }
    // over the size limit: refused before parsing
    let big = format!(
        "{{\"dx_call\":\"{}\"}}",
        hostile::long_line('A', MAX_CONFIG_JSON_BYTES)
    );
    assert!(parse_config(&big).is_err() && parse_view(&big).is_err());
}

#[test]
fn page_text_inputs_hostile() {
    let mut s = session();
    for c in hostile::all_for(b"SP9XYZ", 82).iter().take(400) {
        let t = String::from_utf8_lossy(c);
        let _ = check_my_call(&t);
        let _ = s.set_alert(&t, true, true);
        let _ = s.set_view(&t);
        let _ = s.set_mode(&t);
        let _ = s.edit_note(&t, &t);
        let _ = s.mark(&t, &t);
        let _ = s.mark("note", &t);
    }
    for f in ["rst", "name", "qth", "call", "", "\0"] {
        let _ = s.edit_note(f, &hostile::long_line('x', 1_000_000));
    }
    // a mark longer than the whole journal: the journal stops growing, it does not blow up
    let _ = s.mark("note", &hostile::long_line('x', 25 * 1024 * 1024));
    assert!(s.journal_bytes().len() <= 21 * 1024 * 1024);
    let _ = s.take_cards();
    let _ = s.finish();
}

#[test]
fn audio_hostile() {
    let mut s = session();
    let _ = s.push_audio(&[]);
    let _ = s.push_audio(&[f32::NAN; 5000]);
    let _ = s.push_audio(&[f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, 0.0].repeat(2000));
    let _ = s.push_audio(&vec![1.0e30; 100_000]);
    let _ = s.take_spectrum_rows();
    let _ = s.take_tnc_bytes();
    let _ = s.finish();
    let _ = s.push_audio(&[0.1; 100]); // after finish: no panic
}

#[test]
fn assets_hostile() {
    let tiny = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny");
    let meta = std::fs::read_to_string(tiny.join("model.json")).unwrap();
    let onnx = std::fs::read(tiny.join("model-stream.onnx")).unwrap();
    for c in hostile::all_for(b"{\"version\":1}", 83).iter().take(300) {
        let t = String::from_utf8_lossy(c).into_owned();
        let a = Assets {
            model_meta: t.clone(),
            model_stream: c.clone(),
            lm_json: Some(t.clone()),
            second_lm_json: Some(t.clone()),
            scp: Some(c.clone()),
            cty: Some(t.clone()),
            words: Some(t.clone()),
            abbrev: Some(t),
            ..Default::default()
        };
        let _ = a.word_list();
        let _ = a.model();
        let _ = a.lm();
        let _ = a.second_lm();
        let _ = a.book();
        let _ = a.cty_table();
    }
    let a = Assets {
        model_meta: meta,
        model_stream: hostile::mutations(&onnx, 84, 1).remove(0),
        ..Default::default()
    };
    let _ = a.model();
}

#[test]
fn catalogue_json_from_the_page_hostile() {
    for c in hostile::all_for(br#"{"version":1,"contests":[]}"#, 85)
        .iter()
        .take(300)
    {
        let t = String::from_utf8_lossy(c);
        let _ = cw_web::contests::list_names(&t);
        let _ = cw_web::contests::catalogue_json(&t, &Default::default());
    }
}
