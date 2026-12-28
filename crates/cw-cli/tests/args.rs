#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A wrong argument is an error with a message and a non-zero exit code (T60.2), not an empty result.

#[cfg(unix)]
use std::process::Stdio;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn fails_with(args: &[&str], word: &str) {
    let o = cli(args);
    assert!(!o.status.success(), "{args:?} succeeded");
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains(word), "{args:?}: {e}");
}

fn clip(tag: &str) -> String {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-args-{}-{tag}", std::process::id()));
    let o = cli(&[
        "gen",
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ DE SP9XYZ",
        "--snr",
        "-8",
        "--seed",
        "3",
    ]);
    assert!(
        o.status.success(),
        "gen --snr -8: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    d.join("clip-000003.wav").to_str().unwrap().to_string()
}

#[test]
fn tuning_arguments_out_of_range_are_refused() {
    let w = clip("tune");
    for f in ["0", "NaN", "inf", "1e9"] {
        fails_with(&["decode", &w, "--mode", "fixed", "--freq", f], "--freq");
    }
    fails_with(&["decode", &w, "--capture", "0"], "--capture");
    fails_with(
        &["decode", &w, "--mode", "multi", "--max-channels", "0"],
        "--max-channels",
    );
    let o = cli(&["decode", &w, "--mode", "fixed", "--freq", "650"]);
    assert!(o.status.success());
}

#[test]
fn context_weights_and_spot_limits_are_refused() {
    let w = clip("ctx");
    let ctx = [
        "decode",
        &w,
        "--decoder",
        "neural",
        "--context",
        "--lm",
        "../../models/lm-v1.json",
    ];
    for (flag, v) in [
        ("--lm-weight", "NaN"),
        ("--lm-weight", "1e30"),
        ("--lm-weight", "-1"),
        ("--call-bonus", "NaN"),
    ] {
        let mut a = ctx.to_vec();
        a.extend([flag, v]);
        fails_with(&a, flag);
    }
    fails_with(
        &[
            "decode",
            &w,
            "--spots-out",
            "/tmp/x.jsonl",
            "--qrg",
            "7030000",
            "--spots-min-confidence",
            "5",
        ],
        "--spots-min-confidence",
    );
    fails_with(
        &["decode", &w, "--spots-out", "/tmp/x.jsonl", "--qrg", "0"],
        "--qrg",
    );
}

#[test]
fn bridge_sdr_dial_outside_the_api_range_is_refused() {
    fails_with(
        &["bridge", "--port", "0", "--sdr", "--sdr-dial", "0"],
        "--sdr-dial",
    );
}

#[test]
fn bench_without_clips_and_empty_gate_compare_fail() {
    fails_with(&["bench", "--clips", "0"], "--clips");
    let d = cw_testkit::temp_dir().join(format!("cw-cli-args-gate-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("empty.json");
    std::fs::write(
        &f,
        r#"{"suite":"gate-v1","decoder":"classic","cells":[],"false_chars_per_min":0.0}"#,
    )
    .unwrap();
    let p = f.to_str().unwrap();
    fails_with(&["gate-compare", p, p], "no cells");
}

#[test]
fn bench_hears_later_sound_only_in_conversations_with_a_second_opinion() {
    let bench = ["bench", "--suite", "synthetic-v1", "--later-sound"];
    fails_with(&bench, "--later-sound needs --rolling and --second-lm");
}

#[test]
fn selftest_without_a_model_says_so() {
    let o = cli(&["selftest"]);
    assert!(o.status.success());
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("neural decoder was not checked"), "{out}");
    assert!(
        out.trim_end().ends_with("selftest: all checks PASS"),
        "{out}"
    );
    let o = cli(&["selftest", "--model", "/nonexistent/cw-v1-x"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("is not a directory"));
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_is_not_a_panic() {
    let w = clip("pipe");
    let mut c = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["decode", &w, "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert_eq!(
        o.status.code(),
        Some(141),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!String::from_utf8_lossy(&o.stderr).contains("panicked"));
}
