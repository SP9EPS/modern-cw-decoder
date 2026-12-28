#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-cli-gate-{}-{name}.json", std::process::id()))
}

fn gate(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("gate")
        .args(args)
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

#[test]
fn update_pass_and_tamper_detection() {
    let p = tmp("base");
    let ps = p.to_str().unwrap();
    let o = gate(&["--baseline", ps, "--update"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = gate(&["--baseline", ps]);
    assert!(o.status.success(), "{}{}", text(&o.stdout), text(&o.stderr));
    assert!(text(&o.stdout).contains("gate: PASS"));

    // lower the stored CER by 0.1 in one cell: the real result is now worse than baseline + 0.02
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let cer = v["cells"][5]["cer"].as_f64().unwrap();
    v["cells"][5]["cer"] = serde_json::json!(cer - 0.1);
    let (cond, snr) = (
        v["cells"][5]["cond"].as_str().unwrap().to_string(),
        v["cells"][5]["snr_db"].as_f64().unwrap(),
    );
    let bad = tmp("bad");
    std::fs::write(&bad, v.to_string()).unwrap();
    let o = gate(&["--baseline", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    let err = text(&o.stderr);
    assert!(
        err.contains(&cond) && err.contains(&format!("{snr:+.0} dB")) && err.contains("cer"),
        "{err}"
    );

    // missing cell in the baseline is an error, not silent agreement
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    v["cells"].as_array_mut().unwrap().remove(0);
    std::fs::write(&bad, v.to_string()).unwrap();
    let o = gate(&["--baseline", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("no cell"), "{}", text(&o.stderr));
    std::fs::remove_file(&p).ok();
    std::fs::remove_file(&bad).ok();
}

#[test]
fn improvement_warns_but_passes() {
    let p = tmp("impr");
    let ps = p.to_str().unwrap();
    assert!(gate(&["--baseline", ps, "--update"]).status.success());
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    for c in v["cells"].as_array_mut().unwrap() {
        let cer = c["cer"].as_f64().unwrap();
        c["cer"] = serde_json::json!(cer + 0.2);
    }
    std::fs::write(&p, v.to_string()).unwrap();
    let o = gate(&["--baseline", ps]);
    assert!(o.status.success());
    assert!(text(&o.stdout).contains("warning"), "{}", text(&o.stdout));
    std::fs::remove_file(&p).ok();
}

#[test]
fn unknown_decoder_and_missing_baseline_fail() {
    let o = gate(&["--baseline", "/nonexistent.json", "--decoder", "neural"]);
    assert!(!o.status.success());
    assert!(text(&o.stderr).contains("--model"));
    let o = gate(&[
        "--baseline",
        "/nonexistent.json",
        "--decoder",
        "neural",
        "--model",
        "no/such",
    ]);
    assert!(!o.status.success());
    assert!(text(&o.stderr).contains("loading"), "{}", text(&o.stderr));
    let o = gate(&["--baseline", "/nonexistent.json", "--decoder", "gpt"]);
    assert!(!o.status.success());
    assert!(text(&o.stderr).contains("unknown decoder"));
    let o = gate(&["--baseline", "/nonexistent.json"]);
    assert!(!o.status.success());
}

const TINY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn neural_gate_updates_passes_and_records_the_model_name() {
    let p = tmp("neural");
    let ps = p.to_str().unwrap();
    let o = gate(&[
        "--baseline",
        ps,
        "--decoder",
        "neural",
        "--model",
        TINY,
        "--update",
    ]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["decoder"], "neural:tiny");
    let o = gate(&["--baseline", ps, "--decoder", "neural", "--model", TINY]);
    assert!(o.status.success(), "{}{}", text(&o.stdout), text(&o.stderr));
    // a classic measurement must not be compared with a neural baseline
    let o = gate(&["--baseline", ps]);
    assert!(!o.status.success());
    assert!(text(&o.stderr).contains("decoder"), "{}", text(&o.stderr));
    std::fs::remove_file(&p).ok();
}

#[test]
fn gate_compare_passes_for_equal_files_and_fails_naming_the_cell() {
    let classic = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/gates/classic.json"
    );
    let o = cli(&["gate-compare", classic, classic]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stdout).contains("not worse"));
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(classic).unwrap()).unwrap();
    let cell = &mut v["cells"][5];
    let (cond, snr) = (
        cell["cond"].as_str().unwrap().to_string(),
        cell["snr_db"].as_f64().unwrap(),
    );
    cell["cer"] = serde_json::json!(cell["cer"].as_f64().unwrap() + 0.1);
    let worse = tmp("worse");
    std::fs::write(&worse, v.to_string()).unwrap();
    let o = cli(&["gate-compare", worse.to_str().unwrap(), classic]);
    assert_eq!(o.status.code(), Some(1));
    let err = text(&o.stderr);
    assert!(
        err.contains(&cond) && err.contains(&format!("{snr:+.0} dB")),
        "{err}"
    );
    // the same difference is accepted with a wide tolerance, and the other direction passes
    assert!(cli(&[
        "gate-compare",
        worse.to_str().unwrap(),
        classic,
        "--tolerance",
        "0.2"
    ])
    .status
    .success());
    assert!(cli(&["gate-compare", classic, worse.to_str().unwrap()])
        .status
        .success());
    assert!(!cli(&["gate-compare", "/nonexistent.json", classic])
        .status
        .success());
    // a NaN or negative tolerance must not turn the comparison into a pass
    for t in ["NaN", "-0.1"] {
        let o = cli(&[
            "gate-compare",
            worse.to_str().unwrap(),
            classic,
            "--tolerance",
            t,
        ]);
        assert!(!o.status.success(), "tolerance {t}");
    }
    std::fs::remove_file(&worse).ok();
}
