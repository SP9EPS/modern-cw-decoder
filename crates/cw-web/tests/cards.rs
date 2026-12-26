#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The side cards (T18.6) on the demo scenes of the desktop program (`testdata/web/scene-*.wav`,
//! made by `cargo run -p cw-web --example web_clips`): the exact JSON of the three cards.

use cw_web::{parse_config, Assets, Session};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The exact JSON below was recorded with `cw-v1-s-v7` (the default model since 2026-12-17; the
/// expectations were re-recorded for it in T50.2, after `cw-v1-s-v6` (T21.28) and the word rule of T21.15).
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

/// The scene at 48 kHz (each 8 kHz sample repeated six times).
fn scene(name: &str) -> Vec<f32> {
    let (a, rate) = cw_engine::wav::read_wav(&root().join("testdata/web").join(name)).unwrap();
    assert_eq!(rate, 8000);
    a.iter().flat_map(|&x| [x; 6]).collect()
}

/// Runs the scene through a session and returns the last cards JSON, the number of times the
/// cards were handed out and the labels of the tracks just before the end (the end closes them).
fn run(config: &str, clip: &str) -> (serde_json::Value, String, usize, String) {
    let mut s = Session::new(&parse_config(config).unwrap(), &assets()).unwrap();
    let (mut last, mut n) = (String::new(), 0);
    for b in scene(clip).chunks(2048) {
        s.push_audio(b);
        if let Some(c) = s.take_cards() {
            last = c;
            n += 1;
        }
    }
    let labels =
        serde_json::from_str::<serde_json::Value>(&last).unwrap()["channel_calls"].to_string();
    s.finish();
    if let Some(c) = s.take_cards() {
        last = c;
        n += 1;
    }
    (serde_json::from_str(&last).unwrap(), last, n, labels)
}

/// What the page sends with every CW session: the clock, and the models of the channels fed (the label at the tone reads them).
const PAGE: &str = r#""anchor_unix_s":1700000000,"collect_channels":true"#;
/// The label at the tone of the ragchew and the contest scene.
const DL1ABC_RUNS: &str = r#"[{"call":"CQ DL1ABC","channel":0}]"#;

#[test]
fn the_ragchew_scene_gives_the_notes_card() {
    let config = format!(r#"{{"mode":"fixed",{PAGE},"workspace":"ragchew"}}"#);
    let (v, raw, n, labels) = run(&config, "scene-ragchew-8k.wav");
    assert_eq!(labels, DL1ABC_RUNS);
    assert_eq!(
        raw,
        r#"{"workspace":"ragchew","calls":[{"id":0,"call":"DL1ABC","count":4,"exact":false,"partial":false,"country":"Fed. Rep. of Germany","prefix":"DL","alts":[],"min_conf":1.0,"t_last":56.055},{"id":1,"call":"G3XYZ","count":3,"exact":false,"partial":false,"country":"England","prefix":"G","alts":[],"min_conf":1.0,"t_last":50.151}],"channel_calls":[],"exchange":null,"dx":null,"notes":{"fields":[{"id":"their_call","value":"DL1ABC","seen":1,"edited":false},{"id":"name","value":"HANS","seen":2,"edited":false},{"id":"qth","value":"BERLIN","seen":1,"edited":false},{"id":"rst_for_me","value":"579","seen":2,"edited":false},{"id":"rig","value":"","seen":0,"edited":false},{"id":"pwr","value":"","seen":0,"edited":false},{"id":"ant","value":"","seen":0,"edited":false},{"id":"wx","value":"","seen":0,"edited":false},{"id":"age","value":"","seen":0,"edited":false}],"rst_display":"579","line":"22:13:34 DL1ABC HANS BERLIN 579","history":[]}}"#
    );
    assert!(
        v["exchange"].is_null() && v["dx"].is_null(),
        "only the card of the work area"
    );
    assert!(n > 1 && n < 200, "handed out {n} times: only when changed");
}

/// decisions 2026-11-30: the card and the zone check name the sender by one rule (`cw_lang::sender`), and in S&P (the own
/// callsign is not the CQ station) the card is pinned to the CQ station: it holds DL1ABC's last exchange (`S52AB 5NN 15`), and the
/// answers of OK1ABC and S52AB are in the list of previous exchanges. (The scene was re-made with the right zones: DL1ABC sends 14,
/// the one wrong zone is deliberate.)
#[test]
fn the_contest_scene_gives_the_exchange_card() {
    let config = format!(r#"{{"mode":"fixed",{PAGE},"workspace":"contest","exchange":"RstZone"}}"#);
    let (v, raw, _, labels) = run(&config, "scene-contest-8k.wav");
    assert_eq!(labels, DL1ABC_RUNS);
    assert_eq!(
        raw,
        r#"{"workspace":"contest","calls":[{"id":2,"call":"S52AB","count":2,"exact":false,"partial":false,"country":"Slovenia","prefix":"S5","alts":[],"min_conf":1.0,"t_last":55.559},{"id":0,"call":"DL1ABC","count":2,"exact":false,"partial":false,"country":"Fed. Rep. of Germany","prefix":"DL","alts":[],"min_conf":1.0,"t_last":43.351},{"id":1,"call":"OK1ABC","count":2,"exact":false,"partial":false,"country":"Czech Republic","prefix":"OK","alts":[],"min_conf":1.0,"t_last":24.647}],"channel_calls":[],"exchange":{"caption":"zone","call":"DL1ABC","report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":null,"zone_note":null,"sender":true,"run":{"call":"DL1ABC","to":null,"report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":null,"zone_note":null},"caller":{"call":"S52AB","to":null,"report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":null,"zone_note":null},"swapped":false,"swappable":true,"previous":[{"clock":"22:14:21","call":"S52AB","report":"5NN","field":"15"},{"clock":"22:13:51","call":"OK1ABC","report":"5NN","field":"15"},{"clock":"22:13:41","call":"DL1ABC","report":"5NN","field":"14"}]},"dx":null,"notes":null}"#
    );
    assert!(v["notes"].is_null() && v["dx"].is_null());
}

/// With the contest profile of the context the zone check runs: the scene has one deliberately wrong zone (DL1ABC, CQ zone 14,
/// sends `S52AB 5NN 15`), the other exchanges are right; the card is DL1ABC's with the warning.
#[test]
fn the_contest_scene_with_the_context_flags_the_one_wrong_zone() {
    let config = format!(
        r#"{{"mode":"fixed",{PAGE},"workspace":"contest","exchange":"RstZone","context":{{"profile":{{"Contest":{{"exchange":"RstZone"}}}}}}}}"#
    );
    let (v, raw, _, labels) = run(&config, "scene-contest-8k.wav");
    assert_eq!(labels, DL1ABC_RUNS);
    assert_eq!(
        raw,
        r#"{"workspace":"contest","calls":[{"id":2,"call":"S52AB","count":2,"exact":false,"partial":false,"country":"Slovenia","prefix":"S5","alts":[],"min_conf":1.0,"t_last":55.559},{"id":0,"call":"DL1ABC","count":2,"exact":false,"partial":false,"country":"Fed. Rep. of Germany","prefix":"DL","alts":[],"min_conf":1.0,"t_last":43.351},{"id":1,"call":"OK1ABC","count":2,"exact":false,"partial":false,"country":"Czech Republic","prefix":"OK","alts":[],"min_conf":1.0,"t_last":24.647}],"channel_calls":[],"exchange":{"caption":"zone","call":"DL1ABC","report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":false,"zone_note":{"zone":15,"call":"DL1ABC","allowed":[14]},"sender":true,"run":{"call":"DL1ABC","to":null,"report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":false,"zone_note":{"zone":15,"call":"DL1ABC","allowed":[14]}},"caller":{"call":"S52AB","to":null,"report":"5NN","field":"15","field_display":"15","times":1,"alts":[],"zone_ok":null,"zone_note":null},"swapped":false,"swappable":true,"previous":[{"clock":"22:14:21","call":"S52AB","report":"5NN","field":"15"},{"clock":"22:13:51","call":"OK1ABC","report":"5NN","field":"15"},{"clock":"22:13:41","call":"DL1ABC","report":"5NN","field":"14"}]},"dx":null,"notes":null}"#
    );
    assert_eq!(v["exchange"]["zone_ok"], false);
    assert!(v["notes"].is_null() && v["dx"].is_null());
}

#[test]
fn the_dx_scene_gives_the_dx_card_with_the_own_callsign_marked() {
    let config = format!(
        r#"{{"mode":"fixed",{PAGE},"workspace":"dx","dx_call":"ZL7DX","my_call":"SP9XYZ"}}"#
    );
    let (v, raw, _, labels) = run(&config, "scene-dx-8k.wav");
    assert_eq!(labels, r#"[{"call":"CQ ZL7DX","channel":0}]"#);
    assert_eq!(
        raw,
        r#"{"workspace":"dx","calls":[{"id":4,"call":"SP9XYZ","count":1,"exact":false,"partial":false,"country":"Poland","prefix":"SP","alts":[],"min_conf":0.998,"t_last":86.839},{"id":0,"call":"ZL7DX","count":4,"exact":false,"partial":false,"country":"Chatham Islands","prefix":"ZL7","alts":[],"min_conf":1.0,"t_last":70.487},{"id":3,"call":"DL5XX","count":1,"exact":false,"partial":false,"country":"Fed. Rep. of Germany","prefix":"DL","alts":[],"min_conf":0.999,"t_last":57.799},{"id":2,"call":"K3ABC","count":1,"exact":false,"partial":false,"country":"United States","prefix":"K","alts":[],"min_conf":0.998,"t_last":48.631},{"id":1,"call":"JA1ABC","count":1,"exact":false,"partial":false,"country":"Japan","prefix":"JA","alts":[],"min_conf":0.998,"t_last":38.487}],"channel_calls":[],"exchange":null,"dx":{"dx_call":"ZL7DX","free":false,"listening":{"text":"UP 2","t":67.159},"rate_per_min":1.3,"rate_per_hour":80,"suggest":null,"rst":"5NN","worked":[{"clock":"22:14:42","call":"SP9XYZ","country":"Poland","partial":false,"mine":true},{"clock":"22:14:15","call":"DL5XX","country":"Fed. Rep. of Germany","partial":false,"mine":false},{"clock":"22:14:05","call":"K3ABC","country":"United States","partial":false,"mine":false},{"clock":"22:13:55","call":"JA1ABC","country":"Japan","partial":false,"mine":false}]},"notes":null}"#
    );
    assert!(v["notes"].is_null() && v["exchange"].is_null());
    // L7-B4: the times of the list are those of the start of the transmission (the earlier ones of the lines of the text)
}

#[test]
fn a_clear_of_the_cards_can_be_taken_back() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    for b in scene("scene-ragchew-8k.wav").chunks(2048).take(600) {
        s.push_audio(b);
    }
    s.edit_note("rig", "icom 7300").unwrap();
    let before = s.take_cards().unwrap();
    assert!(before.contains("ICOM 7300") && before.contains("\"calls\":[{"));
    assert!(!s.undo_clear_cards(), "nothing to take back yet");
    s.clear_cards();
    let cleared = s.take_cards().unwrap();
    assert!(cleared.contains("\"calls\":[]") && !cleared.contains("ICOM 7300"));
    assert!(s.undo_clear_cards());
    let after = s.take_cards().unwrap();
    assert_eq!(
        after, before,
        "the cards are the ones from before the clear"
    );
    assert!(!s.undo_clear_cards(), "a clear is taken back once");
}

#[test]
fn the_view_can_change_while_running_and_a_note_can_be_edited() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    for b in scene("scene-ragchew-8k.wav").chunks(2048).take(600) {
        s.push_audio(b);
    }
    s.edit_note("rig", "icom 7300").unwrap();
    let c: serde_json::Value = serde_json::from_str(&s.take_cards().unwrap()).unwrap();
    let rig = c["notes"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "rig")
        .unwrap()
        .clone();
    assert_eq!(rig["value"], "ICOM 7300");
    assert_eq!(rig["edited"], true);
    assert!(s.edit_note("shoe_size", "43").is_err());
    s.new_qso();
    let c: serde_json::Value = serde_json::from_str(&s.take_cards().unwrap()).unwrap();
    assert_eq!(c["notes"]["history"].as_array().unwrap().len(), 1);
    assert!(c["notes"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["value"] == ""));
    s.set_view(r#"{"workspace":"contest","exchange":"RstSerial"}"#)
        .unwrap();
    let c: serde_json::Value = serde_json::from_str(&s.take_cards().unwrap()).unwrap();
    assert!(c["notes"].is_null());
    assert_eq!(c["exchange"]["caption"], "serial");
    assert!(s.set_view(r#"{"dx_call":"x"}"#).is_err());
    assert!(
        s.take_cards().is_none(),
        "nothing changed since the last call"
    );
}

#[test]
fn the_ragchew_scene_labels_each_transmission_with_its_sender() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","my_call":"G3XYZ","anchor_unix_s":1700000000}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    let mut json = Vec::new();
    for b in scene("scene-ragchew-8k.wav").chunks(2048) {
        json.push(s.push_audio(b));
    }
    json.push(s.finish());
    let senders: Vec<(String, bool)> = json
        .iter()
        .flat_map(|a| serde_json::from_str::<Vec<serde_json::Value>>(a).unwrap())
        .filter(|o| o["type"] == "sender")
        .map(|o| {
            (
                o["label"].as_str().unwrap().to_string(),
                o["mine"].as_bool().unwrap(),
            )
        })
        .collect();
    let labels: Vec<&str> = senders.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(&labels[..3], ["DL1ABC", "G3XYZ", "DL1ABC"], "{labels:?}");
    assert_eq!(
        senders[1],
        ("G3XYZ".to_string(), true),
        "the own callsign is marked"
    );
    assert!(!senders[0].1);
    let raw = json.concat();
    assert!(
        raw.contains(r#""type":"sender","channel":0,"t_start":"#),
        "exact form"
    );
}

#[test]
fn the_learning_view_shows_the_text_at_the_time_of_a_replay() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    s.set_learn(r#"{"on":true,"unit":"words","lag":1}"#)
        .unwrap();
    for b in scene("scene-ragchew-8k.wav").chunks(2048).take(600) {
        s.push_audio(b);
    }
    let live = s.take_learn().expect("a snapshot");
    assert!(s.take_learn().is_none(), "nothing changed since");
    let last = s.learn_word_start(None).expect("a word has begun");
    // the sound is at a time before the end of the text: the snapshot is another one (the text that exists then)
    s.set_learn_time(Some(last - 0.5));
    let replay = s.take_learn();
    assert!(replay.is_some_and(|j| j != live));
    // an earlier word start is found for an earlier time, none before the first letter
    assert!(s
        .learn_word_start(Some(last - 0.5))
        .is_some_and(|t| t < last));
    assert!(s.learn_word_start(Some(0.0)).is_none());
    // back to live: the live snapshot again
    s.set_learn_time(None);
    assert_eq!(s.take_learn().as_deref(), Some(live.as_str()));
}

/// The quiz of the Learn area (T49.12) on the contest scene: with everything revealed (no delay) a question about the callsign of a
/// finished exchange comes while the scene runs, it has 3 to 4 different callsigns with the right one among them, the first answer
/// is kept and shows the right index, and a closed question is gone. Nothing is asked with the quiz off.
#[test]
fn the_quiz_asks_about_a_finished_exchange_of_the_contest_scene() {
    let config = format!(r#"{{"mode":"fixed",{PAGE},"workspace":"contest","exchange":"RstZone"}}"#);
    let known = ["DL1ABC", "OK1ABC", "S52AB"];
    let asked = |quiz: bool| -> Option<(serde_json::Value, Session)> {
        let mut s = Session::new(&parse_config(&config).unwrap(), &assets()).unwrap();
        s.set_learn(&format!(
            r#"{{"on":true,"unit":"words","lag":0,"quiz":{quiz}}}"#
        ))
        .unwrap();
        for b in scene("scene-contest-8k.wav").chunks(2048) {
            s.push_audio(b);
            s.take_learn();
            if let Some(q) = s.take_quiz() {
                let v: serde_json::Value = serde_json::from_str(&q).unwrap();
                if !v.is_null() {
                    return Some((v, s));
                }
            }
        }
        None
    };
    assert!(asked(false).is_none(), "the quiz is off");
    let (v, mut s) = asked(true).expect("a question comes while the scene runs");
    let options: Vec<String> = v["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().to_string())
        .collect();
    assert!((3..=4).contains(&options.len()), "{options:?}");
    assert!(v["answer"].is_null() && v["correct"].is_null());
    assert!(
        options.iter().any(|o| known.contains(&o.as_str())),
        "the right callsign is one of the scene's: {options:?}"
    );
    // the question comes before the callsign (T56.3): while it is open the callsign is masked in the rows
    let open_rows = s
        .take_learn()
        .expect("the rows are drawn again with the mask");
    // the first answer counts; the JSON then names the right one
    assert!(s.quiz_answer(0));
    assert!(!s.quiz_answer(1));
    let after: serde_json::Value = serde_json::from_str(&s.take_quiz().unwrap()).unwrap();
    assert_eq!(after["answer"], 0);
    let right = after["correct"].as_u64().unwrap() as usize;
    assert!(
        known.contains(&options[right].as_str()),
        "{options:?} {right}"
    );
    // the words of the rows that spell `call` and whether all their letters are revealed
    let words = |json: &str, call: &str| -> Vec<bool> {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        let mut out = Vec::new();
        for row in v["rows"].as_array().unwrap() {
            let mut cur: Vec<(String, bool)> = Vec::new();
            let items = row["raw"].as_array().unwrap();
            for (n, it) in items.iter().enumerate() {
                let t = it["text"].as_str().unwrap();
                if t != " " {
                    cur.push((t.to_string(), it["revealed"].as_bool().unwrap()));
                }
                if t == " " || n + 1 == items.len() {
                    let w: String = cur.iter().map(|(c, _)| c.as_str()).collect();
                    if w == call {
                        out.push(cur.iter().all(|(_, r)| *r));
                    }
                    cur.clear();
                }
            }
        }
        out
    };
    let right_call = options[right].clone();
    let masked = words(&open_rows, &right_call);
    assert!(
        !masked.is_empty() && masked.iter().all(|r| !r),
        "{right_call} must be masked while the question is open: {masked:?}"
    );
    let shown = words(
        &s.take_learn().expect("the rows are drawn again"),
        &right_call,
    );
    assert!(
        !shown.is_empty() && shown.iter().all(|r| *r),
        "{right_call} must be shown after the answer: {shown:?}"
    );
    // closed: the page gets `null`
    s.quiz_dismiss();
    assert_eq!(s.take_quiz().unwrap(), "null");
}

/// "Where from" in the Learn area (T49.13) on the ragchew scene: with no delay the callsign DL1ABC, read several times, has its line (the
/// country of `cty.dat`, CQ zone 14, prefix `DL1`, suffix `ABC`); with the line off, no row has one; the hint is only for a hidden callsign
/// and never has the letters.
#[test]
fn the_learning_view_says_where_a_callsign_is_from() {
    // `finish` reveals the tail ("Show all" at the stop), so the blind mode is read before it
    let run = |cfg: &str, finish: bool| -> serde_json::Value {
        let mut s = Session::new(
            &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
            &assets(),
        )
        .unwrap();
        s.set_learn(cfg).unwrap();
        for b in scene("scene-ragchew-8k.wav").chunks(2048) {
            s.push_audio(b);
        }
        if finish {
            s.finish();
        }
        serde_json::from_str(&s.take_learn().expect("a snapshot")).unwrap()
    };
    let origins = |v: &serde_json::Value| -> Vec<serde_json::Value> {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|r| r["origins"].as_array().unwrap().clone())
            .collect()
    };
    let on = run(
        r#"{"on":true,"unit":"words","lag":0,"origin":true,"unreadable_below":0.3}"#,
        true,
    );
    let dl = origins(&on)
        .into_iter()
        .find(|o| o["call"] == "DL1ABC")
        .expect("DL1ABC has a line");
    assert_eq!(dl["country"], "Fed. Rep. of Germany");
    assert_eq!(
        (
            dl["cq_zone"].as_u64(),
            dl["prefix"].as_str(),
            dl["suffix"].as_str()
        ),
        (Some(14), Some("DL1"), Some("ABC"))
    );
    assert_eq!(dl["hint"], false);
    let off = run(r#"{"on":true,"unit":"words","lag":0,"origin":false}"#, true);
    assert!(origins(&off).is_empty(), "the line is off");
    // the blind mode hides everything and the hint is not given there
    let blind = run(
        r#"{"on":true,"unit":"blind","lag":0,"origin":true,"origin_hint":true}"#,
        false,
    );
    assert!(
        origins(&blind).is_empty(),
        "nothing is revealed and no hint"
    );
}

/// T49.14: a station that sends the same over again and again: the second and third are counted ("this is the Nth time") and their text is
/// hidden until "Show all"; a third over of another callsign is no repeat; with the switch off nothing is counted.
#[test]
fn the_learning_view_counts_repeats_and_holds_their_text() {
    use cw_core::rng::Rng;
    use cw_sim::fading::Fading;
    use cw_sim::keying::Fist;
    use cw_sim::render::render;
    use cw_sim::rx::RxParams;
    use cw_sim::scenario::{Scenario, Station};
    use cw_sim::tx::TxParams;
    let clip = |text: &str, seed: u64, lead: f64| -> Vec<f32> {
        let mut rng = Rng::from_seed(seed);
        let _ = rng.next_u64();
        let sc = Scenario {
            seed,
            lead_in_s: lead,
            lead_out_s: 0.0,
            min_content_s: 0.0,
            primary: Station {
                text: text.to_string(),
                fist: Fist::machine(18.0),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db: 25.0,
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
        samples.iter().flat_map(|&x| [x; 6]).collect()
    };
    let mut audio = Vec::new();
    for (i, t) in [
        "CQ CQ CQ DE SP9ABC SP9ABC K",
        "CQ CQ CQ DE SP9ABC SP9ABC K",
        "CQ CQ CQ DE SP9ABC SP9ABC K",
        "SP9ABC DE DL1XYZ DL1XYZ UR 5NN 5NN BK",
    ]
    .iter()
    .enumerate()
    {
        audio.extend(clip(t, 70 + i as u64, if i == 0 { 1.0 } else { 5.0 }));
    }
    audio.extend(vec![0.0f32; 48000 * 4]);
    let run = |cfg: &str, show_all: bool| -> Vec<(Option<u64>, bool, String)> {
        let mut s = Session::new(
            &parse_config(r#"{"mode":"single","max_channels":8}"#).unwrap(),
            &assets(),
        )
        .unwrap();
        s.set_learn(cfg).unwrap();
        let mut last = String::new();
        for b in audio.chunks(2048) {
            s.push_audio(b);
            // the page takes it after every push: the chain of overs is made from these
            if let Some(j) = s.take_learn() {
                last = j;
            }
        }
        if show_all {
            s.learn_show_all();
        }
        if let Some(j) = s.take_learn() {
            last = j;
        }
        let v: serde_json::Value = serde_json::from_str(&last).unwrap();
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let text: String = r["raw"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|i| i["revealed"] == true)
                    .map(|i| i["text"].as_str().unwrap().to_string())
                    .collect();
                (r["repeat"].as_u64(), r["held"] == true, text)
            })
            .collect()
    };
    let on = r#"{"on":true,"unit":"words","lag":0,"repeats":true}"#;
    let rows = run(on, false);
    // the view shows the last three overs: the second and third CQ and the answer
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0].0, Some(2));
    assert_eq!(rows[1].0, Some(3));
    assert_eq!(rows[2].0, None, "another over is no repeat: {rows:?}");
    assert!(
        rows[0].1 && rows[0].2.is_empty(),
        "held and hidden: {rows:?}"
    );
    assert!(rows[1].1 && rows[1].2.is_empty(), "{rows:?}");
    assert!(!rows[2].2.is_empty(), "the answer is read as usual");
    // "Show all" lets the text go, the count stays
    let shown = run(on, true);
    assert_eq!(shown[1].0, Some(3));
    assert!(!shown[1].1 && !shown[1].2.is_empty(), "{shown:?}");
    // the switch off: nothing is counted or held
    let off = run(
        r#"{"on":true,"unit":"words","lag":0,"repeats":false}"#,
        false,
    );
    assert!(off.iter().all(|r| r.0.is_none() && !r.1), "{off:?}");
}

/// T49.15: the trace of speed and strength under the last row: its window is the last row, the points are in stream time and the speed of a
/// machine-keyed scene is read; with the switch off the trace is taken away.
#[test]
fn the_learning_view_has_a_trace_of_speed_and_strength() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    s.set_learn(r#"{"on":true,"unit":"words","lag":0,"trace":true}"#)
        .unwrap();
    let mut last = None;
    for b in scene("scene-ragchew-8k.wav").chunks(2048) {
        s.push_audio(b);
        let _ = s.take_learn();
        if let Some(j) = s.take_trace() {
            last = Some(j);
        }
    }
    let v: serde_json::Value = serde_json::from_str(&last.expect("a trace")).unwrap();
    let pts = v["points"].as_array().unwrap();
    assert!(pts.len() >= 3, "{v}");
    assert!(v["t1"].as_f64().unwrap() > v["t0"].as_f64().unwrap());
    assert!(
        pts.iter().all(|p| p.as_array().unwrap().len() == 3),
        "[t, wpm, snr]"
    );
    assert!(
        pts.iter()
            .any(|p| p[1].as_f64().is_some_and(|w| w > 5.0 && w < 60.0)),
        "a speed is read: {v}"
    );
    // nothing new: not sent again; the switch off takes it away
    assert!(s.take_trace().is_none());
    s.set_learn(r#"{"trace":false}"#).unwrap();
    assert_eq!(s.take_trace().as_deref(), Some("null"));
    assert!(s.take_trace().is_none());
}

/// T49.17: the class of the hand of the operator under the last row: it asks the engine for the key-down stretches by itself, names a class
/// and the number it comes from, and with the switch off it is taken away.
#[test]
fn the_learning_view_names_the_hand_of_the_operator() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    s.set_learn(r#"{"on":true,"unit":"words","lag":0,"hand":true}"#)
        .unwrap();
    let mut seen: Vec<serde_json::Value> = Vec::new();
    for b in scene("scene-ragchew-8k.wav").chunks(2048) {
        s.push_audio(b);
        let _ = s.take_learn();
        if let Some(j) = s.take_hand() {
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            if !v.is_null() {
                seen.push(v);
            }
        }
    }
    assert!(!seen.is_empty(), "a class was shown at least once");
    for v in &seen {
        let class = v["class"].as_str().unwrap();
        assert!(class == "even" || class == "manual", "{v}");
        assert!(v["dots"].as_u64().unwrap() >= 12, "{v}");
        assert!(v["dot_cv"].as_f64().unwrap() >= 0.0, "{v}");
        assert!(v.get("text").is_none(), "no text of the station: {v}");
    }
    // nothing new: not sent again; the switch off takes it away
    assert!(s.take_hand().is_none());
    s.set_learn(r#"{"hand":false}"#).unwrap();
    assert_eq!(s.take_hand().as_deref(), Some("null"));
    assert!(s.take_hand().is_none());
}

/// T49.20: Farnsworth asks the engine for the key-down stretches by itself and makes a plan of gaps (between characters and between words)
/// from the stretches of a real decoding; with the factor 1 there is no plan, and a new plan comes only when stretches came in.
#[test]
fn farnsworth_makes_a_plan_from_the_key_stretches_of_a_scene() {
    let mut s = Session::new(
        &parse_config(r#"{"mode":"fixed","workspace":"ragchew"}"#).unwrap(),
        &assets(),
    )
    .unwrap();
    assert!(s.farnsworth_plan().is_empty(), "off by default");
    s.set_learn(r#"{"on":true,"unit":"words","lag":0,"farns":2.0}"#)
        .unwrap();
    let mut versions = 0;
    let mut last = s.farnsworth_version();
    for b in scene("scene-ragchew-8k.wav").chunks(2048) {
        s.push_audio(b);
        let _ = s.take_learn();
        if s.farnsworth_version() != last {
            versions += 1;
            last = s.farnsworth_version();
        }
    }
    assert!(versions > 10, "stretches came in: {versions}");
    let plan = s.farnsworth_plan();
    assert!(
        plan.len() >= 30 && plan.len().is_multiple_of(3),
        "{}",
        plan.len()
    );
    let mut prev_end = 0.0;
    for g in plan.chunks(3) {
        // sorted, apart, and each gap doubled (factor 2)
        assert!(g[0] >= prev_end && g[1] > g[0], "{g:?}");
        assert!(((g[1] - g[0]) - g[2]).abs() <= 1.0, "{g:?}");
        prev_end = g[1];
    }
    s.set_learn(r#"{"farns":1.0}"#).unwrap();
    assert!(s.farnsworth_plan().is_empty());
}
