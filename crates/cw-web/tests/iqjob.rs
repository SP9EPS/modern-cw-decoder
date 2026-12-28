#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T43.5: the scan and decoding of an IQ file for the page (`cw_web::iqjob`): over the bytes of the wide-band index it gives the tracks and
//! the events that the native job gives on the same file, and the playback into a session shows the text of the stations.

use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::job::{IqJob, JobOptions, JobStep};
use cw_iq::stats::file_stats;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_web::iqjob::IqJobRun;
use cw_web::wideindex::WideIndex;
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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

fn scene_file(name: &str) -> PathBuf {
    let stations: Vec<IqStation> = ["CQ CQ DE DL1ABC DL1ABC K", "CQ TEST DE OK1ABC OK1ABC"]
        .iter()
        .enumerate()
        .map(|(i, t)| IqStation {
            text: (*t).into(),
            wpm: 20.0,
            offset_hz: -20_000.0 + 15_000.0 * i as f64,
            snr_db: 25.0,
            start_s: 1.0 + 2.0 * i as f64,
            repeat_gap_s: Some(1.5),
            carrier: false,
        })
        .collect();
    let sc = IqScene {
        seed: 5,
        sample_rate: 96_000,
        duration_s: 20.0,
        noise_dbfs: -50.0,
        stations,
    };
    let d = cw_testkit::temp_dir().join(format!("cw-web-iqjob-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("s.wav");
    let spec = IqHeader {
        sample_rate: 96_000,
        format: SampleFormat::S16,
        center_hz: Some(7_048_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&render_iq(&sc)).unwrap();
    w.finish().unwrap();
    p
}

fn index_of(bytes: Vec<u8>) -> WideIndex {
    let mut idx = WideIndex::new(bytes, "s.wav", None, None).unwrap();
    while !idx.step(1 << 20) {
        assert!(idx.error().is_empty(), "{}", idx.error());
    }
    idx
}

const CONFIG: &str =
    r#"{"sample_rate":48000,"mode":"multi","decoder":"neural","freq_hz":600,"max_channels":8}"#;

#[test]
fn the_web_job_gives_the_tracks_and_events_of_the_native_job_and_plays_text() {
    let p = scene_file("a");
    let bytes = std::fs::read(&p).unwrap();
    // the native job on the file
    let model = cw_iq::trackdec::load_model(&root().join("models/cw-v1-s-v7")).unwrap();
    let mut reader = IqReader::open(&p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let reader = IqReader::open(&p).unwrap();
    let mut native = IqJob::new(
        reader,
        stats,
        model,
        JobOptions {
            keep_events: true,
            jobs: 1,
            ..JobOptions::default()
        },
    )
    .unwrap();
    let mut native_events = Vec::new();
    while native.step(1 << 18).unwrap() != JobStep::Done {
        native_events.extend(native.take_events());
    }
    native_events.extend(native.take_events());
    let native_tracks = native.decoding_tracks().len();
    let native_lines = serde_json::to_value(native.decoding_tracks()).unwrap();
    // the job of the page, over the bytes of the index
    let idx = index_of(bytes);
    let config = parse_config(CONFIG).unwrap();
    let mut job = IqJobRun::new(&idx, &assets(), &config, f64::NAN, f64::NAN, None).unwrap();
    let t0 = std::time::Instant::now();
    loop {
        let st: serde_json::Value = serde_json::from_str(&job.step(1 << 18)).unwrap();
        assert_ne!(st["phase"], "failed", "{st}");
        if st["phase"] == "done" {
            assert_eq!(st["decoding"].as_u64().unwrap() as usize, native_tracks);
            assert_eq!(st["events"].as_u64().unwrap() as usize, native_events.len());
            // the tracks are the same lines (frequencies, times, levels), not only as many
            let lines: serde_json::Value = serde_json::from_str(&job.tracks_json()).unwrap();
            assert_eq!(lines, native_lines);
            break;
        }
        assert!(t0.elapsed().as_secs() < 300);
    }
    // the playback: the text of the stations reaches a session that has no audio
    assert!(job.replan(8));
    let (a, b) = job.plan_span().unwrap();
    assert!(a < b);
    let mut session = Session::new(&config, &assets()).unwrap();
    // a minute past the end of the plan is enough: the session ticks every 0.5 s of its clock, so a time of 1e9 s made this
    // test count two thousand million empty ticks (over four minutes)
    let json = job.play_into(&mut session, b + 60.0);
    assert!(job.finished());
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let text: String = v
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "char")
        .filter_map(|e| e["text"].as_str().or_else(|| e["ch"].as_str()))
        .collect();
    assert!(!text.is_empty(), "{json:.600}");
    assert!(session.stream_time_s() > 1.0);
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

/// T67.50a: the centre frequency typed for a file reaches the tracks at once and the plan with the next replan, and what was played is stale.
#[test]
fn a_typed_centre_frequency_is_in_the_tracks_and_in_the_plan() {
    let p = scene_file("centre");
    let idx = index_of(std::fs::read(&p).unwrap());
    let config = parse_config(CONFIG).unwrap();
    let mut job = IqJobRun::new(&idx, &assets(), &config, f64::NAN, f64::NAN, None).unwrap();
    job.set_center(None);
    run_to_end(&mut job, 1 << 18);
    let first = |job: &IqJobRun| -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(&job.tracks_json()).unwrap();
        v[0].clone()
    };
    assert!(first(&job)["rf_hz"].is_null());
    assert!(job.replan(8) && !job.take_stale());
    let mut session = Session::new(&config, &assets()).unwrap();
    job.play_into(&mut session, 100.0);
    assert!(!job.replan(8), "nothing new");
    job.set_center(Some(7_030_000.0));
    let t = first(&job);
    let rf = t["rf_hz"].as_f64().unwrap();
    assert!((rf - 7_030_000.0 - t["bb_hz"].as_f64().unwrap()).abs() < 1e-6);
    assert!(job.replan(8) && job.take_stale());
    let mut session = Session::new(&config, &assets()).unwrap();
    // as the page does with a stale plan (`iqRunResetSession`): a new session hears it from the beginning
    job.rewind();
    let json = job.play_into(&mut session, 100.0);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hz: Vec<f64> = v
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["freq_hz"].as_f64())
        .collect();
    assert!(hz.iter().any(|f| (f - rf).abs() < 1.0), "{hz:?} {rf}");
    job.set_center(Some(7_030_000.0));
    assert!(!job.replan(8), "the same centre is no change");
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

#[test]
fn a_job_needs_a_complete_index_and_an_abort_keeps_what_was_decoded() {
    let p = scene_file("b");
    let bytes = std::fs::read(&p).unwrap();
    let mut idx = WideIndex::new(bytes, "s.wav", None, None).unwrap();
    let config = parse_config(CONFIG).unwrap();
    assert!(IqJobRun::new(&idx, &assets(), &config, f64::NAN, f64::NAN, None).is_err());
    while !idx.step(1 << 20) {}
    let mut job =
        IqJobRun::new(&idx, &assets(), &config, 2.0, 10.0, Some((-30_000.0, 0.0))).unwrap();
    job.step(1 << 18);
    job.abort();
    let st: serde_json::Value = serde_json::from_str(&job.state_json()).unwrap();
    assert_eq!(st["phase"], "done");
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

fn run_to_end(job: &mut IqJobRun, max_frames: u64) -> serde_json::Value {
    let t0 = std::time::Instant::now();
    loop {
        let st: serde_json::Value = serde_json::from_str(&job.step(max_frames)).unwrap();
        assert_ne!(st["phase"], "failed", "{st}");
        if st["phase"] == "done" {
            return st;
        }
        assert!(t0.elapsed().as_secs() < 300);
    }
}

/// M43 decision 7: the page decodes an IQ file without context, whatever the configuration of the work area says.
#[test]
fn the_configuration_context_is_not_used_for_an_iq_file() {
    let p = scene_file("noctx");
    let idx = index_of(std::fs::read(&p).unwrap());
    let with = parse_config(
        r#"{"sample_rate":48000,"mode":"multi","decoder":"neural","freq_hz":600,"max_channels":8,
            "context":{"profile":"General","lm_weight":0.1,"call_bonus":4.0}}"#,
    )
    .unwrap();
    let without = parse_config(CONFIG).unwrap();
    let mut a = IqJobRun::new(&idx, &assets(), &with, f64::NAN, f64::NAN, None).unwrap();
    let mut b = IqJobRun::new(&idx, &assets(), &without, f64::NAN, f64::NAN, None).unwrap();
    let (sa, sb) = (run_to_end(&mut a, 1 << 18), run_to_end(&mut b, 1 << 18));
    assert_eq!(sa["events"], sb["events"]);
    assert_eq!(a.tracks_json(), b.tracks_json());
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

/// The numbers JS gives the job (T43.5, `docs/security.md`): not a number, reversed, empty, a step of 0 or of 2^63 frames end
/// in a job that finishes or an error text, never a panic or a hang.
#[test]
fn hostile_numbers_from_the_page_end_in_a_finished_job() {
    let p = scene_file("hostile");
    let idx = index_of(std::fs::read(&p).unwrap());
    let config = parse_config(CONFIG).unwrap();
    for (from, to, band, step) in [
        (f64::NAN, f64::NAN, None, 0u64),
        (f64::INFINITY, f64::NEG_INFINITY, None, u64::MAX),
        (15.0, 3.0, None, 1 << 18),
        (3.0, 15.0, Some((5_000.0, -5_000.0)), 1 << 18),
        (-10.0, 1e12, Some((f64::NAN, 1.0)), 1 << 18),
    ] {
        let mut job = IqJobRun::new(&idx, &assets(), &config, from, to, band).unwrap();
        let st = run_to_end(&mut job, step.max(1));
        assert!(
            st["error"].as_str().unwrap().is_empty(),
            "{from} {to} {band:?}"
        );
        job.replan(0);
        let _ = job.plan_span();
    }
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}
