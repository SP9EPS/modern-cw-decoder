#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `cw-cli sdr` (T44.7) on the simulated device, a recording and a helper process.

use cw_iq::info::opens_as_iq;
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> String {
    let o = cli(args);
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-sdr-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn list_names_the_kinds_and_info_prints_the_device() {
    assert!(ok(&["sdr", "list"]).contains("helper:PROGRAM"));
    let v: serde_json::Value = serde_json::from_str(&ok(&[
        "sdr", "info", "--device", "sim", "--rate", "192000", "--center", "14030000",
    ]))
    .unwrap();
    assert_eq!(v["sample_rate"], 192_000);
    assert_eq!(v["center_hz"], 14_030_000.0);
    let o = cli(&["sdr", "info", "--device", "nonsense"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("unknown device"));
}

#[test]
fn watch_prints_a_line_per_second_of_the_stream() {
    let out = ok(&[
        "sdr",
        "watch",
        "--device",
        "sim:noise=0.001,tone=600/0.5",
        "--secs",
        "3",
    ]);
    let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("t=")).collect();
    assert!(lines.len() >= 2, "{out}");
    assert!(
        lines[0].contains("lost=0") && lines[0].contains("dBFS"),
        "{}",
        lines[0]
    );
    // a 0.5 tone: power 0.25 = -6 dBFS
    assert!(lines[0].contains("level=-6."), "{}", lines[0]);
}

#[test]
fn a_recording_is_an_iq_file_with_the_frames_asked_for() {
    let d = tmp("rec");
    let p = d.join("r.wav");
    let out = ok(&[
        "sdr",
        "record",
        "--device",
        "sim",
        "--secs",
        "2",
        "--out",
        p.to_str().unwrap(),
    ]);
    assert!(out.contains("recorded 192000 frames"), "{out}");
    let r = IqReader::open(&p).unwrap();
    assert_eq!(r.meta().frames, 192_000);
    assert_eq!(r.meta().sample_rate, 96_000);
    assert_eq!(r.meta().center_hz, Some(7_010_000.0));
    assert!(opens_as_iq(r.meta()));
    assert!(Path::new(&format!("{}.xattr", p.display())).exists());
    std::fs::remove_dir_all(d).ok();
}

fn scene_file(d: &Path) -> PathBuf {
    let sc = IqScene {
        seed: 7,
        sample_rate: 96_000,
        duration_s: 24.0,
        noise_dbfs: -50.0,
        stations: vec![
            IqStation {
                text: "CQ CQ CQ DE DL1ABC DL1ABC K".into(),
                wpm: 22.0,
                offset_hz: -20_000.0,
                snr_db: 25.0,
                start_s: 1.0,
                repeat_gap_s: Some(1.5),
                carrier: false,
            },
            IqStation {
                text: "CQ CQ DE OK1ABC OK1ABC K".into(),
                wpm: 22.0,
                offset_hz: 31_000.0,
                snr_db: 25.0,
                start_s: 2.0,
                repeat_gap_s: Some(1.5),
                carrier: false,
            },
        ],
    };
    let p = d.join("scene.wav");
    let spec = IqHeader {
        sample_rate: 96_000,
        format: SampleFormat::F32,
        center_hz: Some(7_048_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&render_iq(&sc)).unwrap();
    w.finish().unwrap();
    p
}

#[test]
fn the_band_mode_decodes_every_signal_of_a_recording() {
    let d = tmp("band");
    let p = scene_file(&d);
    let dev = format!("file:{}", p.display());
    let out = ok(&[
        "sdr",
        "decode",
        "--device",
        &dev,
        "--mode",
        "band",
        "--secs",
        "24",
        "--model",
        "../../models/cw-v1-s-v6",
    ]);
    assert!(out.contains("DL1ABC") && out.contains("OK1ABC"), "{out}");
    assert!(out.contains("2 tracks found"), "{out}");
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn the_receiver_mode_decodes_the_signal_at_the_dial() {
    let d = tmp("rx");
    let p = scene_file(&d);
    let dev = format!("file:{}", p.display());
    // the station at -20 kHz: dial 700 Hz below it, so it is heard at 700 Hz
    let out = ok(&[
        "sdr", "decode", "--device", &dev, "--mode", "receiver", "--tune", "7027300", "--secs",
        "20",
    ]);
    assert!(out.contains("DL1ABC"), "{out}");
    let o = cli(&["sdr", "decode", "--device", &dev, "--mode", "receiver"]);
    assert!(!o.status.success(), "the dial is needed");
    std::fs::remove_dir_all(d).ok();
}

fn helper() -> String {
    // the helper is a binary of cw-sdr: build it, and take its path from the artifact messages of cargo (newer cargo keeps
    // the test programs in `target/debug/build/<package>/<hash>/out`, so the folder of the test program is not the folder of
    // the other binaries any more). `--workspace` gives the features of `cargo test --workspace`, so its artifacts are used;
    // with `-p cw-sdr` the dependencies have other features and were compiled a second time inside this test.
    let o = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "build",
            "-q",
            "--workspace",
            "--bin",
            "cw-sdr-sim",
            "--message-format=json-render-diagnostics",
        ])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-artifact" && v["target"]["name"] == "cw-sdr-sim")
        .find_map(|v| v["executable"].as_str().map(str::to_string))
        .expect("cargo reported no executable for cw-sdr-sim")
}

#[test]
fn a_helper_process_is_listed_and_streams() {
    let h = helper();
    let out = ok(&["sdr", "list", "--device", &format!("helper:{h}")]);
    assert!(out.contains("device: sim:1"), "{out}");
    let out = ok(&[
        "sdr",
        "watch",
        "--device",
        &format!("helper:{h}"),
        "--secs",
        "2",
    ]);
    assert!(
        out.lines().filter(|l| l.starts_with("t=")).count() >= 1,
        "{out}"
    );
    assert!(out.contains("lost=0"), "{out}");
}

#[test]
fn a_wrong_label_or_a_silent_helper_ends_with_a_message() {
    let h = helper();
    // the time limit below is checked in the Unix-only part of the test
    #[cfg(unix)]
    let t0 = std::time::Instant::now();
    let dev = format!("helper:{h}");
    let base = [
        "--device",
        &dev,
        "--label",
        "nope",
        "--secs",
        "1",
        "--open-timeout",
        "5",
    ];
    let decode = ["--mode", "receiver", "--tune", "7009400"];
    for cmd in ["watch", "decode"] {
        let mut args = vec!["sdr", cmd];
        args.extend(base);
        if cmd == "decode" {
            args.extend(decode);
        }
        let o = cli(&args);
        assert!(!o.status.success(), "{cmd}");
        let e = String::from_utf8_lossy(&o.stderr);
        assert!(e.contains("cannot open the device"), "{cmd}: {e}");
    }
    // a program that never says CWIQ/1 hello (`/bin/sleep` exists on Unix only)
    #[cfg(unix)]
    {
        let o = cli(&[
            "sdr",
            "watch",
            "--device",
            "helper:/bin/sleep 4",
            "--open-timeout",
            "1",
        ]);
        assert!(!o.status.success());
        let e = String::from_utf8_lossy(&o.stderr);
        assert!(e.contains("no answer"), "{e}");
        assert!(t0.elapsed().as_secs() < 25, "{:?}", t0.elapsed());
    }
    let o = cli(&["sdr", "info", "--open-timeout", "NaN"]);
    assert!(!o.status.success());
}

#[test]
fn a_helper_path_with_a_folder_is_taken_from_the_current_folder() {
    let h = helper();
    let exe = Path::new(&h);
    let cwd = exe.parent().unwrap().parent().unwrap();
    let rel = format!(
        "{}/cw-sdr-sim",
        exe.parent().unwrap().file_name().unwrap().to_str().unwrap()
    );
    let o = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .current_dir(cwd)
        .args(["sdr", "list", "--device", &format!("helper:{rel}")])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("device: sim:1"));
}
