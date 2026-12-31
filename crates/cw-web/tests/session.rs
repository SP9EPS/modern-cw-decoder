#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Session tests (T13.6): the session gives what the engine gives, whatever the block size.

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_engine::text_sink::{finish_line, write_event, write_tick};
use cw_engine::{
    AsciiLineSink, DecoderKind, Engine, EngineConfig, EngineEvent, Mode as EngineMode,
};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{parse_config, peak_dbfs, Assets, Session, WebError};
use std::path::{Path, PathBuf};

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A clean 8 kHz CW clip, repeated sample by sample to 48 kHz.
fn clip48k() -> Vec<f32> {
    clip48k_text(TEXT, 20.0)
}

fn clip48k_text(text: &str, wpm: f64) -> Vec<f32> {
    clip48k_at(text, wpm, 600.0)
}

/// Like [`clip48k_text`], the tone at `tone_hz`.
fn clip48k_at(text: &str, wpm: f64, tone_hz: f64) -> Vec<f32> {
    clip8k_at(text, wpm, tone_hz)
        .iter()
        .flat_map(|&x| [x; 6])
        .collect()
}

/// The same clip at its own rate, 8 kHz (a file of the page is played at its rate, UX38b-6).
fn clip8k_at(text: &str, wpm: f64, tone_hz: f64) -> Vec<f32> {
    clip8k_in_noise(text, wpm, tone_hz, 15.0)
}

/// Like [`clip8k_at`] with another signal-to-noise ratio (dB).
fn clip8k_in_noise(text: &str, wpm: f64, tone_hz: f64, snr_db: f64) -> Vec<f32> {
    let sc = Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(tone_hz),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (audio, _) = render(&sc);
    audio
}

fn model_assets(dir: &str) -> Assets {
    let d = root().join(dir);
    Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        ..Default::default()
    }
}

/// Events (as JSON, one array per call joined) and TNC bytes of a session over `audio`.
fn run_session(
    config: &str,
    assets: &Assets,
    audio: &[f32],
    block: usize,
) -> (Vec<String>, Vec<u8>) {
    let mut s = Session::new(&parse_config(config).unwrap(), assets).unwrap();
    let (mut json, mut bytes) = (Vec::new(), Vec::new());
    for b in audio.chunks(block) {
        json.push(s.push_audio(b));
        bytes.extend(s.take_tnc_bytes());
    }
    json.push(s.finish());
    bytes.extend(s.take_tnc_bytes());
    (json, bytes)
}

/// Every event object in the arrays, in order.
fn objects(arrays: &[String]) -> Vec<serde_json::Value> {
    arrays
        .iter()
        .flat_map(|a| serde_json::from_str::<Vec<serde_json::Value>>(a).unwrap())
        .collect()
}

fn text_of(objs: &[serde_json::Value]) -> String {
    objs.iter()
        .filter(|o| o["type"] == "char")
        .map(|o| o["text"].as_str().unwrap())
        .collect()
}

fn engine_chars(rate: u32, decoder: DecoderKind, audio: &[f32]) -> (Vec<DecodedChar>, Vec<u8>) {
    engine_chars_with(rate, decoder, None, audio)
}

fn engine_chars_with(
    rate: u32,
    decoder: DecoderKind,
    rtty: Option<cw_rtty::RttyConfig>,
    audio: &[f32],
) -> (Vec<DecodedChar>, Vec<u8>) {
    let mut e = Engine::new(EngineConfig {
        rtty,
        sample_rate: rate,
        mode: EngineMode::Fixed { freq_hz: 600.0 },
        decoder,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut ev: Vec<EngineEvent> = Vec::new();
    let (mut sink, mut bytes) = (AsciiLineSink::new(), Vec::new());
    for b in audio.chunks(2048) {
        let from = ev.len();
        e.push_audio(b, &mut ev);
        for x in &ev[from..] {
            write_event(&mut sink, x, &mut bytes).unwrap();
        }
        write_tick(&mut sink, e.stream_time_s(), &mut bytes).unwrap();
    }
    let from = ev.len();
    e.finish(&mut ev);
    for x in &ev[from..] {
        write_event(&mut sink, x, &mut bytes).unwrap();
    }
    finish_line(&mut sink, &mut bytes).unwrap();
    let chars = ev
        .into_iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch),
            _ => None,
        })
        .collect();
    (chars, bytes)
}

#[test]
fn the_session_gives_the_text_and_tnc_bytes_of_the_engine_for_any_block_size() {
    let audio = clip48k();
    let assets = model_assets("models/cw-v1-s-v7");
    let model_dir = root().join("models/cw-v1-s-v7");
    let (chars, engine_bytes) = engine_chars(48_000, DecoderKind::Neural { model_dir }, &audio);
    let want = chars_to_string(&chars);
    assert!(want.contains("SP9ABC"), "the clip must decode: {want:?}");
    let config = r#"{"sample_rate":48000,"mode":"fixed","freq_hz":600}"#;
    let mut reference: Option<Vec<serde_json::Value>> = None;
    for block in [1usize, 128, 2048] {
        let (json, bytes) = run_session(config, &assets, &audio, block);
        let objs = objects(&json);
        assert_eq!(text_of(&objs), want, "block {block}");
        assert_eq!(bytes, engine_bytes, "TNC bytes, block {block}");
        match &reference {
            None => reference = Some(objs),
            Some(r) => assert_eq!(&objs, r, "events of block {block} differ from block 1"),
        }
    }
    let objs = reference.unwrap();
    assert_eq!(objs.first().unwrap()["type"], "opened");
    assert_eq!(objs.last().unwrap()["type"], "closed");
    let tnc = String::from_utf8(engine_bytes).unwrap();
    assert!(tnc.ends_with("\r\n") && tnc.contains("SP9ABC"), "{tnc:?}");
}

/// CR38b-6 (UX38b-6): the page plays a file in blocks of the same length of time, 341 frames at 8 kHz (about 43 ms) against
/// 2048 at 48 kHz; the text and the TNC bytes of the session do not depend on the block size, at the file's own rate.
#[test]
fn the_session_at_8k_gives_the_same_text_for_the_blocks_of_the_page() {
    let audio = clip8k_at(TEXT, 20.0, 600.0);
    let assets = model_assets("models/cw-v1-s-v7");
    let model_dir = root().join("models/cw-v1-s-v7");
    let (chars, engine_bytes) = engine_chars(8_000, DecoderKind::Neural { model_dir }, &audio);
    let want = chars_to_string(&chars);
    assert!(
        want.contains("SP9ABC"),
        "the 8 kHz clip must decode: {want:?}"
    );
    let config = r#"{"sample_rate":8000,"mode":"fixed","freq_hz":600}"#;
    for block in [1usize, 341, 2048] {
        let (json, bytes) = run_session(config, &assets, &audio, block);
        let objs = objects(&json);
        assert_eq!(text_of(&objs), want, "8 kHz, block {block}");
        assert_eq!(bytes, engine_bytes, "8 kHz TNC bytes, block {block}");
    }
}

#[test]
fn modes_and_switches_decide_whether_tnc_bytes_are_made() {
    let audio = &clip48k()[..48_000 * 4];
    let assets = model_assets("testdata/model-tiny");
    let on = run_session(r#"{"decoder":"neural"}"#, &assets, audio, 4096).1;
    let off = run_session(r#"{"tnc":false}"#, &assets, audio, 4096).1;
    let multi = run_session(r#"{"mode":"multi"}"#, &assets, audio, 4096).1;
    assert!(off.is_empty() && multi.is_empty());
    // the tiny model has random weights: whatever it prints, bytes are ASCII lines or nothing
    assert!(on
        .iter()
        .all(|&b| b == b'\r' || b == b'\n' || (b' '..=b'~').contains(&b)));
    // the classic decoder needs no model files
    let classic = run_session(
        r#"{"decoder":"classic"}"#,
        &Assets::default(),
        &clip48k(),
        2048,
    );
    assert!(text_of(&objects(&classic.0)).contains("SP9ABC"));
    assert!(String::from_utf8(classic.1).unwrap().contains("SP9ABC"));
}

#[test]
fn levels_and_time_are_reported() {
    assert!((peak_dbfs(&[0.5]) + 6.0206).abs() < 1e-3);
    assert!(peak_dbfs(&[-1.0, 0.25]).abs() < 1e-6);
    assert_eq!(peak_dbfs(&[]), -120.0);
    assert_eq!(peak_dbfs(&[f32::NAN, f32::INFINITY]), -120.0);
    assert_eq!(peak_dbfs(&[0.0; 16]), -120.0);
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    assert_eq!(s.level_dbfs(), -120.0);
    let tone: Vec<f32> = (0..4800)
        .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 600.0 * i as f32 / 48_000.0).sin())
        .collect();
    s.push_audio(&tone);
    let l = s.level_dbfs();
    assert!((l + 6.02).abs() < 0.1, "{l}");
    assert_eq!(
        s.level_dbfs(),
        -120.0,
        "the peak starts over after each call"
    );
    s.push_audio(&tone);
    s.push_audio(&[1.0; 100]);
    assert!(s.level_dbfs() > -0.1);
    assert!(
        (s.stream_time_s() - 0.2).abs() < 0.05,
        "{}",
        s.stream_time_s()
    );
}

#[test]
fn session_errors_and_the_end_of_the_stream() {
    let neural = parse_config("{}").unwrap();
    assert!(matches!(
        Session::new(&neural, &Assets::default()),
        Err(WebError::Assets(_))
    ));
    let mut broken = model_assets("testdata/model-tiny");
    broken.model_stream.truncate(100);
    assert!(Session::new(&neural, &broken).is_err());
    let with_context = parse_config(r#"{"context":{}}"#).unwrap();
    assert!(
        matches!(
            Session::new(&with_context, &model_assets("testdata/model-tiny")),
            Err(WebError::Assets(_))
        ),
        "context without the language model"
    );
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    let first = s.push_audio(&[0.0; 480]);
    assert!(first.starts_with('['));
    assert!(s.finish().contains("closed"));
    assert_eq!(s.finish(), "[]");
    assert_eq!(s.push_audio(&[0.0; 480]), "[]");
}

#[test]
fn a_context_session_revises_like_the_engine() {
    let mut assets = model_assets("models/cw-v1-s-v7");
    assets.lm_json = Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap());
    assets.scp = Some(b"SP9ABC\nDL1XYZ\n".to_vec());
    let audio = clip48k();
    let config = r#"{"context":{"lm_weight":0.1,"call_bonus":4}}"#;
    let (json, _) = run_session(config, &assets, &audio, 2048);
    let objs = objects(&json);
    assert!(text_of(&objs).contains("SP9ABC"));
    for o in objs.iter().filter(|o| o["type"] == "revision") {
        assert!(o["raw"].is_string() && o["ctx"].is_string() && o["alternatives"].is_array());
    }
}

/// T67.7: with `second` a transmission that the network hears badly is read again from its sound, and the page is told so; without
/// it nothing on the page says anything about a second opinion.
#[test]
fn a_badly_heard_transmission_gets_a_second_opinion() {
    let mut assets = model_assets("models/cw-v1-s-v7");
    assets.lm_json = Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap());
    assets.scp = Some(b"SP9ABC\nDL1XYZ\n".to_vec());
    let audio = clip8k_in_noise(TEXT, 20.0, 600.0, -11.0);
    let config = |second| {
        format!(r#"{{"sample_rate":8000,"context":{{"second":{second},"profile":"General"}}}}"#)
    };
    // its character model is asked for by name
    let e = Session::new(&parse_config(&config(true)).unwrap(), &assets)
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("second opinion"), "{e}");
    assets.second_lm_json = assets.lm_json.clone();
    let revisions = |second| -> Vec<serde_json::Value> {
        let json = run_session(&config(second), &assets, &audio, 2048).0;
        let all = objects(&json);
        all.into_iter()
            .filter(|o| o["type"] == "revision")
            .collect()
    };
    assert!(revisions(false).iter().all(|o| o.get("second").is_none()));
    let with = revisions(true);
    // it is read in parts, and a cut may lie in a callsign
    let last = with.last().unwrap();
    assert_eq!(last["second"], true, "{last}");
    let text: String = with.iter().map(|o| o["ctx"].as_str().unwrap()).collect();
    assert!(text.contains("SP9ABC"), "{with:?}");
}

/// T48.10, T48.13: the configuration of `rolling_context` on the page: the ragchew model, the word lists in the assets and
/// `rolling_preset`; without the word list the same session runs with no word bonus, and `rolling_preset` without `rolling` is refused.
#[test]
fn the_rolling_preset_runs_with_and_without_the_word_list() {
    let mut assets = model_assets("models/cw-v1-s-v7");
    assets.lm_json =
        Some(std::fs::read_to_string(root().join("models/lm-ragchew-open-v2.json")).unwrap());
    assets.scp = Some(b"SP9ABC\nDL1XYZ\n".to_vec());
    let audio = clip48k();
    let config =
        r#"{"context":{"rolling":true,"rolling_preset":true,"lm_weight":2.0,"profile":"General"}}"#;
    let without = run_session(config, &assets, &audio, 2048).0;
    assert!(text_of(&objects(&without)).contains("SP9ABC"));
    assets.words = Some(std::fs::read_to_string(root().join("databases/scowl-60.txt")).unwrap());
    assets.abbrev = Some(std::fs::read_to_string(root().join("databases/cw-abbrev.txt")).unwrap());
    let with = run_session(config, &assets, &audio, 2048).0;
    assert!(text_of(&objects(&with)).contains("SP9ABC"));
    assert!(parse_config(r#"{"context":{"rolling_preset":true}}"#).is_err());
}

/// T48.13: the page and the packages carry the language model whose weights the engine's constants are; another file with the same
/// weights would still run, only worse, so nothing else would notice.
#[test]
fn the_page_and_the_packages_carry_the_ragchew_model_of_the_engine() {
    let model = cw_engine::ROLLING_LM_FILE;
    let family = "lm-ragchew-open-v";
    assert!(model.starts_with(family) && root().join("models").join(model).is_file());
    for file in [
        "web/app.js",
        "web/decoder-worker.js",
        "tools/web/build.sh",
        "tools/package-windows.ps1",
    ] {
        let text = std::fs::read_to_string(root().join(file)).unwrap();
        let named: Vec<&str> = text
            .match_indices(family)
            .map(|(at, _)| &text[at..text.len().min(at + model.len())])
            .collect();
        assert!(!named.is_empty(), "{file} does not name {model}");
        assert!(named.iter().all(|n| *n == model), "{file}: {named:?}");
    }
}

#[test]
fn the_context_can_change_while_running_and_the_session_goes_on() {
    let mut assets = model_assets("models/cw-v1-s-v7");
    assets.lm_json = Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap());
    assets.scp = Some(b"SP9ABC\nDL1XYZ\n".to_vec());
    let audio = clip48k();
    let general =
        r#"{"workspace":"ragchew","context":{"lm_weight":0.1,"call_bonus":4,"profile":"General"}}"#;
    let contest = r#"{"workspace":"contest","context":{"lm_weight":0.1,"call_bonus":4,"profile":{"Contest":{"exchange":"RstZone"}}}}"#;
    let mut s = Session::new(&parse_config(general).unwrap(), &assets).unwrap();
    let half = audio.len() / 2;
    let mut json = vec![s.push_audio(&audio[..half])];
    let before = s.stream_time_s();
    s.edit_note("name", "TOM").unwrap();
    let ev = s.set_context(contest, &assets).unwrap();
    json.push(ev.clone());
    let swap: Vec<serde_json::Value> = serde_json::from_str(&ev).unwrap();
    assert!(swap.iter().any(|o| o["type"] == "closed"), "{ev}");
    assert!(swap.iter().any(|o| o["type"] == "opened"), "{ev}");
    // time and channel ids go on: nothing starts again from zero
    assert!((s.stream_time_s() - before).abs() < 0.1);
    let opened = swap.iter().find(|o| o["type"] == "opened").unwrap();
    assert!(opened["channel"].as_u64().unwrap() >= 1, "{ev}");
    let ch: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
    assert!(ch.iter().all(|c| c["channel"].as_u64().unwrap() >= 1));
    for b in audio[half..].chunks(2048) {
        json.push(s.push_audio(b));
    }
    json.push(s.finish());
    let objs = objects(&json);
    assert!(s.stream_time_s() > before + 0.5);
    // the text goes on after the change, with later times
    let late = objs
        .iter()
        .filter(|o| o["type"] == "char" && o["time_s"].as_f64().unwrap_or(0.0) > before)
        .count();
    assert!(late > 3, "characters after the change: {late}");
    // the notes of the session survived the change
    let cards = s.take_cards().unwrap_or_default();
    assert!(cards.contains("TOM"), "{cards}");
    // the decoder cannot change here, nor can a session that ended
    assert!(s.set_context(r#"{"decoder":"classic"}"#, &assets).is_err());
}

#[test]
fn a_change_of_the_context_without_its_data_leaves_the_session_as_it_was() {
    let assets = model_assets("models/cw-v1-s-v7");
    let mut s = Session::new(&parse_config("{}").unwrap(), &assets).unwrap();
    s.push_audio(&clip48k()[..48_000]);
    let t = s.stream_time_s();
    // no language model in the assets
    assert!(s
        .set_context(r#"{"context":{"profile":"General"}}"#, &assets)
        .is_err());
    assert!((s.stream_time_s() - t).abs() < 1e-9);
    let ok = s.push_audio(&clip48k()[48_000..96_000]);
    assert!(ok.starts_with('['));
    s.finish();
    assert!(s.set_context("{}", &assets).is_err());
}

#[test]
fn the_frequency_can_change_while_running() {
    let audio = clip48k();
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic","freq_hz":600}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    s.push_audio(&audio[..48_000]);
    let ev = s
        .set_mode(r#"{"decoder":"classic","freq_hz":900}"#)
        .unwrap();
    let objs: Vec<serde_json::Value> = serde_json::from_str(&ev).unwrap();
    assert!(objs.iter().any(|o| o["type"] == "closed"), "{ev}");
    assert!(
        objs.iter()
            .any(|o| o["type"] == "opened" && o["freq_hz"] == 900.0),
        "{ev}"
    );
    let ch: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
    assert_eq!(ch.len(), 1);
    assert!((ch[0]["freq_hz"].as_f64().unwrap() - 900.0).abs() < 1e-9);
    assert!(s.set_mode(r#"{"freq_hz":5}"#).is_err());
    s.finish();
    assert!(s.set_mode("{}").is_err());
}

/// A session that heard DL5QSL at 460 Hz and G4QRN at 820 Hz with many signals, and the transmission of the second one.
fn two_stations_heard() -> (Session, Vec<f32>) {
    // the first word of the recording may be read only in part
    let on_the_card = clip8k_at("CQ CQ TEST DL5QSL DL5QSL TEST", 25.0, 460.0);
    let picked = clip8k_at("CQ TEST G4QRN G4QRN TEST", 25.0, 820.0);
    let mut audio = vec![0.0f32; 6 * 8000 + on_the_card.len().max(picked.len())];
    for (clip, at) in [(&on_the_card, 0), (&picked, 5 * 8000)] {
        for (a, x) in audio[at..].iter_mut().zip(clip) {
            *a += 0.5 * x;
        }
    }
    let mut s = Session::new(
        &parse_config(
            r#"{"sample_rate":8000,"mode":"multi","decoder":"classic","workspace":"contest","per_channel":true,"collect_channels":true}"#,
        )
        .unwrap(),
        &Assets::default(),
    )
    .unwrap();
    for block in audio.chunks(2048) {
        s.push_audio(block);
    }
    (s, picked)
}

/// The labels at the tones in the JSON of the cards.
fn calls(cards: &serde_json::Value) -> Vec<String> {
    let list = cards["channel_calls"].as_array().unwrap().iter();
    list.map(|c| c["call"].as_str().unwrap().to_string())
        .collect()
}

/// Found in FUNC6.3: the label at the tone was read from the exchange card, so after a click on one of many stations it named another one.
#[test]
fn a_station_picked_from_many_is_labelled_with_the_call_heard_on_its_tone() {
    let (mut s, picked) = two_stations_heard();
    let cards = |s: &mut Session| -> serde_json::Value {
        serde_json::from_str(&s.take_cards().expect("changed cards")).unwrap()
    };
    let many = cards(&mut s);
    assert_eq!(calls(&many), ["CQ DL5QSL", "CQ G4QRN"]);
    assert_eq!(many["exchange"]["run"]["call"], "DL5QSL");
    // the click, a few hertz beside the tone
    s.set_mode(r#"{"mode":"single","decoder":"classic","freq_hz":815}"#)
        .unwrap();
    let one = cards(&mut s);
    // the last QSO was of the other station (T67.33c): the card begins anew
    let run = &one["exchange"]["run"]["call"];
    assert_eq!(run, &serde_json::Value::Null);
    assert_eq!(calls(&one), ["CQ G4QRN"]);
    let open: serde_json::Value = serde_json::from_str(&s.channels_json()).unwrap();
    assert_eq!(one["channel_calls"][0]["channel"], open[0]["channel"]);
    // it goes on under the same callsign
    for block in picked.chunks(2048) {
        s.push_audio(block);
    }
    assert_eq!(calls(&cards(&mut s)), ["CQ G4QRN"]);
}

/// The review of T39.36: the callsign of a station that is no longer at the tone. A tuning of the radio by the page moves every tone, a turn of its
/// knob is not known here: then a tone a few hertz away can be another station, and the callsign has a `?`.
#[test]
fn no_tuning_gives_a_signal_the_callsign_of_the_station_that_was_at_its_tone() {
    let (mut s, _) = two_stations_heard();
    let mut last = serde_json::Value::Null;
    let mut labels = |s: &mut Session| {
        if let Some(json) = s.take_cards() {
            last = serde_json::from_str(&json).unwrap();
        }
        calls(&last)
    };
    let one = |hz: f64| format!(r#"{{"mode":"single","decoder":"classic","freq_hz":{hz}}}"#);
    s.set_mode(&one(820.0)).unwrap();
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    // "Tune radio here" before its next word: it comes to the tone where DL5QSL was
    s.shift_tracks(-360.0);
    let open: serde_json::Value = serde_json::from_str(&s.channels_json()).unwrap();
    assert!((open[0]["freq_hz"].as_f64().unwrap() - 460.0).abs() < 1.0);
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    s.push_audio(&[0.0; 4000]);
    assert_eq!(labels(&mut s), ["CQ G4QRN"], "with the next block");
    // the same tone again is no tuning, a step of the keys is fine tuning, a click 10 Hz away is on another signal
    s.set_mode(&one(460.0)).unwrap();
    assert_eq!(labels(&mut s), ["CQ G4QRN"], "the same tone");
    let step = one(470.0).replace('}', r#","stepped_hz":10}"#);
    s.set_mode(&step).unwrap();
    assert_eq!(labels(&mut s), ["CQ G4QRN"], "a step of the keys");
    s.set_mode(&one(455.0)).unwrap();
    assert_eq!(labels(&mut s), ["CQ G4QRN?"], "a click near it");
    s.set_mode(&one(640.0)).unwrap();
    assert!(labels(&mut s).is_empty(), "another tone");
}

/// The clock of the readings of a radio, s.
struct Dial(f64);

impl Dial {
    /// The radio receives in CW with its dial `hz` above 7030 kHz: two readings, 250 ms apart.
    fn turn_to(&mut self, s: &mut Session, hz: f64) {
        for _ in 0..2 {
            self.0 += 0.25;
            let json = format!(
                r#"{{"freq_hz":{},"mode":"cw","ptt":false,"display":"signal","pitch_hz":600}}"#,
                7_030_000.0 + hz
            );
            s.read_dial(&json, self.0).unwrap();
        }
    }

    /// The same, and then it rests: a tone that was left has its next channel.
    fn stop_at(&mut self, s: &mut Session, hz: f64) {
        self.turn_to(s, hz);
        s.push_audio(&[0.0; 4800]);
    }
}

/// The open channels: their ids and tones.
fn open(s: &Session) -> Vec<(u64, f64)> {
    let list: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
    let one = |c: &serde_json::Value| (c["channel"].as_u64(), c["freq_hz"].as_f64());
    list.iter()
        .map(one)
        .map(|(id, hz)| (id.unwrap(), hz.unwrap()))
        .collect()
}

/// The UX review of T39.36: the dial of the radio turned by hand. The band moves under the tone, and the channels and the callsigns move with it (as
/// the program's `dial_step`). How it does on the sound of a band: `dial_sound.rs`.
#[test]
fn the_callsigns_go_with_the_band_when_the_dial_of_the_radio_is_turned() {
    let mut last = serde_json::Value::Null;
    let mut labels = |s: &mut Session| {
        if let Some(json) = s.take_cards() {
            last = serde_json::from_str(&json).unwrap();
        }
        calls(&last)
    };
    let mut dial = Dial(0.0);
    // many signals: each keeps its channel, 100 Hz lower
    let (mut s, _) = two_stations_heard();
    dial.turn_to(&mut s, 0.0);
    let before = open(&s);
    dial.turn_to(&mut s, 100.0);
    let after = open(&s);
    assert!(!before.is_empty() && before.len() == after.len());
    for (b, a) in before.iter().zip(&after) {
        assert!(b.0 == a.0 && (b.1 - 100.0 - a.1).abs() < 0.1, "{b:?} {a:?}");
    }
    assert_eq!(labels(&mut s), ["CQ DL5QSL", "CQ G4QRN"]);
    // one signal, at 720 Hz now: a channel that has heard nobody yet is at the tone and stays there
    let one = r#"{"mode":"single","decoder":"classic","freq_hz":720}"#;
    s.set_mode(one).unwrap();
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    let first = open(&s);
    dial.turn_to(&mut s, 112.0);
    assert_eq!(open(&s), first);
    dial.turn_to(&mut s, 100.0);
    // one that heard its station goes with it, 90 Hz away from the tone
    for block in clip8k_at("CQ TEST G4QRN G4QRN TEST", 25.0, 720.0).chunks(2048) {
        s.push_audio(block);
    }
    assert_eq!(open(&s)[0].0, first[0].0);
    dial.turn_to(&mut s, 190.0);
    let away = open(&s);
    assert!(away.len() == 1 && away[0].0 == first[0].0);
    assert!((away[0].1 - 630.0).abs() < 3.0, "{away:?}");
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    // the other station comes to the tone: a new channel there with its callsign, and the first one back again
    dial.stop_at(&mut s, -260.0);
    let second = open(&s);
    assert!(second.len() == 1 && second[0].0 != first[0].0 && (second[0].1 - 720.0).abs() < 3.0);
    assert_eq!(labels(&mut s), ["CQ DL5QSL"]);
    dial.stop_at(&mut s, 100.0);
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    // the page tunes the radio itself: the tones move once, by the page
    s.shift_tracks(-120.0);
    dial.stop_at(&mut s, 220.0);
    assert_eq!(labels(&mut s), ["CQ G4QRN"]);
    assert!((open(&s)[0].1 - 600.0).abs() < 3.0);
    // further than one hears, and back
    for (hz, want) in [(2_500.0, vec![]), (220.0, vec!["CQ G4QRN"])] {
        dial.stop_at(&mut s, hz);
        assert_eq!(labels(&mut s), want, "{hz} Hz");
    }
    // somewhere else on the band nobody is known, and nobody is when it comes back
    for hz in [9_000.0, 220.0] {
        dial.stop_at(&mut s, hz);
        assert_eq!(labels(&mut s), [""; 0], "{hz} Hz");
    }
    // a radio that is not heard says nothing about the tones, and text that is no radio is refused
    s.read_dial("null", dial.0 + 0.25).unwrap();
    assert!(s.read_dial(r#"{"freq_hz":7030000}"#, dial.0 + 0.5).is_err());
}

#[test]
fn the_afc_can_be_switched_while_running_and_the_channel_follows() {
    // a tone 25 Hz above the tuning: with the AFC off the channel stays, switched on halfway it moves to the tone
    let audio = clip48k_at(TEXT, 20.0, 625.0);
    let tuning = |s: &Session| -> f64 {
        let ch: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
        assert_eq!(ch.len(), 1);
        ch[0]["freq_hz"].as_f64().unwrap()
    };
    let new = |afc: bool| {
        Session::new(
            &parse_config(&format!(
                r#"{{"decoder":"classic","freq_hz":600,"afc":{afc}}}"#
            ))
            .unwrap(),
            &Assets::default(),
        )
        .unwrap()
    };
    let half = audio.len() / 2;
    let mut off = new(false);
    off.push_audio(&audio[..half]);
    off.push_audio(&audio[half..]);
    assert!(
        (tuning(&off) - 600.0).abs() < 0.5,
        "AFC off: {}",
        tuning(&off)
    );
    let mut live = new(false);
    live.push_audio(&audio[..half]);
    assert!((tuning(&live) - 600.0).abs() < 0.5);
    live.set_afc(true);
    live.push_audio(&audio[half..]);
    assert!(tuning(&live) > 610.0, "AFC switched on: {}", tuning(&live));
    // and off again: the channel stays where it is, the session goes on
    let at = tuning(&live);
    live.set_afc(false);
    live.push_audio(&audio[..4800]);
    assert!(
        (tuning(&live) - at).abs() < 3.0,
        "{} -> {}",
        at,
        tuning(&live)
    );
    live.finish();
}

#[test]
fn a_pause_over_three_seconds_gives_a_new_paragraph_with_its_clock() {
    let clip = clip48k();
    let assets = model_assets("models/cw-v1-s-v7");
    let mut two = clip.clone();
    two.extend(std::iter::repeat_n(0.0f32, 48_000 * 5));
    two.extend(&clip);
    let config = r#"{"mode":"fixed","freq_hz":600,"anchor_unix_s":1700000000}"#;
    let objs = objects(&run_session(config, &assets, &two, 2048).0);
    let starts: Vec<&serde_json::Value> =
        objs.iter().filter(|o| o["type"] == "paragraph").collect();
    assert_eq!(starts.len(), 2, "{starts:?}");
    // each start comes right before the first letter after it
    for s in &starts {
        let at = objs.iter().position(|o| o == *s).unwrap();
        let next = objs[at + 1..].iter().find(|o| o["type"] == "char").unwrap();
        assert_eq!(next["time_s"], s["t_start"]);
        assert_ne!(next["text"], " ");
    }
    let t0 = starts[0]["t_start"].as_f64().unwrap();
    let want = cw_engine::paragraph::clock_for(Some(&1_700_000_000.0.into()), t0);
    assert_eq!(starts[0]["clock"].as_str().unwrap(), want);
    assert!(starts[1]["t_start"].as_f64().unwrap() - t0 > 3.0);
    // without a pause the same clips are one paragraph
    let mut joined = clip.clone();
    joined.extend(&clip[48_000..]); // the lead-in of the second clip dropped: 1.5 s of pause
    let objs = objects(&run_session(config, &assets, &joined, 2048).0);
    assert_eq!(objs.iter().filter(|o| o["type"] == "paragraph").count(), 1);
    // without an anchor the stamp is the stream time
    let objs = objects(&run_session(r#"{"mode":"fixed"}"#, &assets, &clip, 2048).0);
    let first = objs.iter().find(|o| o["type"] == "paragraph").unwrap();
    let t = first["t_start"].as_f64().unwrap();
    assert_eq!(
        first["clock"].as_str().unwrap(),
        cw_engine::paragraph::mmss(t)
    );
}

/// T44.43: the receiver of the bridge goes away in the middle of a callsign: the letters stay, the piece is no callsign, and the logger does not get it. The
/// place in the block does not matter.
#[test]
fn a_callsign_that_a_hole_cut_is_none_on_the_page_either() {
    let clip = clip8k_at("TEST SP9ABC TEST DE DL1XYZ TEST", 25.0, 600.0);
    let assets = model_assets("models/cw-v1-s-v7");
    let config = r#"{"mode":"fixed","freq_hz":600,"sample_rate":8000,"tnc":true}"#;
    // SP9ABC is sent from 2.3 s to 5.8 s: the end of its B and the C are lost
    let at = (4.75 * 8000.0) as usize;
    let mut sound = clip[..at].to_vec();
    sound.extend(std::iter::repeat_n(0.0, 24_000));
    sound.extend(&clip[(6.0 * 8000.0) as usize..]);
    let run = |told: bool, block: usize| {
        let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
        s.set_receiver(told);
        let (mut json, mut bytes) = (Vec::new(), Vec::new());
        for (k, b) in sound.chunks(block).enumerate() {
            if told && (k * block..k * block + b.len()).contains(&at) {
                s.sound_hole(at - k * block, 3.0);
            }
            json.push(s.push_audio(b));
            bytes.extend(s.take_tnc_bytes());
        }
        json.push(s.finish());
        bytes.extend(s.take_tnc_bytes());
        let objs = objects(&json);
        let calls: Vec<String> = (objs.iter().filter(|o| o["type"] == "words"))
            .flat_map(|o| o["words"].as_array().unwrap().clone())
            .filter(|w| w["kind"] == "call")
            .map(|w| w["text"].as_str().unwrap().into())
            .collect();
        (text_of(&objs), calls, String::from_utf8(bytes).unwrap())
    };
    let (text, calls, tnc) = run(false, 2048);
    assert!(
        calls.len() == 2 && calls[0].starts_with("SP9A"),
        "{calls:?} {text}"
    );
    assert!(tnc.contains(&calls[0]));
    for block in [2048, 1000] {
        let told = run(true, block);
        assert_eq!(told.0, text, "the text stays");
        assert_eq!(told.1, ["DL1XYZ"]);
        assert!(
            told.2.contains("DL1XYZ") && !told.2.contains("SP9"),
            "{}",
            told.2
        );
    }
}

/// T44.41: the receiver of the bridge was away for 40 s: what was read before keeps its hour, the paragraph and the journal after it have the hour of
/// the receiver.
#[test]
fn the_hours_after_an_outage_of_the_receiver_are_those_of_the_receiver() {
    let clip = clip48k();
    let assets = model_assets("models/cw-v1-s-v7");
    let config = r#"{"mode":"fixed","freq_hz":600,"anchor_unix_s":1700000000}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
    let mut json = vec![s.push_audio(&clip), s.push_audio(&vec![0.0f32; 48_000 * 3])];
    let at = clip.len() as f64 / 48_000.0 + 1.5;
    s.set_clock_point(at, 1_700_000_000.0 + at + 40.0);
    json.push(s.push_audio(&clip));
    json.push(s.finish());
    let objs = objects(&json);
    let starts: Vec<(f64, &str)> = objs
        .iter()
        .filter(|o| o["type"] == "paragraph")
        .map(|o| (o["t_start"].as_f64().unwrap(), o["clock"].as_str().unwrap()))
        .collect();
    assert_eq!(starts.len(), 2, "{starts:?}");
    let hour = |t: f64| cw_engine::paragraph::clock_for(Some(&1_700_000_000.0.into()), t);
    assert_eq!(starts[0].1, hour(starts[0].0));
    assert_eq!(starts[1].1, hour(starts[1].0 + 40.0));
    let records = cw_engine::eventlog::read_log(&s.journal_bytes()[..]).unwrap();
    let anchors = cw_engine::eventlog::anchors(&records);
    for ((t, _), later) in starts.iter().zip([0.0, 40.0]) {
        let unix = cw_engine::eventlog::stream_to_unix(&anchors, *t).unwrap();
        assert!(
            (unix - (1_700_000_000.0 + t + later)).abs() < 0.01,
            "{t} {unix}"
        );
    }
}

/// T44.41: the ages of the cards and of the Radar count the time without a receiver, while it lasts and after it.
#[test]
fn t4441_the_ages_count_the_time_without_a_receiver() {
    let clip = clip48k();
    let assets = model_assets("models/cw-v1-s-v7");
    let config =
        r#"{"mode":"fixed","freq_hz":600,"anchor_unix_s":1700000000,"workspace":"contest"}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
    s.push_audio(&clip);
    s.push_audio(&vec![0.0f32; 48_000 * 2]);
    let row = |s: &mut Session| -> serde_json::Value {
        let radar = s.take_radar().expect("a new list");
        let v: serde_json::Value = serde_json::from_str(&radar).unwrap();
        v["rows"][0].clone()
    };
    let age = |r: &serde_json::Value| r["age_s"].as_f64().unwrap();
    let was = row(&mut s);
    s.set_away(0.0);
    assert!(s.take_radar().is_none(), "no outage changes nothing");
    s.set_away(36.0);
    let away = row(&mut s);
    assert_eq!(age(&away), age(&was) + 36.0);
    assert_ne!(away["freshness"], "live");
    // it is back after 40 s: the hour takes over, and what the page said last does not count twice
    let at = s.stream_time_s() + 1.5;
    s.set_clock_point(at, 1_700_000_000.0 + at + 38.5);
    s.push_audio(&vec![0.0f32; 48_000 * 3]);
    let back = row(&mut s);
    let more = age(&back) - age(&was);
    assert!((40.0..43.0).contains(&more), "{was} {back}");
}

#[test]
fn finished_words_are_announced_with_their_kind_after_the_character_that_ended_them() {
    let assets = model_assets("models/cw-v1-s-v7");
    let (json, _) = run_session(
        r#"{"mode":"fixed","freq_hz":600}"#,
        &assets,
        &clip48k(),
        2048,
    );
    let objs = objects(&json);
    let mut words: Vec<(String, String)> = Vec::new();
    let mut last_char_time = f64::MIN;
    for o in &objs {
        match o["type"].as_str().unwrap() {
            "char" => last_char_time = o["time_s"].as_f64().unwrap(),
            "words" => {
                for w in o["words"].as_array().unwrap() {
                    // a word is announced only when it is over: nothing of it lies in the future
                    assert!(w["t_end"].as_f64().unwrap() <= last_char_time + 1e-9);
                    assert!(w["t_start"].as_f64().unwrap() <= w["t_end"].as_f64().unwrap());
                    words.push((
                        w["text"].as_str().unwrap().into(),
                        w["kind"].as_str().unwrap().into(),
                    ));
                }
            }
            _ => {}
        }
    }
    let has = |t: &str, k: &str| words.iter().any(|(a, b)| a == t && b == k);
    assert!(has("SP9ABC", "call"), "{words:?}");
    assert!(has("5NN", "report"), "{words:?}");
    assert!(has("CQ", "proc") || has("TEST", "proc"), "{words:?}");
    // the text of the words is the text of the characters (spaces aside)
    let all: String = words
        .iter()
        .map(|(t, _)| t.as_str())
        .collect::<Vec<_>>()
        .join("");
    assert_eq!(all, text_of(&objs).replace(' ', ""));
}

#[test]
fn the_own_callsign_gives_one_exact_alarm_and_nothing_without_it() {
    let assets = model_assets("models/cw-v1-s-v7");
    let audio = clip48k_text("SP9XYZ DE DL1ABC K", 30.0);
    let mycalls = |config: &str| -> Vec<serde_json::Value> {
        objects(&run_session(config, &assets, &audio, 2048).0)
            .into_iter()
            .filter(|o| o["type"] == "mycall")
            .collect()
    };
    let hits = mycalls(r#"{"mode":"fixed","freq_hz":600,"my_call":"SP9XYZ"}"#);
    assert_eq!(hits.len(), 1, "{hits:?}");
    let h = &hits[0];
    assert_eq!(h["kind"], "exact");
    assert_eq!(h["heard"], "SP9XYZ");
    assert_eq!(h["channel"], 0);
    assert!((h["freq_hz"].as_f64().unwrap() - 600.0).abs() < 5.0);
    assert!(h["t_start"].as_f64().unwrap() < h["t_end"].as_f64().unwrap());
    // the exact text of the event, field order included
    let raw = run_session(
        r#"{"mode":"fixed","freq_hz":600,"my_call":"SP9XYZ"}"#,
        &assets,
        &audio,
        2048,
    )
    .0;
    let want = format!(
        r#"{{"type":"mycall","kind":"exact","channel":0,"t_start":{},"t_end":{},"t_para":{},"heard":"SP9XYZ","freq_hz":{}}}"#,
        h["t_start"], h["t_end"], h["t_para"], h["freq_hz"]
    );
    assert!(raw.iter().any(|a| a.contains(&want)), "{want}");
    // the start of the transmission is not after the match (L7-B4)
    assert!(h["t_para"].as_f64().unwrap() <= h["t_start"].as_f64().unwrap());
    // no callsign set, an empty one, or another one: no events
    assert!(mycalls(r#"{"mode":"fixed","freq_hz":600}"#).is_empty());
    assert!(mycalls(r#"{"mode":"fixed","freq_hz":600,"my_call":""}"#).is_empty());
    assert!(mycalls(r#"{"mode":"fixed","freq_hz":600,"my_call":"DL1ABC"}"#).is_empty());
    // a callsign without the shape of one is a configuration error
    assert!(parse_config(r#"{"my_call":"HELLO"}"#).is_err());
}

#[test]
fn a_slowly_keyed_own_callsign_still_gives_exactly_one_exact_alarm() {
    // R-J.1: at 20 and 15 WPM the digit 9 comes more than a second after the previous character;
    // the word must not be cut in the middle
    let assets = model_assets("models/cw-v1-s-v7");
    for wpm in [20.0, 15.0] {
        let audio = clip48k_text("SP9XYZ DE DL1ABC K", wpm);
        let hits: Vec<serde_json::Value> = objects(
            &run_session(
                r#"{"mode":"fixed","freq_hz":600,"my_call":"SP9XYZ"}"#,
                &assets,
                &audio,
                2048,
            )
            .0,
        )
        .into_iter()
        .filter(|o| o["type"] == "mycall")
        .collect();
        let exact: Vec<_> = hits.iter().filter(|h| h["kind"] == "exact").collect();
        assert_eq!(exact.len(), 1, "{wpm} WPM: {hits:?}");
        assert_eq!(exact[0]["heard"], "SP9XYZ", "{wpm} WPM");
    }
}

#[test]
fn the_callsign_can_be_changed_while_running() {
    let assets = model_assets("models/cw-v1-s-v7");
    let audio = clip48k_text("SP9XYZ DE DL1ABC K", 30.0);
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","freq_hz":600}"#).unwrap(),
        &assets,
    )
    .unwrap();
    assert!(s.set_alert("HELLO", true, true).is_err());
    s.set_alert("SP9XYZ", true, true).unwrap();
    let mut json = Vec::new();
    for b in audio.chunks(2048) {
        json.push(s.push_audio(b));
    }
    json.push(s.finish());
    let n = objects(&json)
        .iter()
        .filter(|o| o["type"] == "mycall")
        .count();
    assert_eq!(n, 1);
}

#[test]
fn a_mark_gives_the_stream_time_and_only_known_kinds_are_accepted() {
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    assert_eq!(s.mark("bad", "").unwrap(), 0.0);
    s.push_audio(&vec![0.0f32; 48_000 * 2]);
    let t = s.mark("note", "QRM from 7040").unwrap();
    assert!((t - 2.0).abs() < 0.05, "{t}");
    assert!(s.mark("good", "").is_ok());
    assert!(s.mark("terrible", "").is_err());
}

#[test]
fn a_mark_at_an_earlier_time_keeps_that_time_and_is_limited_to_the_present() {
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    s.push_audio(&vec![0.0f32; 48_000 * 4]);
    // the window of the mark was opened at 1.5 s; the text was typed later (T59.2)
    assert!((s.mark_at("bad", "CQ", 1.5).unwrap() - 1.5).abs() < 1e-9);
    assert!((s.mark_at("bad", "", -3.0).unwrap()).abs() < 1e-9);
    let now = s.mark("note", "").unwrap();
    assert!((s.mark_at("bad", "", 99.0).unwrap() - now).abs() < 1e-9);
    assert!((s.mark_at("bad", "", f64::NAN).unwrap() - now).abs() < 1e-9);
    assert!(s.mark_at("terrible", "", 1.0).is_err());
}

#[test]
fn the_journal_reads_back_with_the_event_log_reader_and_gives_the_same_characters() {
    use cw_engine::eventlog::{anchors, read_log, LogRecord};
    let assets = model_assets("models/cw-v1-s-v7");
    let audio = clip48k_text("SP9XYZ DE DL1ABC K", 30.0);
    let config = r#"{"mode":"fixed","freq_hz":600,"my_call":"SP9XYZ","anchor_unix_s":1700000000}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
    let mut json = Vec::new();
    for (i, b) in audio.chunks(2048).enumerate() {
        json.push(s.push_audio(b));
        if i == 100 {
            s.mark("bad", "CQ").unwrap();
        }
    }
    json.push(s.finish());
    let bytes = s.journal_bytes();
    assert!(!s.journal_full());
    let recs = read_log(std::io::Cursor::new(bytes)).unwrap();
    // the characters of the journal are the characters of the events
    let from_log: String = recs
        .iter()
        .filter_map(|r| match r {
            LogRecord::Char { c, .. } => Some(c.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(from_log, text_of(&objects(&json)));
    assert_eq!(from_log, "SP9XYZ DE DL1ABC K");
    match &recs[0] {
        LogRecord::Header(h) => {
            assert_eq!(
                (h.sample_rate, h.mode.as_str(), h.decoder.as_str()),
                (48_000, "fixed", "neural")
            );
            assert_eq!(h.source, "live");
        }
        other => panic!("the first record is {other:?}"),
    }
    assert_eq!(
        anchors(&recs).first().map(|a| a.unix_s),
        Some(1_700_000_000.0)
    );
    assert!(recs
        .iter()
        .any(|r| matches!(r, LogRecord::Mark { kind, text, .. } if kind == "bad" && text == "CQ")));
    assert!(recs.iter().any(|r| matches!(r, LogRecord::Mycall { kind, heard, .. } if kind == "exact" && heard == "SP9XYZ")));
    assert!(recs
        .iter()
        .any(|r| matches!(r, LogRecord::ChannelOpened { .. })));
}

#[test]
fn desktop_engine_and_browser_decode_streamed_rtty_with_either_polarity() {
    use cw_sim::rtty::{render, RttyScenario};
    let text = "CQ TEST SP9ABC SP9ABC 599 15 TU W1AW/P 73";
    for reverse in [false, true] {
        let mut scene = RttyScenario::clean(text, 21);
        scene.tx.reverse = reverse;
        let (mono, _) = render(&scene).unwrap();
        let audio: Vec<_> = mono.iter().flat_map(|&sample| [sample; 6]).collect();
        let cfg = cw_rtty::RttyConfig {
            reverse,
            ..Default::default()
        };
        let (chars, _) = engine_chars_with(48000, DecoderKind::Classic, Some(cfg), &audio);
        assert_eq!(chars_to_string(&chars), text);
        let json = format!(r#"{{"decoder":"rtty","freq_hz":2210,"rtty_reverse":{reverse}}}"#);
        let (events, _) = run_session(&json, &Assets::default(), &audio, 127);
        assert_eq!(text_of(&objects(&events)), text);
    }
}

#[test]
fn an_rtty_line_break_starts_a_paragraph_and_ends_the_tnc_line() {
    use cw_sim::rtty::{render, RttyScenario};
    let text = "CQ TEST DE SP9ABC K";
    let mut scene = RttyScenario::clean(text, 22);
    scene.tx.crlf = true;
    let (mono, _) = render(&scene).unwrap();
    let audio: Vec<_> = mono.iter().flat_map(|&sample| [sample; 6]).collect();
    let (events, tnc) = run_session(
        r#"{"decoder":"rtty","freq_hz":2210}"#,
        &Assets::default(),
        &audio,
        127,
    );
    let objs = objects(&events);
    // the text is unchanged (the breaks are spaces); the page may add nothing to it
    assert_eq!(
        text_of(&objs)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        text
    );
    // CR LF after the text ends the line; the first paragraph is the text, none starts at the breaks
    let paragraphs = objs.iter().filter(|o| o["type"] == "paragraph").count();
    assert_eq!(paragraphs, 1, "{paragraphs} paragraphs");
    let tnc = String::from_utf8(tnc).unwrap();
    assert_eq!(tnc, format!("{text}\r\n"));
}

#[test]
fn the_cards_and_the_alarm_read_the_rtty_text_like_the_cw_text() {
    use cw_sim::rtty::{render, RttyScenario};
    let text = "TU W1AW W1AW K";
    let (mono, _) = render(&RttyScenario::clean(text, 23)).unwrap();
    let audio: Vec<_> = mono.iter().flat_map(|&sample| [sample; 6]).collect();
    let config = r#"{"decoder":"rtty","freq_hz":2210,"my_call":"W1AW","workspace":"ragchew"}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &Assets::default()).unwrap();
    let (mut events, mut cards) = (Vec::new(), String::new());
    for b in audio.chunks(2048) {
        events.push(s.push_audio(b));
        if let Some(c) = s.take_cards() {
            cards = c;
        }
    }
    events.push(s.finish());
    if let Some(c) = s.take_cards() {
        cards = c;
    }
    let v: serde_json::Value = serde_json::from_str(&cards).unwrap();
    let calls: Vec<&str> = v["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["call"].as_str().unwrap())
        .collect();
    assert_eq!(calls, vec!["W1AW"], "{cards}");
    // the own callsign sounds the alarm
    let alarms = objects(&events)
        .iter()
        .filter(|o| o["type"] == "mycall")
        .count();
    assert!(alarms >= 1, "{alarms} alarms");
}

#[test]
fn the_context_corrects_an_rtty_transmission_as_in_the_program() {
    // T69.2: the same revisions as the engine of the program, and the live text with and without them
    use cw_sim::rtty::{render, RttyScenario};
    let (clean, _) = render(&RttyScenario::clean("CQ TEST DE W1AW W1AW K", 24)).unwrap();
    let power = clean.iter().map(|x| f64::from(x * x)).sum::<f64>() / clean.len() as f64;
    let mut rng = cw_core::rng::Rng::from_seed(6_921);
    let mut audio = Vec::new();
    for _ in 0..8 {
        audio.extend_from_slice(&clean);
        audio.extend(vec![0.0f32; 24_000]);
    }
    for x in &mut audio {
        *x += (rng.normal() * (power * 8.0).sqrt()) as f32;
    }
    let lm = root().join("models/lm-v1.json");
    let assets = Assets {
        lm_json: Some(std::fs::read_to_string(&lm).unwrap()),
        scp: Some(b"W1AW\n".to_vec()),
        ..Assets::default()
    };
    let config = |context: &str| {
        format!(r#"{{"sample_rate":8000,"decoder":"rtty","freq_hz":2210{context}}}"#)
    };
    let (plain, _) = run_session(&config(""), &assets, &audio, 800);
    let (with, _) = run_session(
        &config(r#","context":{"profile":"General"}"#),
        &assets,
        &audio,
        800,
    );
    let (plain, with) = (objects(&plain), objects(&with));
    assert_eq!(text_of(&plain), text_of(&with), "the live text is the same");
    assert!(plain.iter().all(|o| o["type"] != "revision"));

    let scp = cw_testkit::temp_dir().join(format!("cw-t692-{}.scp", std::process::id()));
    std::fs::write(&scp, "W1AW\n").unwrap();
    let mut e = Engine::new(EngineConfig {
        rtty: Some(cw_rtty::RttyConfig::default()),
        sample_rate: 8000,
        mode: EngineMode::Fixed { freq_hz: 2210.0 },
        decoder: DecoderKind::Classic,
        afc: false,
        emit_spectrum: false,
        capture_features: false,
        context: Some(cw_engine::rtty_context(
            lm,
            Some(scp.clone()),
            cw_engine::ContextProfile::General,
        )),
    })
    .unwrap();
    std::fs::remove_file(&scp).ok();
    let mut ev = Vec::new();
    e.push_audio(&audio, &mut ev);
    e.finish(&mut ev);
    let want: Vec<(String, String)> = ev
        .into_iter()
        .filter_map(|x| match x {
            EngineEvent::Revision { raw, ctx, .. } => Some((raw, ctx)),
            _ => None,
        })
        .collect();
    let field = |o: &serde_json::Value, k: &str| o[k].as_str().unwrap().to_string();
    let got: Vec<(String, String)> = with
        .iter()
        .filter(|o| o["type"] == "revision")
        .map(|o| (field(o, "raw"), field(o, "ctx")))
        .collect();
    assert!(!want.is_empty());
    assert_eq!(got, want);
}

#[test]
fn the_callsign_book_marks_the_rtty_chips_and_changes_no_text() {
    // T52.4: the book alone, no context: the chip of a callsign in the book is exact, the text is the same
    use cw_sim::rtty::{render, RttyScenario};
    let text = "TU W1AW W1AW DL1ZZZ DL1ZZZ K";
    let (mono, _) = render(&RttyScenario::clean(text, 23)).unwrap();
    let audio: Vec<_> = mono.iter().flat_map(|&sample| [sample; 6]).collect();
    let config = r#"{"decoder":"rtty","freq_hz":2210,"workspace":"ragchew"}"#;
    let run = |assets: &Assets| {
        let mut s = Session::new(&parse_config(config).unwrap(), assets).unwrap();
        let (mut events, mut cards) = (Vec::new(), String::new());
        for b in audio.chunks(2048) {
            events.push(s.push_audio(b));
            if let Some(c) = s.take_cards() {
                cards = c;
            }
        }
        events.push(s.finish());
        if let Some(c) = s.take_cards() {
            cards = c;
        }
        let v: serde_json::Value = serde_json::from_str(&cards).unwrap();
        let chips: Vec<(String, bool)> = v["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["call"].as_str().unwrap().to_string(), c["exact"] == true))
            .collect();
        let chars: String = objects(&events)
            .iter()
            .filter(|o| o["type"] == "char")
            .map(|o| o["text"].as_str().unwrap().to_string())
            .collect();
        (chips, chars)
    };
    let (plain_chips, plain_text) = run(&Assets::default());
    let with_book = Assets {
        scp: Some(b"# test\nW1AW\n".to_vec()),
        ..Assets::default()
    };
    let (book_chips, book_text) = run(&with_book);
    assert!(
        plain_chips.iter().all(|(_, exact)| !exact),
        "{plain_chips:?}"
    );
    assert!(
        book_chips.contains(&("W1AW".to_string(), true)),
        "{book_chips:?}"
    );
    assert!(
        book_chips.contains(&("DL1ZZZ".to_string(), false)),
        "{book_chips:?}"
    );
    assert_eq!(plain_text, book_text);
    assert!(book_text.contains("W1AW"));
}

#[test]
fn rtty_retune_preserves_the_timeline_and_rejects_an_invalid_rate() {
    let assets = Assets::default();
    let mut session =
        Session::new(&parse_config(r#"{"decoder":"rtty"}"#).unwrap(), &assets).unwrap();
    let opened = objects(&[session.push_audio(&[0.0; 4800])]);
    assert!(opened.iter().any(|e| e["freq_hz"] == 2210.0));
    assert!(session
        .set_mode(r#"{"decoder":"rtty","rtty_baud":0}"#)
        .is_err());
    let changed = objects(&[session
        .set_mode(r#"{"decoder":"rtty","freq_hz":1400}"#)
        .unwrap()]);
    assert!(changed.iter().any(|e| e["freq_hz"] == 1400.0));
    assert!(session.stream_time_s() >= 0.099);
}

#[test]
fn the_watched_callsigns_can_be_changed_while_running() {
    let audio = clip48k_text("SP9XYZ DE DL1ABC K", 20.0);
    let run = |watch: Option<&str>| {
        let mut s = Session::new(
            &parse_config(r#"{"decoder":"classic","mode":"fixed","freq_hz":600}"#).unwrap(),
            &Assets::default(),
        )
        .unwrap();
        if let Some(w) = watch {
            s.set_watch(w).unwrap();
        }
        let mut json = Vec::new();
        for b in audio.chunks(2048) {
            json.push(s.push_audio(b));
        }
        json.push(s.finish());
        objects(&json)
            .into_iter()
            .filter(|o| o["type"] == "mycall")
            .collect::<Vec<_>>()
    };
    assert!(run(None).is_empty(), "nothing is watched by default");
    let hits = run(Some(r#"["SP9XYZ"]"#));
    let exact: Vec<_> = hits.iter().filter(|h| h["kind"] == "exact").collect();
    assert_eq!(exact.len(), 1, "{hits:?}");
    assert_eq!(exact[0]["watched"], "SP9XYZ");
    // the same callsign as a quiet one (the DX callsign of the card, PD-3): the alarm says so, the text underlines it
    let quiet = run(Some(r#"{"calls":["SP9XYZ"],"quiet":["SP9XYZ"]}"#));
    let exact: Vec<_> = quiet.iter().filter(|h| h["kind"] == "exact").collect();
    assert_eq!(exact.len(), 1, "{quiet:?}");
    assert_eq!(exact[0]["quiet"], true);
    assert!(hits.iter().all(|h| h.get("quiet").is_none()));
    // an emptied list switches the watch off again
    assert!(run(Some("[]")).is_empty());
    // the limits are the ones of the configuration; a bad list is refused and changes nothing
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    assert!(s.set_watch("not json").is_err());
    assert!(s.set_watch(&format!("[\"{}\"]", "A".repeat(21))).is_err());
    let many: Vec<String> = (0..42).map(|i| format!("K{i}ABC")).collect();
    assert!(s.set_watch(&serde_json::to_string(&many).unwrap()).is_err());
    // the 40 of the list and the DX callsign of the DX area are accepted
    assert!(s
        .set_watch(&serde_json::to_string(&many[..41]).unwrap())
        .is_ok());
    assert!(s.set_watch(r#"["3Y0J","ZL7DX"]"#).is_ok());
}

#[test]
fn a_configuration_with_too_many_watched_callsigns_is_refused() {
    let many: Vec<String> = (0..42).map(|i| format!("K{i}ABC")).collect();
    let json = format!(
        r#"{{"decoder":"classic","watch_calls":{}}}"#,
        serde_json::to_string(&many).unwrap()
    );
    assert!(parse_config(&json).is_err());
}

#[test]
fn a_shift_of_the_spectrum_moves_the_channel_and_closes_nothing() {
    // a tone at 600 Hz is read; the radio is retuned (every tone 150 Hz higher): after the shift the channel is at 750 Hz, still the
    // same channel, and the tone at the new place is read without a new channel
    let first = clip48k_at(TEXT, 20.0, 600.0);
    let second = clip48k_at(TEXT, 20.0, 750.0);
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"classic","freq_hz":600,"afc":false}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    s.push_audio(&first);
    let before: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
    assert_eq!(before.len(), 1);
    s.shift_tracks(150.0);
    s.shift_tracks(0.0);
    s.shift_tracks(f64::NAN);
    s.push_audio(&second);
    let after: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["id"], before[0]["id"]);
    assert!((after[0]["freq_hz"].as_f64().unwrap() - 750.0).abs() < 0.5);
    s.finish();
}

#[test]
fn the_own_transmission_by_the_ptt_raises_no_alarm_and_is_labelled_as_the_operators() {
    // the same clip as the own-callsign test, once heard while the radio's PTT was on and once not
    let assets = model_assets("models/cw-v1-s-v7");
    let audio = clip48k_text("SP9XYZ DE DL1ABC K", 30.0);
    let config = r#"{"mode":"fixed","freq_hz":600,"my_call":"SP9XYZ"}"#;
    let run = |ptt: bool| {
        let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
        s.set_transmitting(ptt);
        let mut json = Vec::new();
        for b in audio.chunks(2048) {
            json.push(s.push_audio(b));
        }
        json.push(s.finish());
        objects(&json)
    };
    let free = run(false);
    assert_eq!(free.iter().filter(|o| o["type"] == "mycall").count(), 1);
    let own = run(true);
    assert_eq!(
        own.iter().filter(|o| o["type"] == "mycall").count(),
        0,
        "no alarm for the own transmission"
    );
    assert_eq!(
        text_of(&own),
        text_of(&free),
        "the text stays in the transcript"
    );
    let senders: Vec<&serde_json::Value> = own.iter().filter(|o| o["type"] == "sender").collect();
    assert!(
        senders.iter().any(|o| o["mine"] == true),
        "the paragraph is the operator's: {senders:?}"
    );
    assert!(
        !senders.iter().any(|o| o["mine"] == false),
        "no other sender is named"
    );
}

/// The last DX card of a session over `audio`, and the text and number of all its events.
fn dx_card(config: &str, view: Option<&str>, audio: &[f32]) -> (serde_json::Value, String) {
    let assets = model_assets("models/cw-v1-s-v7");
    let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
    if let Some(v) = view {
        s.set_view(v).unwrap();
    }
    let (mut card, mut events) = (serde_json::Value::Null, String::new());
    for b in audio.chunks(2048) {
        events += &s.push_audio(b);
        if let Some(c) = s.take_cards() {
            card = serde_json::from_str(&c).unwrap();
        }
    }
    (card["dx"].take(), events)
}

#[test]
fn the_dx_card_says_where_the_station_listens_only_when_the_callers_are_read() {
    let scene = cw_sim::dxpile::dxpile_scene(10, 1003);
    let audio = cw_sim::dxpile::dxpile_render(&scene);
    let audio = &audio[..audio.len() / 2];
    let (hz, call) = (scene.dx.freq_hz, &scene.dx.call);
    let view = format!(r#""workspace":"dx","dx_call":"{call}""#);
    let start =
        |more: &str| format!(r#"{{"sample_rate":8000,"mode":"fixed","freq_hz":{hz}{more}}}"#);
    // switched on by the view of a running session, as the page does it, and by the configuration of a new one
    let on = format!(r#"{{{view},"dx_listen":true}}"#);
    let (with, ev_with) = dx_card(&start(""), Some(&on), audio);
    let (from_start, _) = dx_card(&start(&format!(r#",{view},"dx_listen":true"#)), None, audio);
    let (without, ev_without) = dx_card(&start(""), Some(&format!("{{{view}}}")), audio);
    assert!(
        ev_with == ev_without,
        "the events of the DX station are the same"
    );
    assert_eq!(with, from_start);
    assert!(with["listens_at"]["known"].as_u64().unwrap() >= 2, "{with}");
    let mut places = 0;
    for w in with["worked"].as_array().unwrap() {
        let Some(off) = w["offset_hz"].as_f64() else {
            continue;
        };
        let c = scene.callers.iter().find(|c| w["call"] == c.call.as_str());
        assert!((c.unwrap().freq_hz - hz - off).abs() <= 100.0, "{w}");
        places += 1;
    }
    assert!(places >= 2, "{with}");
    assert!(without.get("listens_at").is_none());
    assert!(without["worked"][0].get("offset_hz").is_none());
    // many signals: there is no reader, and the card says nothing about it
    let many = format!(r#"{{"sample_rate":8000,"mode":"multi",{view},"dx_listen":true}}"#);
    let card = dx_card(&many, None, &audio[..160_000]).0;
    assert!(
        card.is_object() && card.get("listens_at").is_none(),
        "{card}"
    );
    // another area: the switch does nothing
    let other = on.replace(r#""workspace":"dx""#, r#""workspace":"contest""#);
    assert!(dx_card(&start(""), Some(&other), &audio[..80_000])
        .0
        .is_null());
}

/// T67.50 nr 3: Stop, a change of the settings and another mode in the middle of a callsign put no `DL5QS` on the cards; the end of a file does.
#[test]
fn a_callsign_that_the_page_cuts_is_no_station_on_the_cards() {
    let whole = clip8k_at("CQ TEST DE DL5QSL", 25.0, 600.0);
    // the clip ends with 1.5 s of noise; the last letter takes 0.6 s at 25 WPM
    let audio = &whole[..whole.len() - (1.75 * 8000.0) as usize];
    let config = r#"{"sample_rate":8000,"mode":"single","freq_hz":600,"decoder":"classic","workspace":"contest"}"#;
    let mut seen = Vec::new();
    let mut texts = Vec::new();
    for how in ["file", "stop", "mode", "context"] {
        let mut s = Session::new(&parse_config(config).unwrap(), &Assets::default()).unwrap();
        let mut json: Vec<String> = audio.chunks(2048).map(|b| s.push_audio(b)).collect();
        json.push(match how {
            "file" => s.finish(),
            "stop" => s.stop(),
            "mode" => s
                .set_mode(r#"{"mode":"single","decoder":"classic","freq_hz":900}"#)
                .unwrap(),
            _ => s.set_context(config, &Assets::default()).unwrap(),
        });
        let mut all = json.concat();
        all.push_str(&s.take_cards().unwrap_or_default());
        // a callsign by its look, a sender, a row of the list, a station of the exchange
        let named = [r#""kind":"call""#, r#""label":"DL5Q"#, r#""call":"DL5Q"#];
        seen.push((how, named.iter().filter(|x| all.contains(**x)).count()));
        texts.push(text_of(&objects(&json)));
    }
    assert!(texts[0].contains("DL5Q"), "{texts:?}");
    assert!(texts.iter().all(|t| *t == texts[0]), "{texts:?}");
    let want = [("file", 3), ("stop", 0), ("mode", 0), ("context", 0)];
    assert_eq!(seen, want);
}

/// The events, the changes of the area in the middle and the cards of a session with a list of ordinary traffic (or none).
fn with_active(list: Option<&[u8]>, areas: [&str; 2]) -> String {
    let mut assets = model_assets("models/cw-v1-s-v7");
    assets.lm_json = Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap());
    assets.scp = Some(b"SP9ABC\nDL1XYZ\n".to_vec());
    if let Some(l) = list {
        assets.set_active(l);
    }
    let config =
        |p: &str| format!(r#"{{"context":{{"lm_weight":0.1,"call_bonus":4,"profile":{p}}}}}"#);
    let mut s = Session::new(&parse_config(&config(areas[0])).unwrap(), &assets).unwrap();
    let audio = clip48k_text("CQ CQ DE K9XYZ K9XYZ K", 25.0);
    let mut out = String::new();
    for (i, part) in [&audio[..48_000], &audio[48_000..]].into_iter().enumerate() {
        if i == 1 && areas[1] != areas[0] {
            out += &s.set_context(&config(areas[1]), &assets).unwrap();
        }
        for b in part.chunks(4800) {
            out += &s.push_audio(b);
        }
    }
    out += &s.finish();
    out + &s.take_cards().unwrap_or_default()
}

#[test]
fn the_callsigns_of_ordinary_traffic_change_nothing_in_a_contest_and_with_a_dx_station() {
    const LIST: &[u8] = b"* 1\nK9XYZ 40\n";
    let general = "\"General\"";
    let contest = r#"{"Contest":{"exchange":"RstZone"}}"#;
    let dx = r#"{"Dx":{"dx_call":null}}"#;
    let without = with_active(None, [general; 2]);
    assert!(without.contains("K9XYZ"), "{without}");
    assert_ne!(with_active(Some(LIST), [general; 2]), without);
    for area in [contest, dx] {
        assert_eq!(
            with_active(Some(LIST), [area; 2]),
            with_active(None, [area; 2])
        );
        // from there to ordinary traffic the list comes into use
        assert_ne!(
            with_active(Some(LIST), [area, general]),
            with_active(None, [area, general])
        );
    }
    for bad in [&b""[..], b"* 1\nK9XYZ\n", b"K9XYZ\nSP9ABC\n", &[0xff; 40]] {
        assert_eq!(with_active(Some(bad), [general; 2]), without);
    }
}

/// T67.70 d: with `* 0` in the list the page reads as the program does, and neither writes a callsign that only `MASTER.SCP` has where `* 20` would.
#[test]
fn the_page_and_the_program_read_alike_with_a_list_that_leaves_callsigns_out() {
    // one station with a seed for which the book decides about its callsign, in the noise that the test of the engine uses
    let audio = |seed| {
        let (audio, _) = render(&Scenario {
            seed,
            lead_in_s: 2.0,
            lead_out_s: 3.0,
            min_content_s: 0.0,
            primary: Station {
                text: "CQ CQ DE DL1XYZ DL1XYZ K".into(),
                fist: Fist::machine(24.0),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: vec![],
            snr_db: -9.0,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        });
        audio
    };
    let dir = cw_testkit::temp_dir().join(format!("cw-web-t6770-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (scp, list) = (dir.join("scp.txt"), dir.join("active.txt"));
    std::fs::write(&scp, "SP9ABC\nDL1XYZ\n").unwrap();
    let lm = root().join("models/lm-v1.json");
    for (second, seed) in [(true, 4), (false, 15)] {
        let audio = audio(seed);
        let page = |rest: u32| {
            let mut assets = model_assets("models/cw-v1-s-v7");
            assets.lm_json = Some(std::fs::read_to_string(&lm).unwrap());
            assets.second_lm_json = assets.lm_json.clone();
            assets.scp = Some(std::fs::read(&scp).unwrap());
            assert!(assets.set_active(format!("* {rest}\nSP9ABC 40\n").as_bytes()));
            let config = format!(
                r#"{{"sample_rate":8000,"mode":"fixed","freq_hz":600,"context":{{"second":{second},"profile":"General"}}}}"#
            );
            let json = run_session(&config, &assets, &audio, 2048).0;
            let revisions: Vec<String> = objects(&json)
                .iter()
                .filter(|o| o["type"] == "revision")
                .map(|o| o["ctx"].as_str().unwrap().to_string())
                .collect();
            (text_of(&objects(&json)), revisions)
        };
        std::fs::write(&list, "* 0\nSP9ABC 40\n").unwrap();
        let mut engine = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: EngineMode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Neural {
                model_dir: root().join("models/cw-v1-s-v7"),
            },
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: Some(cw_engine::ContextConfig {
                lm_path: lm.clone(),
                scp_path: Some(scp.clone()),
                active_path: Some(list.clone()),
                lm_weight: 0.1,
                call_bonus: 4.0,
                profile: cw_engine::ContextProfile::General,
                cty_path: None,
                length_bonus: 0.0,
                beam: cw_engine::DEFAULT_BEAM,
                n_best: cw_engine::DEFAULT_N_BEST,
                lm_mode: false,
                memory: false,
                rolling: false,
                words_path: None,
                abbrev_path: None,
                word_bonus: 0.0,
                word_letter_bonus: 0.0,
                second: second.then(|| cw_engine::SecondOpinion {
                    lm_path: lm.clone(),
                    at_once: 0,
                    talk: false,
                    in_parts: true,
                    later_sound: false,
                    one_station: true,
                    foreign: None,
                }),
            }),
        })
        .unwrap();
        let mut ev = Vec::new();
        for b in audio.chunks(2048) {
            engine.push_audio(b, &mut ev);
        }
        engine.finish(&mut ev);
        let chars: String = ev
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Char { ch, .. } => Some(chars_to_string(std::slice::from_ref(ch))),
                _ => None,
            })
            .collect();
        let revisions: Vec<String> = ev
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Revision { ctx, .. } => Some(ctx.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(page(0), (chars, revisions), "second {second}");
        assert_ne!(page(0), page(20), "second {second}");
    }
}
