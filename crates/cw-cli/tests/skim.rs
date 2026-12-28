#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC1.4a: `cw-cli skim` on synthetic IQ files and on live sources.

use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// 2026-01-01 00:00:00 UTC.
const MIDNIGHT: f64 = 1_767_225_600.0;
const PPM: f64 = 23.5;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-skim-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A recording of one station that calls CQ with pauses.
fn record(path: &Path, seed: u64, rate: u32, center: f64, start: f64, secs: f64, call: &str) {
    let x = render_iq(&IqScene {
        seed,
        sample_rate: rate,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations: vec![IqStation {
            text: format!("CQ {call} {call}"),
            wpm: 30.0,
            offset_hz: 2_000.0,
            snr_db: 22.0,
            start_s: 0.3,
            repeat_gap_s: Some(3.0),
            carrier: false,
        }],
    });
    let spec = IqHeader {
        sample_rate: rate,
        format: SampleFormat::S16,
        center_hz: Some(center),
        start_unix: Some(start),
    };
    let mut w = IqWriter::create(path, &spec, BTreeMap::new()).unwrap();
    w.write(&x).unwrap();
    w.finish().unwrap();
}

fn config(path: &Path, workers: usize, devices: [&str; 2]) {
    let device = |d: &str| {
        if d.is_empty() {
            String::new()
        } else {
            format!("device = \"{d}\"\n")
        }
    };
    std::fs::write(
        path,
        format!(
            "max_tracks = 16\nworkers = {workers}\nppm = {PPM}\n\
             [[band]]\nname = \"40m\"\ncenter_hz = 7_020_000\nsample_rate = 16000\n{}\
             [[band]]\nname = \"20m\"\ncenter_hz = 14_030_000\nsample_rate = 24000\nppm = 0\n{}",
            device(devices[0]),
            device(devices[1])
        ),
    )
    .unwrap();
}

fn skim(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("skim")
        .args(args)
        .args([
            "--model",
            root().join("models/cw-v1-s-v7").to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The files of a directory, by name.
fn contents(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect()
}

fn lines(files: &BTreeMap<String, String>, prefix: &str) -> Vec<Value> {
    files
        .iter()
        .filter(|(n, _)| n.starts_with(prefix))
        .flat_map(|(_, t)| t.lines().map(|l| serde_json::from_str(l).unwrap()))
        .collect()
}

/// `spots_score.py` reads the spot files (it is not part of every copy of the repository).
fn the_score_tool_reads(dir: &Path, files: &BTreeMap<String, String>, n: usize) {
    let tool = root().join("tools/cqww");
    if !tool.join("spots_score.py").exists()
        || Command::new("python3").arg("--version").output().is_err()
    {
        eprintln!("SKIP: spots_score.py or python3 is not here");
        return;
    }
    let paths: Vec<PathBuf> = files
        .keys()
        .filter(|f| f.starts_with("spots-"))
        .map(|f| dir.join(f))
        .collect();
    let code = "import sys; sys.path.insert(0, sys.argv[1]); import spots_score as s; \
                print(len(s.load_our_spots(sys.argv[2:])))";
    let o = Command::new("python3")
        .arg("-B")
        .args(["-c", code])
        .arg(&tool)
        .args(&paths)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), n.to_string());
}

#[test]
fn a_replay_gives_the_same_bytes_every_time_and_with_any_threads() {
    let d = temp("replay");
    // 40 m: two files, the first across midnight; 20 m: two hours later, on its own
    let a = d.join("a.wav");
    let b = d.join("b.wav");
    let c = d.join("c.wav");
    record(&a, 1, 16_000, 7_020_000.0, MIDNIGHT - 20.0, 30.0, "SP9ABC");
    record(&b, 2, 16_000, 7_020_000.0, MIDNIGHT + 100.0, 26.0, "SP9ABC");
    record(
        &c,
        3,
        24_000,
        14_030_000.0,
        MIDNIGHT + 7_200.05,
        27.0,
        "DL1XYZ",
    );
    let run = |name: &str, workers: usize| {
        let cfg = d.join(format!("{name}.toml"));
        config(&cfg, workers, ["", ""]);
        let out = d.join(name);
        let o = skim(&[
            "files",
            "--config",
            cfg.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            // the order of the arguments does not matter
            c.to_str().unwrap(),
            b.to_str().unwrap(),
            a.to_str().unwrap(),
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        (out.clone(), contents(&out))
    };
    let (dir, first) = run("w1", 1);
    assert_eq!(run("again", 1).1, first);
    assert_eq!(run("w0", 0).1, first);
    assert_eq!(run("w3", 3).1, first);

    let spots = lines(&first, "spots-");
    let of = |call: &str, from: f64, to: f64| {
        spots
            .iter()
            .filter(|s| {
                let t = s["t_first"].as_f64().unwrap();
                s["call"] == call && t >= from && t < to
            })
            .collect::<Vec<_>>()
    };
    // one station heard in both files of 40 m, within ten minutes: one spot with all its readings
    let sp = of("SP9ABC", MIDNIGHT - 20.0, MIDNIGHT + 10.0);
    assert_eq!(sp.len(), 1, "{spots:?}");
    let sp = sp[0];
    assert!(sp["n_reads"].as_u64().unwrap() >= 4, "{sp}");
    assert!(sp["t_last"].as_f64().unwrap() > MIDNIGHT + 100.0, "{sp}");
    assert!(sp["cq"].as_bool().unwrap(), "{sp}");
    assert!((20.0..40.0).contains(&sp["wpm"].as_f64().unwrap()), "{sp}");
    let true_hz = 7_022_000.0 * (1.0 + PPM * 1e-6);
    assert!(
        (sp["rf_hz"].as_f64().unwrap() - true_hz).abs() < 15.0,
        "{sp}"
    );
    assert_eq!(sp["file"], "a.wav");
    assert_eq!(
        sp["tracks"][0].as_str().unwrap().split(':').next(),
        Some("40m")
    );
    let dl = of("DL1XYZ", MIDNIGHT + 7_200.0, MIDNIGHT + 7_230.0);
    assert_eq!(dl.len(), 1, "{spots:?}");
    assert!((dl[0]["rf_hz"].as_f64().unwrap() - 14_032_000.0).abs() < 15.0);
    // the day of a spot is the day it started
    assert!(first["spots-2025-12-31.jsonl"].contains("SP9ABC"));
    assert!(first["spots-2026-01-01.jsonl"].contains("DL1XYZ"));
    // status: per minute and band, one gap at the end of each file
    let status = lines(&first, "skim-");
    let gaps = |band: &str| -> u64 {
        status
            .iter()
            .filter(|s| s["band"] == band)
            .map(|s| s["gaps"].as_u64().unwrap())
            .sum()
    };
    assert_eq!((gaps("40m"), gaps("20m")), (2, 1), "{status:?}");
    assert!(status
        .iter()
        .all(|s| s["delay_s"] == 0.0 && s["silent_since"].is_null()));
    the_score_tool_reads(&dir, &first, spots.len());

    // a second run into the same directory appends and changes nothing that was there
    let cfg = d.join("w1.toml");
    let o = skim(&[
        "files",
        "--config",
        cfg.to_str().unwrap(),
        "--out",
        dir.to_str().unwrap(),
        a.to_str().unwrap(),
    ]);
    assert!(o.status.success());
    let after = contents(&dir);
    for (name, text) in &first {
        assert!(after[name].starts_with(text.as_str()), "{name}");
    }
    assert!(lines(&after, "spots-").len() > spots.len());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn mistakes_are_said() {
    let d = temp("errors");
    let cfg = d.join("c.toml");
    let fails = |args: &[&str], word: &str| {
        let o = skim(args);
        let e = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(!o.status.success() && e.contains(word), "{e}");
    };
    std::fs::write(&cfg, "workers = 1\ncolour = 2\n").unwrap();
    let c = cfg.to_str().unwrap();
    fails(&["live", "--config", c], "line 2: unknown key `colour`");
    config(&cfg, 1, ["", ""]);
    fails(&["live", "--config", c], "no `device`");
    let wav = d.join("x.wav");
    record(&wav, 1, 16_000, 3_530_000.0, MIDNIGHT, 1.0, "SP9ABC");
    let out = d.join("out");
    let o = out.to_str().unwrap();
    fails(
        &["files", "--config", c, "--out", o, wav.to_str().unwrap()],
        "0 bands",
    );
    record(&wav, 1, 16_000, 7_020_000.0, MIDNIGHT, 10.0, "SP9ABC");
    let w = wav.to_str().unwrap();
    fails(&["files", "--config", c, "--out", o, w, w], "starts before");
    std::fs::remove_dir_all(&d).unwrap();
}

/// Two bands from a file paced in real time and a simulated receiver; then a band whose helper is not there, and a stop by
/// `q` on stdin.
#[test]
fn live_decodes_stops_cleanly_and_one_broken_band_does_not_stop_the_other() {
    let d = temp("live");
    let wav = d.join("40m.wav");
    record(&wav, 4, 16_000, 7_020_000.0, MIDNIGHT, 12.0, "SP9ABC");
    let cfg = d.join("c.toml");
    let file = format!("file:{}", wav.display());
    config(&cfg, 2, [&file, "sim:tone=2000/0.3"]);
    let out = d.join("out");
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let o = skim(&[
        "live",
        "--config",
        cfg.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--secs",
        "16",
    ]);
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    let files = contents(&out);
    assert!(!files.keys().any(|f| f.starts_with("spots-open")), "{err}");
    let spots = lines(&files, "spots-");
    let sp = spots.iter().find(|s| s["call"] == "SP9ABC");
    let sp = sp.unwrap_or_else(|| panic!("{spots:?} {err}"));
    // the time of a live spot is the time of the computer
    let t = sp["t_first"].as_f64().unwrap();
    assert!(t > before - 1.0 && t < before + 16.0, "{t} {before}");
    assert_eq!(sp["file"], "live");
    let status = lines(&files, "skim-");
    assert!(status.iter().any(|s| s["band"] == "20m"), "{status:?}");
    the_score_tool_reads(&out, &files, spots.len());

    config(
        &cfg,
        1,
        ["helper:/nonexistent/cw-none", "sim:tone=2000/0.3"],
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["skim", "live", "--config", cfg.to_str().unwrap(), "--out"])
        .arg(&out)
        .args([
            "--model",
            root().join("models/cw-v1-s-v7").to_str().unwrap(),
        ])
        .arg("--stdin-stop")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(5));
    assert!(child.try_wait().unwrap().is_none());
    child.stdin.take().unwrap().write_all(b"q\n").unwrap();
    let o = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("40m: ") && err.contains("trying again"),
        "{err}"
    );
    assert!(err.contains("Running"), "{err}");
    std::fs::remove_dir_all(&d).unwrap();
}
