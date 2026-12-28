#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests of `cw-cli bench --suite stress-v1` (T11.1).

use std::path::PathBuf;
use std::process::{Command, Output};

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-cli-stress-{}-{name}.json", std::process::id()))
}

fn bench(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["bench", "--suite", "stress-v1"])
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
fn classic_structure_and_intervals() {
    let p = tmp("structure");
    let o = bench(&[
        "--clips",
        "2",
        "--conds",
        "detune,text",
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = read(&p);
    assert_eq!(v["suite"], "stress-v1");
    assert_eq!(v["clips_per_cell"], 2);
    assert_eq!(v["bootstrap"]["reps"], 2000);
    let cells = v["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 10); // 7 detune cells and 3 text cells
    for c in cells {
        for key in ["cer", "cer_nospace", "call_acc", "call_precision_raw"] {
            assert!(c[key].is_number(), "{key}");
        }
        let lo_hi = |k: &str| {
            let a = c[k].as_array().unwrap();
            (a[0].as_f64().unwrap(), a[1].as_f64().unwrap())
        };
        let (lo, hi) = lo_hi("cer_ci");
        let cer = c["cer"].as_f64().unwrap();
        assert!(lo <= cer + 1e-12 && cer <= hi + 1e-12, "{}", c["name"]);
        // ignoring spaces never raises the error count
        assert!(c["cer_nospace"].as_f64().unwrap() <= cer + 0.5);
        // T11.6: precision versus coverage; coverage 100% is the raw precision
        let cov = c["call_precision_at_coverage"].as_array().unwrap();
        assert_eq!(cov.len(), 3);
        assert_eq!(cov[2]["taken"], c["call_precision_total"]);
        assert_eq!(cov[2]["correct"], c["call_precision_ok"]);
    }
    assert_eq!(v["clips"].as_array().unwrap().len(), 20);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("### detune") && out.contains("False characters per minute"));
    // fewer than 50 clips: a warning, not a failure
    assert!(String::from_utf8_lossy(&o.stderr).contains("50"));
}

#[test]
fn threads_and_repeat_give_identical_results() {
    let run = |threads: &str, name: &str| {
        let p = tmp(name);
        let o = bench(&[
            "--clips",
            "1",
            "--conds",
            "detune,qrm",
            "--threads",
            threads,
            "--out",
            p.to_str().unwrap(),
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        read(&p)
    };
    let a = run("1", "a");
    let b = run("4", "b");
    let c = run("4", "c");
    assert_eq!(a["cells"], b["cells"]);
    assert_eq!(a["clips"], b["clips"]);
    assert_eq!(b["cells"], c["cells"]);
}

#[test]
fn paired_qrm_cells_use_the_same_clips_and_report_station_offsets() {
    let p = tmp("qrm");
    let o = bench(&[
        "--clips",
        "1",
        "--conds",
        "qrm",
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = read(&p);
    let clips = v["clips"].as_array().unwrap();
    let find = |name: &str| clips.iter().find(|c| c["cell"] == name).unwrap();
    assert_eq!(
        find("qrm+3-fixed")["qrm_offset_hz_and_rel_db"],
        find("qrm+3-auto")["qrm_offset_hz_and_rel_db"]
    );
    assert_eq!(
        find("qrm+3-fixed")["qrm_offset_hz_and_rel_db"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let modes: Vec<_> = v["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["mode"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(modes, ["fixed", "auto", "fixed", "auto"]);
}

#[test]
fn neural_tiny_model_runs() {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
    let p = tmp("neural");
    let o = bench(&[
        "--clips",
        "1",
        "--decoder",
        "neural",
        "--model",
        model,
        "--conds",
        "gap",
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = read(&p);
    assert!(v["decoder"].as_str().unwrap().starts_with("neural:"));
    assert_eq!(v["cells"].as_array().unwrap().len(), 3);
}

#[test]
fn unknown_group_and_context_flags_fail() {
    let o = bench(&["--clips", "1", "--conds", "nonsense"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("unknown group"));
    let o = bench(&["--clips", "1", "--tune"]);
    assert!(!o.status.success());
}

#[test]
fn stream_cells_report_errors_per_minute() {
    let p = tmp("stream");
    let o = bench(&[
        "--clips",
        "1",
        "--conds",
        "stream",
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = read(&p);
    let cells = v["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 2);
    for c in cells {
        let m = c["cer_by_minute"].as_array().unwrap();
        assert!(m.len() >= 5, "{}", c["name"]);
        // the per-minute errors add up to the cell's errors
        let total: u64 = m.iter().map(|b| b["errors"].as_u64().unwrap()).sum();
        assert_eq!(total, c["errors"].as_u64().unwrap(), "{}", c["name"]);
    }
}

/// T21.13: `--dump-clips` writes the reference and decoded text of every clip (optionally of the
/// cells whose name contains `--dump-cell`) and changes no number of the result.
#[test]
fn dump_clips_gives_the_texts_and_does_not_change_the_result() {
    let (plain, dumped, dump) = (tmp("dump-plain"), tmp("dump-out"), tmp("dump-clips"));
    let base = ["--clips", "2", "--conds", "gap", "--threads", "2"];
    let o = bench(&[&base[..], &["--out", plain.to_str().unwrap()]].concat());
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = bench(
        &[
            &base[..],
            &[
                "--out",
                dumped.to_str().unwrap(),
                "--dump-clips",
                dump.to_str().unwrap(),
                "--dump-cell",
                "wordgap-4",
            ],
        ]
        .concat(),
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (a, b) = (read(&plain), read(&dumped));
    let strip = |mut v: serde_json::Value| {
        for k in ["wall_s", "realtime_factor"] {
            v.as_object_mut().unwrap().remove(k);
        }
        for c in v["cells"].as_array_mut().unwrap() {
            c.as_object_mut().unwrap().remove("wall_s");
        }
        v
    };
    assert_eq!(strip(a), strip(b));
    let rows = read(&dump);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2); // two clips of the one cell
    for (k, r) in rows.iter().enumerate() {
        assert_eq!(r["cell"], "wordgap-4");
        assert_eq!(r["clip"], k);
        assert!(r["reference"].as_str().unwrap().contains(' '));
        assert!(r["decoded"].is_string() && r["errors"].is_u64());
    }
}
