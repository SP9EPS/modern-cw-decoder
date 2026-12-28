#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-cli-bench-{}-{name}.json", std::process::id()))
}

fn bench(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("bench")
        .args(args)
        .output()
        .unwrap()
}

fn read(p: &PathBuf) -> serde_json::Value {
    let v = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    std::fs::remove_file(p).ok();
    v
}

#[test]
fn quick_awgn_structure_and_sanity() {
    let p = tmp("quick");
    let o = bench(&["--quick", "--conds", "awgn", "--out", p.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = read(&p);
    assert_eq!(v["cells"].as_array().unwrap().len(), 45);
    let by = v["by_cond_snr"].as_array().unwrap();
    assert_eq!(by.len(), 9);
    assert_eq!(v["suite"], "synthetic-v1");
    assert_eq!(v["clips_per_cell"], 2);
    let cer = |snr: f64| {
        by.iter()
            .find(|e| e["snr_db"].as_f64() == Some(snr))
            .unwrap()["cer"]
            .as_f64()
            .unwrap()
    };
    assert!(cer(20.0) < 0.15, "{}", cer(20.0));
    assert!(cer(-12.0) > 0.5, "{}", cer(-12.0));
    // T11.6: intervals, CER without spaces, raw precision, precision versus coverage
    assert_eq!(v["bootstrap"]["reps"], 2000);
    for e in by {
        let cer = e["cer"].as_f64().unwrap();
        let ci = e["cer_ci"].as_array().unwrap();
        let (lo, hi) = (ci[0].as_f64().unwrap(), ci[1].as_f64().unwrap());
        assert!(lo <= cer + 1e-12 && cer <= hi + 1e-12, "{e}");
        assert!(e["cer_nospace"].is_number() && e["cer_nospace_ci"].is_array());
        assert!(
            e["call_precision_total"].as_u64().unwrap() >= e["call_precision_ok"].as_u64().unwrap()
        );
    }
    let cov = v["call_precision_at_coverage"].as_array().unwrap();
    assert_eq!(cov.len(), 3);
    let taken: Vec<u64> = cov.iter().map(|c| c["taken"].as_u64().unwrap()).collect();
    assert!(taken[0] <= taken[1] && taken[1] <= taken[2], "{taken:?}");
    // coverage 100% is the raw precision summed over the SNRs
    let (ok, tot) = by.iter().fold((0, 0), |(a, b), e| {
        (
            a + e["call_precision_ok"].as_u64().unwrap(),
            b + e["call_precision_total"].as_u64().unwrap(),
        )
    });
    assert_eq!((cov[2]["correct"].as_u64().unwrap(), taken[2]), (ok, tot));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("CER [%]") && out.contains("False characters per minute"));
    assert!(out.contains("CER without spaces [%]") && out.contains("precision at coverage"));
}

#[test]
fn threads_and_repeat_give_identical_cells() {
    let run = |threads: &str, name: &str| {
        let p = tmp(name);
        let o = bench(&[
            "--clips",
            "1",
            "--conds",
            "awgn,qsb",
            "--threads",
            threads,
            "--out",
            p.to_str().unwrap(),
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        read(&p)
    };
    let (a, b, c) = (run("1", "t1"), run("4", "t4"), run("4", "t4b"));
    assert_eq!(a["cells"], b["cells"]);
    assert_eq!(b["cells"], c["cells"]);
    assert_eq!(a["by_cond_snr"], b["by_cond_snr"]);
    assert_eq!(a["false_chars_per_min"], b["false_chars_per_min"]);
}

#[test]
fn unknown_suite_decoder_or_cond_fail() {
    for args in [
        vec!["--suite", "nope", "--quick"],
        vec!["--decoder", "nope", "--quick"],
        vec!["--conds", "nope", "--quick"],
    ] {
        let o = bench(&args);
        assert!(!o.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("unknown"),
            "{args:?}"
        );
    }
}

#[test]
fn neural_bench_records_model_name() {
    let p = tmp("neural");
    let o = bench(&[
        "--quick",
        "--conds",
        "awgn",
        "--decoder",
        "neural",
        "--model",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny"),
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(&p)["decoder"], "neural:tiny");
}

#[test]
fn neural_bench_defaults_to_the_product_model() {
    let o = bench(&["--help"]);
    assert!(o.status.success());
    let help = String::from_utf8_lossy(&o.stdout);
    assert!(
        help.contains("[default: models/cw-v1-s-v7]"),
        "bench --help does not name the default model: {help}"
    );
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

#[test]
fn oov_suite_needs_context_and_context_needs_neural_and_lm() {
    let o = bench(&["--suite", "oov-v1"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("oov-v1"), "{}", stderr(&o));
    let o = bench(&["--context", "--lm", "models/lm-v1.json"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("neural"), "{}", stderr(&o));
    let o = bench(&[
        "--context",
        "--decoder",
        "neural",
        "--model",
        "../../testdata/model-tiny",
    ]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("--lm"), "{}", stderr(&o));
    let o = bench(&["--suite", "nope"]);
    assert!(!o.status.success());
}

fn context_run(extra: &[&str], tag: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    context_run_threads(extra, tag, "4")
}

fn context_run_threads(extra: &[&str], tag: &str, threads: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (out, clips, dump) = (
        tmp(&format!("{tag}-out")),
        tmp(&format!("{tag}-clips")),
        tmp(&format!("{tag}-dump")),
    );
    let mut args = vec![
        "--suite",
        "contest-zone-v1",
        "--clips",
        "1",
        "--decoder",
        "neural",
        "--model",
        "../../testdata/model-tiny",
        "--context",
        "--lm",
        "../../models/lm-v1.json",
        "--threads",
        threads,
    ];
    args.extend_from_slice(extra);
    let (o, c, d) = (
        out.to_str().unwrap().to_string(),
        clips.to_str().unwrap().to_string(),
        dump.to_str().unwrap().to_string(),
    );
    args.extend_from_slice(&["--out", &o, "--clips-out", &c, "--dump-clips", &d]);
    let r = bench(&args);
    // the untrained test model fails the guard of the context (exit 1 after the files are written)
    assert!(
        r.status.success() || String::from_utf8_lossy(&r.stdout).contains("GUARD FAILED"),
        "{}",
        stderr(&r)
    );
    let read_bytes = |p: &PathBuf| {
        let b = std::fs::read(p).unwrap();
        std::fs::remove_file(p).ok();
        b
    };
    (read_bytes(&out), read_bytes(&clips), read_bytes(&dump))
}

#[test]
fn timeline_out_changes_no_other_output_and_is_deterministic() {
    let plain = context_run(&[], "tl-plain");
    let (t1, t2) = (tmp("tl-a"), tmp("tl-b"));
    let with1 = context_run(&["--timeline-out", t1.to_str().unwrap()], "tl-with1");
    // another number of threads: the same files (the times do not depend on the load)
    let with2 = context_run_threads(&["--timeline-out", t2.to_str().unwrap()], "tl-with2", "1");
    assert_eq!(plain.0, with1.0, "--out");
    assert_eq!(plain.1, with1.1, "--clips-out");
    assert_eq!(plain.2, with1.2, "--dump-clips");
    assert_eq!(with1, with2);
    let (a, b) = (
        std::fs::read_to_string(&t1).unwrap(),
        std::fs::read_to_string(&t2).unwrap(),
    );
    std::fs::remove_file(&t1).ok();
    std::fs::remove_file(&t2).ok();
    assert_eq!(a, b, "two runs write the same timeline");
    // one line per clip, in the order of the dump, with the decoded text of the dump
    let dump: serde_json::Value = serde_json::from_slice(&plain.2).unwrap();
    let dump = dump.as_array().unwrap();
    let lines: Vec<serde_json::Value> = a
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), dump.len());
    assert_eq!(lines.len(), 9 * 5);
    for (l, d) in lines.iter().zip(dump) {
        assert_eq!(l["cell"], d["cell"]);
        assert_eq!(l["clip"], d["clip"]);
        assert_eq!(l["decoded"], d["decoded"]);
        assert_eq!(l["decoded_raw"], d["decoded_raw"]);
        assert_eq!(l["reference"], d["reference"]);
        let reference = l["reference"].as_str().unwrap();
        assert_eq!(
            l["ref_chars"].as_array().unwrap().len(),
            reference.chars().filter(|c| *c != ' ').count()
        );
        // the Char events come out in the order of the stream: emit_s never decreases
        let emits: Vec<f64> = l["chars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c[2].as_f64().unwrap())
            .collect();
        assert!(emits.windows(2).all(|w| w[0] <= w[1]));
        for r in l["revisions"].as_array().unwrap() {
            assert!(r["emit_s"].as_f64().unwrap() >= r["t_end"].as_f64().unwrap());
            assert_eq!(
                r["ctx_chars"].as_array().unwrap().len(),
                r["ctx_tokens"].as_array().unwrap().len()
            );
        }
    }
}

#[test]
fn timeline_out_works_without_context_and_only_for_profile_suites() {
    let t = tmp("tl-noctx");
    let o = bench(&[
        "--suite",
        "contest-zone-v1",
        "--clips",
        "1",
        "--decoder",
        "neural",
        "--model",
        "../../testdata/model-tiny",
        "--threads",
        "4",
        "--timeline-out",
        t.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    let text = std::fs::read_to_string(&t).unwrap();
    std::fs::remove_file(&t).ok();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 45);
    assert!(
        lines
            .iter()
            .all(|l| l["revisions"].as_array().unwrap().is_empty()
                && l["decoded"] == l["decoded_raw"])
    );
    // another suite: a clear error
    let o = bench(&[
        "--suite",
        "synthetic-v1",
        "--quick",
        "--timeline-out",
        t.to_str().unwrap(),
    ]);
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("--timeline-out applies to the suites oov-v1, contest-zone-v1"),
        "{}",
        stderr(&o)
    );
    assert!(!t.exists());
}
