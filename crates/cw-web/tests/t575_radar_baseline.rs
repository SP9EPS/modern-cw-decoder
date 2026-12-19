#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T57.5 baseline (T63.2 stage 1): the Radar row in the mode "Jeden" (one channel, `"mode":"fixed"`) on the contest scene of the
//! exploratory report (`testdata/web/scene-contest-8k.wav`: DL1ABC runs and calls CQ, OK1ABC and S52AB answer, all on one pitch).
//!
//! The scene is played through a session of the Contest; after every chunk of audio the Radar row and the exchange card are
//! read (the JSON the page gets) and these are counted, in time (one sample per chunk of 2048 samples at 48 kHz, 42,7 ms):
//!
//! * the leading station of the row (`call.text`) against the CQ-calling station of the scene (DL1ABC), and the same for the card
//!   (`exchange.run.call`);
//! * the tail of the rows with no recognised phase (`phase` is null): the share with no space in the tail, and the share whose tail
//!   carries two or more of the callsigns of the scene (text of several transmissions glued together).
//!
//! After the fix of T57.5 the test asserts the thresholds R1 and R2 of `docs/QUESTIONS.md` (entry "T63.2 etap 1: baza i progi", approved
//! 2026-12-16); the baseline of the old code was 64,1 % wrong leading stations (30,6 % in the CQ rows) and 552 / 552 spaceless tails of
//! which 491 glued. `T575_PRINT=1 cargo test -p cw-web --test t575_radar_baseline -- --nocapture` prints the numbers.

use cw_web::{parse_config, Assets, Session};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn assets() -> Assets {
    let d = root().join("models/cw-v1-s-v6");
    Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    }
}

fn scene(name: &str) -> Vec<f32> {
    let (a, rate) = cw_engine::wav::read_wav(&root().join("testdata/web").join(name)).unwrap();
    assert_eq!(rate, 8000);
    a.iter().flat_map(|&x| [x; 6]).collect()
}

/// What the run counted.
#[derive(Debug, Default)]
struct Stats {
    /// Samples with a row that names a station.
    row_with_call: u32,
    /// ... of which the station is not the CQ station of the scene.
    row_wrong_call: u32,
    /// Samples with an exchange card that names its run station.
    card_with_run: u32,
    /// ... of which it is not the CQ station of the scene.
    card_wrong_run: u32,
    /// Samples with a row without a phase and a tail of at least 6 characters.
    plain_rows: u32,
    /// ... of which the tail has no space.
    plain_spaceless: u32,
    /// ... of which the tail carries two or more of the callsigns of the scene.
    plain_glued: u32,
    /// Samples with a row that has a phase and a tail of at least 6 characters, and how many of these tails carry two callsigns.
    phased_rows: u32,
    phased_glued: u32,
    /// Samples with a row that has a phase, and how many of them are a CQ whose row names a station that is not DL1ABC.
    cq_rows: u32,
    cq_rows_wrong_call: u32,
    /// The wrong stations the rows named, with how many samples each.
    wrong_names: std::collections::BTreeMap<String, u32>,
}

const CALLS: [&str; 3] = ["DL1ABC", "OK1ABC", "S52AB"];

fn carries_two(tail: &str) -> bool {
    CALLS.iter().filter(|c| tail.contains(**c)).count() >= 2
}

fn measure() -> (Stats, usize) {
    let config =
        r#"{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone"}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets()).unwrap();
    let mut row: Option<serde_json::Value> = None;
    let mut run_call: Option<String> = None;
    let mut st = Stats::default();
    let mut samples = 0usize;
    for b in scene("scene-contest-8k.wav").chunks(2048) {
        s.push_audio(b);
        if let Some(j) = s.take_radar() {
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            row = v["rows"].as_array().and_then(|r| r.first()).cloned();
        }
        if let Some(j) = s.take_cards() {
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            run_call = v["exchange"]["run"]["call"].as_str().map(str::to_string);
        }
        samples += 1;
        if let Some(c) = &run_call {
            st.card_with_run += 1;
            st.card_wrong_run += u32::from(c != "DL1ABC");
        }
        let Some(r) = &row else { continue };
        let tail = r["tail"].as_str().unwrap_or("");
        let has_phase = !r["phase"].is_null();
        if let Some(t) = r["call"]["text"].as_str() {
            st.row_with_call += 1;
            if t != "DL1ABC" {
                st.row_wrong_call += 1;
                *st.wrong_names.entry(t.to_string()).or_default() += 1;
            }
            if r["phase"]["kind"] == "cq" {
                st.cq_rows += 1;
                st.cq_rows_wrong_call += u32::from(t != "DL1ABC");
            }
        }
        if tail.chars().count() >= 6 {
            if has_phase {
                st.phased_rows += 1;
                st.phased_glued += u32::from(carries_two(tail));
            } else {
                st.plain_rows += 1;
                st.plain_spaceless += u32::from(!tail.contains(' '));
                st.plain_glued += u32::from(carries_two(tail));
            }
        }
    }
    (st, samples)
}

/// Thresholds R1 and R2 of the fix of T57.5: the row names the leading station of the card (at most 5 % of the samples differ, also in
/// the CQ rows), and the tail of a row without a phase has words apart and does not glue transmissions (at most 5 % of the samples
/// with a tail of 6 or more characters carry two callsigns of the scene).
#[test]
fn thresholds_r1_and_r2_of_the_t575_fix() {
    let (st, samples) = measure();
    if std::env::var("T575_PRINT").is_ok() {
        println!("samples {samples}");
        println!("{st:#?}");
        let pct = |a: u32, b: u32| {
            if b == 0 {
                0.0
            } else {
                100.0 * f64::from(a) / f64::from(b)
            }
        };
        println!(
            "row wrong leading station: {} / {} = {:.1} %",
            st.row_wrong_call,
            st.row_with_call,
            pct(st.row_wrong_call, st.row_with_call)
        );
        println!(
            "card wrong run station:    {} / {} = {:.1} %",
            st.card_wrong_run,
            st.card_with_run,
            pct(st.card_wrong_run, st.card_with_run)
        );
        println!(
            "CQ rows naming another station: {} / {} = {:.1} %",
            st.cq_rows_wrong_call,
            st.cq_rows,
            pct(st.cq_rows_wrong_call, st.cq_rows)
        );
        println!(
            "rows without a phase, tail >= 6: {} (spaceless {}, glued {}); rows with a phase: {} (glued {})",
            st.plain_rows, st.plain_spaceless, st.plain_glued, st.phased_rows, st.phased_glued
        );
    }
    assert!(st.row_with_call > 100, "the scene gave no rows: {st:?}");
    // R1: the leading station of the row is the one of the card
    assert!(st.row_wrong_call * 100 <= st.row_with_call * 5, "R1 {st:?}");
    assert!(st.cq_rows > 100, "{st:?}");
    assert!(
        st.cq_rows_wrong_call * 100 <= st.cq_rows * 5,
        "R1 CQ {st:?}"
    );
    // the card names the run station right (as before)
    assert_eq!(st.card_wrong_run, 0, "{st:?}");
    // R2: no tail of a row holds the text of two transmissions
    assert!(st.plain_rows > 0, "{st:?}");
    assert!(st.plain_glued * 100 <= st.plain_rows * 5, "R2 {st:?}");
    assert!(
        st.phased_glued * 100 <= st.phased_rows * 5,
        "R2 phased {st:?}"
    );
}
