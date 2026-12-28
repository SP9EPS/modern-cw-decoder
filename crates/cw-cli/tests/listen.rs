#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T14.5: `cw-cli listen` on a WAV file (the sound card path is a manual test).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-listen-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    d
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn gen(dir: &Path) -> PathBuf {
    let o = cli(&[
        "gen",
        "--out",
        s(dir),
        "--text",
        "VVV VVV CQ TEST SP9ABC",
        "--wpm",
        "22",
        "--snr",
        "20",
        "--freq",
        "700",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    dir.join("clip-000000.wav")
}

#[test]
fn listen_on_a_file_matches_decode_and_is_deterministic() {
    let d = tmpdir("a");
    let wav = gen(&d);
    let common = |cmd: &str, out: &Path| -> Output {
        let mut args = vec![cmd];
        if cmd == "listen" {
            args.push("--from-file");
        }
        args.extend([
            s(&wav),
            "--freq",
            "700",
            "--mode",
            "fixed",
            "--events-out",
            s(out),
            "--start-utc",
            "2026-11-28T00:00:00Z",
        ]);
        let o = cli(&args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let l1 = d.join("l1.jsonl");
    let l2 = d.join("l2.jsonl");
    let dec = d.join("dec.jsonl");
    let o1 = common("listen", &l1);
    let o2 = common("listen", &l2);
    common("decode", &dec);
    assert_eq!(o1.stdout, o2.stdout);
    assert_eq!(
        std::fs::read(&l1).unwrap(),
        std::fs::read(&l2).unwrap(),
        "two runs give the same bytes"
    );
    // a clip shorter than a minute has just the first anchor, so the log is the `decode` log
    assert_eq!(
        std::fs::read(&l1).unwrap(),
        std::fs::read(&dec).unwrap(),
        "listen and decode write the same log"
    );
    let text = String::from_utf8_lossy(&o1.stdout).to_string();
    assert!(text.contains("CQ TEST SP9ABC"), "{text}");
    assert!(text.ends_with('\n'));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn listen_refuses_to_overwrite_a_log_and_bad_options() {
    let d = tmpdir("b");
    let wav = gen(&d);
    let log = d.join("x.jsonl");
    std::fs::write(&log, "keep me").unwrap();
    let o = cli(&["listen", "--from-file", s(&wav), "--events-out", s(&log)]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("never overwritten"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "keep me");
    // --start-utc needs --from-file; a bad time is refused
    let o = cli(&["listen", "--start-utc", "2026-11-28T00:00:00Z"]);
    assert!(!o.status.success());
    let o = cli(&["listen", "--from-file", s(&wav), "--start-utc", "yesterday"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--start-utc"));
    // no TNC port with several channels
    let o = cli(&[
        "listen",
        "--from-file",
        s(&wav),
        "--mode",
        "multi",
        "--tnc-port",
        "COM99",
    ]);
    assert!(!o.status.success());
    std::fs::remove_dir_all(&d).ok();
}

#[cfg(not(feature = "audio"))]
#[test]
fn live_input_needs_the_audio_feature() {
    let o = cli(&["listen"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("audio"));
}
