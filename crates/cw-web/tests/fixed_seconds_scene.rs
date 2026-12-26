#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The contest demo scene through the whole page session at several speeds with the neural and the classic decoder, with the overs
//! 3.2-3.5 s apart (R5d: over boundaries in fixed seconds): the run station DL1ABC is on the card.
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn assets() -> Assets {
    let d = root().join("models/cw-v1-s-v7");
    Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    }
}

/// The contest demo scene (`examples/web_clips.rs`: same texts, gaps, seeds, SNR) at another speed.
fn scene(wpm: f64) -> Vec<f32> {
    let texts: [(&str, f64); 13] = [
        ("", 0.0),
        ("CQ TEST DL1ABC TEST", 3.5),
        ("OK1ABC", 3.2),
        ("OK1ABC 5NN 14", 3.4),
        ("R 5NN 15 TU", 3.3),
        ("CQ TEST DL1ABC TEST", 3.5),
        ("S52AB", 3.2),
        ("S52AB 5NN 15", 3.4),
        ("TU 5NN 15", 3.3),
        ("CQ TEST DL1ABC TEST", 3.5),
        ("EA3XYZ", 3.2),
        ("EA3XYZ 5NN 14", 3.4),
        ("R 5NN 14 TU", 3.3),
    ];
    let mut out = Vec::new();
    for (i, (text, gap)) in texts.iter().enumerate() {
        let sc = Scenario {
            seed: 20_261_130 + i as u64,
            lead_in_s: 0.0,
            lead_out_s: *gap,
            min_content_s: if i == 0 { 5.0 } else { 0.0 },
            primary: Station {
                text: text.to_string(),
                fist: Fist::machine(if i == 0 { 20.0 } else { wpm }),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db: 14.0,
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
        out.extend(samples);
    }
    out.iter().flat_map(|&x| [x; 6]).collect()
}

/// Decodes the scene at `wpm`; what the exchange card says when its run station is not `DL1ABC`.
fn run_station_missing(decoder: &str, wpm: f64) -> Option<String> {
    let config = format!(
        r#"{{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone","decoder":"{decoder}"}}"#
    );
    let mut s = Session::new(&parse_config(&config).unwrap(), &assets()).unwrap();
    let mut last = String::new();
    for b in scene(wpm).chunks(2048) {
        s.push_audio(b);
        if let Some(c) = s.take_cards() {
            last = c;
        }
    }
    s.finish();
    if let Some(c) = s.take_cards() {
        last = c;
    }
    let v: serde_json::Value = serde_json::from_str(&last).unwrap();
    let x = &v["exchange"];
    (x["run"]["call"] != "DL1ABC").then(|| {
        format!(
            "{decoder} {wpm} WPM: run {} {} caller {}",
            x["run"]["call"], x["run"]["field"], x["caller"]["call"]
        )
    })
}

#[test]
fn the_contest_scene_has_its_run_station_at_14_to_35_wpm() {
    // the word feed ends a word on the key silence of the neural decoder (T38.6), so it keeps `DL1ABC` whole down to
    // 14 WPM; the classic decoder has no key mask and keeps the stamp rule of T21.15, which splits it below 20 WPM
    let neural = [35.0, 30.0, 25.0, 22.0, 20.0, 18.0, 14.0].map(|wpm| ("neural", wpm));
    let classic = [35.0, 30.0, 25.0, 22.0, 20.0].map(|wpm| ("classic", wpm));
    let runs = [&neural[..], &classic[..]].concat();
    // every run is a session of its own: four at a time
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut bad = Vec::new();
        while let Some(&(decoder, wpm)) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
            bad.extend(run_station_missing(decoder, wpm));
        }
        bad
    };
    let bad: Vec<String> = std::thread::scope(|s| {
        let workers = [(); 4].map(|()| s.spawn(worker));
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    assert!(bad.is_empty(), "no run station: {bad:?}");
}

#[test]
fn a_zone_warning_of_the_engine_reaches_the_page_as_one_sign_after_the_hold() {
    // RU5-3, RC6-13: the demo scene has DL1ABC send zone 15 once; the sign is held until the card is sure of the sender and then
    // drawn once (the engine's other readings of a merged transmission are not drawn)
    let config = r#"{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone","decoder":"neural","my_call":"SP9XYZ","context":{"lm_weight":0.1,"call_bonus":4,"profile":{"Contest":{"exchange":"RstZone"}}}}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets()).unwrap();
    let mut signs: Vec<(f64, f64, serde_json::Value)> = Vec::new();
    let collect = |json: &str, now: f64, signs: &mut Vec<(f64, f64, serde_json::Value)>| {
        let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
        for e in v.as_array().into_iter().flatten() {
            if e["type"] == "zone" {
                signs.push((
                    now,
                    e["t_end"].as_f64().unwrap_or(0.0),
                    e["warnings"].clone(),
                ));
            }
        }
    };
    for b in scene(24.0).chunks(2048) {
        let j = s.push_audio(b);
        let now = s.stream_time_s();
        collect(&j, now, &mut signs);
        s.take_cards();
    }
    let j = s.finish();
    collect(&j, s.stream_time_s(), &mut signs);
    assert_eq!(signs.len(), 1, "{signs:?}");
    let (drawn_at, t_end, warnings) = &signs[0];
    assert_eq!(warnings[0]["call"], "DL1ABC");
    assert_eq!(warnings[0]["zone"], 15);
    assert!(
        *drawn_at >= t_end + 3.0 && *drawn_at <= t_end + 4.5,
        "drawn {drawn_at} for a transmission that ended at {t_end}"
    );
}

#[test]
fn the_neural_channel_reports_its_key_silence_and_the_classic_one_does_not() {
    // T38.6: the word feed ends a word on the key silence, which only a decoder with a key mask gives
    for (decoder, expect) in [("neural", true), ("classic", false)] {
        let config = format!(
            r#"{{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone","decoder":"{decoder}"}}"#
        );
        let mut s = Session::new(&parse_config(&config).unwrap(), &assets()).unwrap();
        let mut silences = Vec::new();
        for b in scene(20.0).chunks(2048) {
            s.push_audio(b);
            silences.extend(s.channels().iter().filter_map(|c| c.key_silence_s));
        }
        s.finish();
        assert_eq!(!silences.is_empty(), expect, "{decoder}: {silences:?}");
        // the silence is a time: never negative, and within the scene (a few seconds at most between overs)
        assert!(
            silences.iter().all(|&x| (0.0..=10.0).contains(&x)),
            "{silences:?}"
        );
    }
}
