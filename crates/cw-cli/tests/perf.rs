#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

fn perf(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("perf")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn classic_and_neural_report_cpu_share() {
    let o = perf(&["--seconds", "10", "--channels", "2"]);
    assert!(o.status.success());
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("max channels open at once: 2"), "{out}");
    assert!(out.contains("one core needed for live use"), "{out}");
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
    let o = perf(&["--decoder", "neural", "--model", model, "--seconds", "10"]);
    assert!(o.status.success());
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("max channels open at once: 1"), "{out}");
    assert!(out.contains("one core needed for live use"), "{out}");
}

#[test]
fn bad_arguments_fail() {
    // more than the 32 channels of the engine, and a station above 3600 Hz (400 + 150 * 22 = 3700)
    assert!(!perf(&["--channels", "33"]).status.success());
    assert!(!perf(&["--channels", "23"]).status.success());
    assert!(!perf(&["--channels", "2", "--base-hz", "3500"])
        .status
        .success());
    assert!(!perf(&["--channels", "2", "--spacing-hz", "0"])
        .status
        .success());
    // single mode is one channel
    assert!(!perf(&["--mode", "single", "--channels", "2"])
        .status
        .success());
    // the context needs the neural decoder
    assert!(!perf(&["--context"]).status.success());
    assert!(!perf(&["--seconds", "0"]).status.success());
    assert!(!perf(&["--channels", "0"]).status.success());
    assert!(!perf(&["--seconds=-1"]).status.success());
    assert!(!perf(&["--decoder", "nope"]).status.success());
    assert!(!perf(&["--decoder", "neural", "--model", "no/such"])
        .status
        .success());
}

#[test]
fn json_output_feeds_perf_compare() {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
    let o = perf(&[
        "--decoder",
        "neural",
        "--model",
        model,
        "--seconds",
        "10",
        "--channels",
        "2",
        "--json",
    ]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["decoder"], "neural");
    assert_eq!(v["model_name"], "tiny");
    assert_eq!(v["channels"], 2);
    assert!(v["core_percent_per_channel"].as_f64().unwrap() > 0.0);
    assert!(v["realtime_factor"].as_f64().unwrap() > 1.0);
    let dir = cw_testkit::temp_dir().join(format!("cw-perf-json-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cur = dir.join("cur.json");
    std::fs::write(&cur, &o.stdout).unwrap();
    let compare = |base: &std::path::Path, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cw-cli"))
            .args([
                "perf-compare",
                cur.to_str().unwrap(),
                base.to_str().unwrap(),
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    assert!(compare(&cur, &[]).status.success());
    // a baseline 4x cheaper makes the current result 4x too expensive: error
    let mut cheap = v.clone();
    cheap["core_percent_per_channel"] =
        serde_json::json!(v["core_percent_per_channel"].as_f64().unwrap() / 4.0);
    let base = dir.join("base.json");
    std::fs::write(&base, cheap.to_string()).unwrap();
    assert_eq!(compare(&base, &[]).status.code(), Some(1));
    // 2x: only a warning
    cheap["core_percent_per_channel"] =
        serde_json::json!(v["core_percent_per_channel"].as_f64().unwrap() / 2.0);
    std::fs::write(&base, cheap.to_string()).unwrap();
    let o = compare(&base, &[]);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("warning"));
    // the absolute budget
    assert_eq!(
        compare(&cur, &["--budget", "0.000001"]).status.code(),
        Some(1)
    );
    std::fs::remove_dir_all(&dir).ok();
}

const TINY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
const SCP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../databases/MASTER.SCP");
const LM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/lm-v1.json");

fn json_of(args: &[&str]) -> serde_json::Value {
    let o = perf(args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn without_the_new_flags_the_json_has_the_old_keys_only() {
    let v = json_of(&[
        "--decoder",
        "neural",
        "--model",
        TINY,
        "--seconds",
        "5",
        "--json",
    ]);
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "audio_s",
            "channels",
            "core_percent",
            "core_percent_per_channel",
            "cpu",
            "decoder",
            "max_channels_open",
            "model",
            "model_name",
            "peak_memory_mib",
            "realtime_factor",
            "wall_s"
        ]
    );
}

#[test]
fn context_mode_and_station_flags_work_and_add_their_keys() {
    let ctx = json_of(&[
        "--decoder",
        "neural",
        "--model",
        TINY,
        "--seconds",
        "10",
        "--context",
        "--lm",
        LM,
        "--scp",
        SCP,
        "--json",
    ]);
    assert_eq!(ctx["context"], true);
    assert_eq!(ctx["mode"], "multi");
    assert!(ctx.get("base_hz").is_none());
    let single = json_of(&[
        "--decoder",
        "neural",
        "--model",
        TINY,
        "--seconds",
        "10",
        "--context",
        "--lm",
        LM,
        "--scp",
        SCP,
        "--mode",
        "single",
        "--json",
    ]);
    assert_eq!(single["mode"], "single");
    assert_eq!(single["channels"], 1);
    // more stations, closer together: 24 channels fit below 3600 Hz at 100 Hz spacing
    let many = json_of(&[
        "--seconds",
        "5",
        "--channels",
        "24",
        "--spacing-hz",
        "100",
        "--base-hz",
        "500",
        "--json",
    ]);
    assert_eq!(many["channels"], 24);
    assert_eq!(many["spacing_hz"], 100.0);
    assert_eq!(many["base_hz"], 500.0);
    assert!(many.get("context").is_none() && many.get("mode").is_none());
    // a context result is not comparable with one without
    let plain = json_of(&[
        "--decoder",
        "neural",
        "--model",
        TINY,
        "--seconds",
        "10",
        "--json",
    ]);
    let dir = cw_testkit::temp_dir().join(format!("cw-perf-ctx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("ctx.json"), dir.join("plain.json"));
    std::fs::write(&a, ctx.to_string()).unwrap();
    std::fs::write(&b, plain.to_string()).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["perf-compare", a.to_str().unwrap(), b.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_long_run_prints_a_row_for_ten_minutes_of_sound() {
    // T67.35: twelve minutes of noise with the classic decoder: two rows, the second one of two minutes
    let o = perf(&["--soak-hours", "0.2", "--soak", "noise", "--channels", "4"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = String::from_utf8(o.stdout).unwrap();
    let rows: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(rows.len(), 3, "{text}");
    assert!(rows.iter().all(|r| r.len() == rows[0].len()), "{text}");
    assert_eq!((rows[1][0], rows[2][0]), ("0.17", "0.20"));
    // the buffers of the engine do not grow with the sound
    let kib = |r: &[&str]| r[2].parse::<f64>().unwrap();
    assert!(kib(&rows[2]) <= 1.5 * kib(&rows[1]), "{text}");
    // a run without an end, or with more stations than one mode has
    assert!(!perf(&["--soak-hours", "0"]).status.success());
    assert!(!perf(&["--soak-hours", "0.1", "--channels", "17"])
        .status
        .success());
}
