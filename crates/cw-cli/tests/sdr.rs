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
    assert!(ok(&["sdr", "list"]).contains("  helper  helper:PROGRAM"));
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
fn the_rtty_band_prints_decoded_words_without_a_cw_model() {
    let d = tmp("rtty-band");
    let path = d.join("rtty.wav");
    let mut scene = cw_sim::rtty::RttyScenario::clean(&"CQ TEST DL1ABC ".repeat(12), 17);
    scene.tx.center_hz = 2000.0;
    scene.tx.reverse = true;
    scene.snr_db = Some(25.0);
    let (audio, _) = cw_sim::rtty::render(&scene).unwrap();
    let frames: Vec<_> = audio
        .windows(2)
        .flat_map(|x| (0..3).map(move |i| (x[0] + (x[1] - x[0]) * i as f32 / 3.0, 0.0)))
        .collect();
    let spec = IqHeader {
        sample_rate: 24_000,
        format: SampleFormat::F32,
        center_hz: Some(14_100_000.0),
        start_unix: None,
    };
    let mut writer = IqWriter::create(&path, &spec, BTreeMap::new()).unwrap();
    writer.write(&frames).unwrap();
    writer.finish().unwrap();
    let out = ok(&[
        "sdr",
        "decode",
        "--device",
        &format!("file:{}", path.display()),
        "--mode",
        "band",
        "--rtty",
        "--model",
        d.join("missing-model").to_str().unwrap(),
    ]);
    assert!(
        out.lines().any(|line| line.ends_with(" RTTY DL1ABC")),
        "{out}"
    );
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

/// T44.40: `helper` alone is the helper of the program: `sdr/` first, then beside the program, wherever the program is started from.
#[test]
fn a_bare_helper_is_the_one_of_the_program() {
    use cw_sdr::spec::{HELPER_DIR, HELPER_FILE};
    let real = helper();
    let d = tmp("own-helper");
    let name = format!("cw-cli{}", std::env::consts::EXE_SUFFIX);
    let program = d.join(name);
    std::fs::copy(env!("CARGO_BIN_EXE_cw-cli"), &program).unwrap();
    let list = |device: &str| {
        Command::new(&program)
            .current_dir(cw_testkit::temp_dir())
            .args(["sdr", "list", "--device", device])
            .output()
            .unwrap()
    };
    let (new, old) = (d.join(HELPER_DIR).join(HELPER_FILE), d.join(HELPER_FILE));
    // none: both places are in the message
    let o = list("helper");
    let e = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(!o.status.success() && e.contains(HELPER_FILE), "{e}");
    assert!(e.contains(&*d.join(HELPER_DIR).to_string_lossy()), "{e}");
    // the old place only
    std::fs::copy(&real, &old).unwrap();
    let o = list("helper");
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(o.status.success() && out.contains("device: sim:1"), "{out}");
    // both: the new one wins (the old one is no program any more)
    std::fs::create_dir_all(d.join(HELPER_DIR)).unwrap();
    std::fs::rename(&old, &new).unwrap();
    std::fs::write(&old, "not a program").unwrap();
    let o = list("helper");
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(o.status.success() && out.contains("device: sim:1"), "{out}");
    // the new place only, for a command that opens the device
    std::fs::remove_file(&old).unwrap();
    let o = Command::new(&program)
        .args(["sdr", "watch", "--device", "helper", "--secs", "2"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(o.status.success() && out.contains("lost=0"), "{out}");
    // what is no helper is said
    let o = list("sim");
    assert!(String::from_utf8_lossy(&o.stderr).contains("takes helper or helper:PROGRAM"));
    std::fs::remove_dir_all(d).ok();
}

/// One request to the bridge: the status and the body.
#[cfg(unix)]
fn http(port: u16, method: &str, path: &str, key: Option<&str>) -> (u16, String) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let key = key.map_or(String::new(), |k| format!("X-CW-Sdr: {k}\r\n"));
    let body = if method == "POST" { "{}" } else { "" };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{key}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut b = Vec::new();
    s.read_to_end(&mut b).unwrap();
    let text = String::from_utf8_lossy(&b);
    let status = text[9..12].parse().unwrap();
    (status, text.split_once("\r\n\r\n").unwrap().1.to_string())
}

/// A bridge whose helper is the script `text` in `d`, and its port.
#[cfg(unix)]
fn bridge_with(d: &std::path::Path, text: &str) -> (std::process::Child, u16) {
    use std::io::{BufRead, BufReader};
    let script = d.join("helper.sh");
    std::fs::write(&script, text).unwrap();
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["bridge", "--port", "0", "--sdr", "--sdr-device"])
        .arg(format!("helper:sh {}", script.display()))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(bridge.stdout.take().unwrap());
    let port = (&mut said)
        .lines()
        .map_while(Result::ok)
        .find_map(|l| {
            let at = l.split_once("127.0.0.1:")?.1.split_once("/api/rig")?.0;
            at.parse::<u16>().ok()
        })
        .unwrap();
    // (the bridge says more after this, and ends when nobody can hear it: its output stays open as long as the test has the bridge)
    bridge.stdout = Some(said.into_inner());
    (bridge, port)
}

/// The state of the bridge at `port`, once it is as `is` says.
#[cfg(unix)]
fn state_when(port: u16, what: &str, is: &dyn Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let t0 = std::time::Instant::now();
    loop {
        let s = http(port, "GET", "/api/sdr/state", None).1;
        let s = serde_json::from_str::<serde_json::Value>(&s).unwrap();
        if is(&s) {
            return s;
        }
        assert!(t0.elapsed().as_secs() < 40, "{what}: {s}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// `POST /api/sdr/open` with a key.
#[cfg(unix)]
fn ask_to_open(port: u16) -> (u16, String) {
    let k = http(port, "GET", "/api/sdr/key", None).1;
    let k: serde_json::Value = serde_json::from_str(&k).unwrap();
    http(port, "POST", "/api/sdr/open", k["key"].as_str())
}

/// T44.41: a receiver that another program had when the bridge started is received after the next Start of the page, by a helper of its own that
/// starts when the first is gone; asked again, the bridge leaves it alone.
#[cfg(unix)]
#[test]
fn the_bridge_opens_a_receiver_that_was_refused_when_it_is_asked_again() {
    let (sim, d) = (helper(), tmp("bridge-again"));
    let text = format!(
        "cd '{}'; echo start >> log; if [ $(grep -c start log) -eq 1 ]; then '{sim}' --refuse; else '{sim}' --realtime; fi; echo end >> log",
        d.display()
    );
    let (mut bridge, port) = bridge_with(&d, &text);
    let log = || std::fs::read_to_string(d.join("log")).unwrap();
    let s = state_when(port, "the refusal", &|s| s["error"] != "");
    assert_eq!(s["audio_end"], 0);
    let yes = (200, r#"{"opening":true}"#.to_string());
    assert_eq!(ask_to_open(port), yes);
    let s = state_when(port, "the sound", &|s| {
        s["link"] == "running" && s["audio_end"].as_u64() > Some(8000)
    });
    assert_eq!(
        (&s["error"], log().as_str()),
        (&"".into(), "start\nend\nstart\n")
    );
    let end = s["audio_end"].as_u64();
    assert_eq!(ask_to_open(port), (200, r#"{"opening":false}"#.to_string()));
    let s = state_when(port, "any", &|_| true);
    assert!(s["audio_end"].as_u64() >= end);
    assert_eq!(log(), "start\nend\nstart\n");
    bridge.kill().ok();
    bridge.wait().ok();
    std::fs::remove_dir_all(d).ok();
}

/// T44.41: a receiver that was received and is lost (its helper ends as with a cable that falls out) comes back without being asked, as in the
/// program: also after a helper that does not find it yet, one helper at a time, and the sound goes on with its numbers.
#[cfg(unix)]
#[test]
fn the_bridge_opens_a_receiver_that_was_lost_by_itself() {
    let (sim, d) = (helper(), tmp("bridge-lost"));
    let text = format!(
        "cd '{}'; echo start >> log; case $(grep -c start log) in 1) timeout 3 '{sim}' --realtime;; 2) ;; *) '{sim}' --realtime;; esac; echo end >> log",
        d.display()
    );
    let (mut bridge, port) = bridge_with(&d, &text);
    let log = || std::fs::read_to_string(d.join("log")).unwrap();
    state_when(port, "the sound", &|s| s["audio_end"].as_u64() > Some(4000));
    let lost = state_when(port, "the loss", &|s| s["link"] == "reconnecting");
    // a Start of the page meanwhile leaves it alone
    assert_eq!(ask_to_open(port), (200, r#"{"opening":false}"#.to_string()));
    let end = lost["audio_end"].as_u64().unwrap();
    state_when(port, "the return", &|s| {
        s["link"] == "running" && s["audio_end"].as_u64() > Some(end + 8000)
    });
    assert_eq!(log(), "start\nend\nstart\nend\nstart\n");
    bridge.kill().ok();
    bridge.wait().ok();
    std::fs::remove_dir_all(d).ok();
}
