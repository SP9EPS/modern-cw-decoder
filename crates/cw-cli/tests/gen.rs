#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_engine::wav::read_wav;
use cw_sim::scenario::Labels;
use std::path::PathBuf;
use std::process::{Command, Output};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-test-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    d
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("gen")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn gen_text_clip() {
    let d = tmpdir("text");
    let o = run(&[
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ TEST",
        "--wpm",
        "20",
        "--snr",
        "20",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let labels: Labels =
        serde_json::from_str(&std::fs::read_to_string(d.join("clip-000000.json")).unwrap())
            .unwrap();
    assert_eq!(labels.text, "CQ TEST");
    let (x, sr) = read_wav(&d.join("clip-000000.wav")).unwrap();
    assert_eq!(sr, 8000);
    let want = labels.duration_s * 8000.0;
    assert!(
        (x.len() as f64 - want).abs() <= 1.0,
        "{} vs {want}",
        x.len()
    );
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(out.lines().count(), 1);
    assert_eq!(out.trim_end().split('\t').count(), 3);
    assert!(out.trim_end().ends_with("\tCQ TEST"));
    let sc = &labels.scenario;
    assert_eq!(sc.primary.fist, cw_sim::keying::Fist::machine(20.0));
    assert_eq!(sc.primary.tx, cw_sim::tx::TxParams::clean(600.0));
    assert_eq!(sc.primary.fading, cw_sim::fading::Fading::None);
    assert!(sc.qrm.is_empty() && sc.qrn.is_empty() && sc.carriers.is_empty());
    assert_eq!(sc.rx, cw_sim::rx::RxParams::default());
    assert!((sc.lead_in_s - 1.0).abs() < 1e-12 && (sc.lead_out_s - 1.0).abs() < 1e-12);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn gen_dist_numbers_and_determinism() {
    let a = tmpdir("a");
    let b = tmpdir("b");
    for d in [&a, &b] {
        let o = run(&[
            "--out",
            d.to_str().unwrap(),
            "--dist",
            "train-v1",
            "--count",
            "3",
            "--seed",
            "10",
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    for n in [10, 11, 12] {
        for ext in ["wav", "json"] {
            let name = format!("clip-{n:06}.{ext}");
            let (fa, fb) = (
                std::fs::read(a.join(&name)).unwrap(),
                std::fs::read(b.join(&name)).unwrap(),
            );
            assert_eq!(fa, fb, "{name}");
        }
    }
    assert!(!a.join("clip-000013.wav").exists());
    std::fs::remove_dir_all(&a).ok();
    std::fs::remove_dir_all(&b).ok();
}

#[test]
fn gen_errors() {
    let o = run(&[]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--out"));
    let d = tmpdir("bad");
    let o = run(&["--out", d.to_str().unwrap(), "--dist", "nope"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("unknown distribution"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn gen_rejects_invalid_values() {
    let d = tmpdir("inv");
    let o = d.to_str().unwrap();
    for args in [
        vec!["--out", o, "--text", "E", "--wpm", "0"],
        vec!["--out", o, "--text", "E", "--wpm=-5"],
        vec!["--out", o, "--text", "E", "--snr", "nan"],
        vec![
            "--out",
            o,
            "--text",
            "E",
            "--seed",
            "18446744073709551615",
            "--count",
            "2",
        ],
        vec!["--out", o, "--text", "E", "--dist", "nope"],
    ] {
        let r = run(&args);
        assert_eq!(
            r.status.code(),
            Some(if args.contains(&"--dist") { 2 } else { 1 }),
            "{args:?}"
        );
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn gen_from_scenario_file() {
    let a = tmpdir("sc-a");
    let b = tmpdir("sc-b");
    assert!(
        run(&["--out", a.to_str().unwrap(), "--text", "CQ", "--seed", "5"])
            .status
            .success()
    );
    let labels: Labels =
        serde_json::from_str(&std::fs::read_to_string(a.join("clip-000005.json")).unwrap())
            .unwrap();
    let f = a.join("scenario.json");
    std::fs::write(&f, serde_json::to_string(&labels.scenario).unwrap()).unwrap();
    let o = run(&[
        "--out",
        b.to_str().unwrap(),
        "--scenario",
        f.to_str().unwrap(),
        "--seed",
        "5",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        std::fs::read(a.join("clip-000005.wav")).unwrap(),
        std::fs::read(b.join("clip-000005.wav")).unwrap()
    );
    std::fs::remove_dir_all(&a).ok();
    std::fs::remove_dir_all(&b).ok();
}
