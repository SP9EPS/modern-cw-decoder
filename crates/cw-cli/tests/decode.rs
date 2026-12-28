#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-dec-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    d
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

/// Runs `cw-cli` and kills it when it has not ended within `limit` (a hung program must not stay
/// behind after the test); `None` on a timeout. `running` is told the number of the process.
#[cfg(target_os = "linux")]
fn cli_within(
    args: &[&str],
    limit: std::time::Duration,
    running: impl FnOnce(u32),
) -> Option<Output> {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    running(child.id());
    let t0 = std::time::Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            return Some(child.wait_with_output().unwrap());
        }
        if t0.elapsed() > limit {
            child.kill().ok();
            child.wait().ok();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn gen(dir: &std::path::Path) -> String {
    let o = cli(&[
        "gen",
        "--out",
        dir.to_str().unwrap(),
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
    dir.join("clip-000000.wav").to_str().unwrap().to_string()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn decode_fixed_and_single() {
    let d = tmpdir("fs");
    let wav = gen(&d);
    let o = cli(&["decode", &wav, "--freq", "700", "--mode", "fixed"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("CQ TEST SP9ABC"), "{}", stdout(&o));
    let o = cli(&["decode", &wav, "--freq", "650", "--mode", "single"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("CQ TEST SP9ABC"), "{}", stdout(&o));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn decode_json_and_score() {
    let d = tmpdir("js");
    let wav = gen(&d);
    let o = cli(&["decode", &wav, "--freq", "700", "--mode", "fixed", "--json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    let chars = v["channels"][0]["chars"].as_array().unwrap();
    assert!(!chars.is_empty());
    assert!(chars[0]["t"].is_number() && chars[0]["c"].is_string() && chars[0]["conf"].is_number());
    let o = cli(&[
        "decode", &wav, "--freq", "700", "--mode", "fixed", "--score",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        stdout(&o).lines().any(|l| l.starts_with("CER")),
        "{}",
        stdout(&o)
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn decode_errors() {
    let o = cli(&["decode", "/nonexistent/file.wav"]);
    assert!(!o.status.success());
    // score without labels file
    let d = tmpdir("nolabels");
    let wav = gen(&d);
    std::fs::remove_file(d.join("clip-000000.json")).unwrap();
    let o = cli(&[
        "decode", &wav, "--mode", "fixed", "--freq", "700", "--score",
    ]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("labels"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn neural_decoder_with_tiny_model_exits_zero() {
    let d = tmpdir("neural");
    let wav = gen(&d);
    let o = cli(&[
        "decode",
        &wav,
        "--decoder",
        "neural",
        "--model",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny"),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("Hz:"));
    let bad = cli(&["decode", &wav, "--decoder", "neural", "--model", "no/such"]);
    assert!(!bad.status.success());
}

const LM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/lm-v1.json");
const TINY_MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");

#[test]
fn context_decoding_prints_both_versions_in_json_and_validates_its_arguments() {
    let d = tmpdir("context");
    let wav = gen(&d);
    let base = [
        "decode",
        wav.as_str(),
        "--decoder",
        "neural",
        "--model",
        TINY_MODEL,
        "--mode",
        "fixed",
        "--freq",
        "700",
    ];
    // plain: no revisions field
    let plain = cli(&[&base[..], &["--json"]].concat());
    assert!(plain.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&plain)).unwrap();
    assert!(v["channels"][0].get("text_ctx").is_none());
    // with context: both texts, the raw one unchanged
    let with = cli(&[&base[..], &["--context", "--lm", LM, "--json"]].concat());
    assert!(
        with.status.success(),
        "{}",
        String::from_utf8_lossy(&with.stderr)
    );
    let w: serde_json::Value = serde_json::from_str(&stdout(&with)).unwrap();
    assert_eq!(w["channels"][0]["text"], v["channels"][0]["text"]);
    assert!(w["channels"][0]["text_ctx"].is_string());
    let revs = w["channels"][0]["revisions"].as_array().unwrap();
    for r in revs {
        assert_ne!(r["raw"], r["ctx"]);
    }
    // the text printed without --json is the revised one
    let text = cli(&[&base[..], &["--context", "--lm", LM]].concat());
    assert!(text.status.success());
    assert!(stdout(&text).contains(w["channels"][0]["text_ctx"].as_str().unwrap()));
    // arguments: --context needs the neural decoder and a language model that exists
    let classic = cli(&["decode", wav.as_str(), "--context", "--lm", LM]);
    assert!(!classic.status.success());
    assert!(String::from_utf8_lossy(&classic.stderr).contains("--decoder neural"));
    let no_lm = cli(&[&base[..], &["--context"]].concat());
    assert!(!no_lm.status.success());
    assert!(String::from_utf8_lossy(&no_lm.stderr).contains("--lm"));
    let bad_lm = cli(&[&base[..], &["--context", "--lm", "no/such.json"]].concat());
    assert!(!bad_lm.status.success());
}

#[test]
fn profile_options_are_checked_and_need_context() {
    let d = tmpdir("profile");
    let wav = gen(&d);
    let lm = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/lm-v1.json");
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
    let base = |extra: &[&str]| {
        let mut a = vec![wav.as_str(), "--decoder", "neural", "--model", model];
        a.extend_from_slice(extra);
        let mut v = vec!["decode"];
        v.extend(a);
        cli(&v)
    };
    let err = |o: &Output| String::from_utf8_lossy(&o.stderr).to_string();
    // a profile option without --context
    let o = base(&["--profile", "contest"]);
    assert!(
        !o.status.success() && err(&o).contains("--context"),
        "{}",
        err(&o)
    );
    // wrong combinations and bad values with --context are clear errors, not panics
    for (extra, want) in [
        (
            vec!["--profile", "general", "--exchange", "zone"],
            "--exchange needs",
        ),
        (
            vec!["--profile", "contest", "--dx-call", "3Y0J"],
            "--dx-call needs",
        ),
        (
            vec!["--profile", "dx", "--exchange", "zone"],
            "--exchange needs",
        ),
        (
            vec!["--profile", "dx", "--dx-call", "not a call"],
            "not a valid callsign",
        ),
        (
            vec!["--profile", "contest", "--exchange", "bogus"],
            "--exchange must be",
        ),
        (vec!["--profile", "party"], "--profile must be"),
        (
            vec![
                "--profile",
                "contest",
                "--exchange",
                "list:/no/such/list.txt",
            ],
            "exchange list",
        ),
    ] {
        let mut args = vec!["--context", "--lm", lm];
        args.extend(extra.iter().copied());
        let o = base(&args);
        assert!(!o.status.success(), "{extra:?}");
        assert!(err(&o).contains(want), "{extra:?}: {}", err(&o));
        assert!(!err(&o).contains("panicked"), "{extra:?}");
    }
    // valid profiles run
    for extra in [
        vec!["--profile", "general"],
        vec!["--profile", "contest", "--exchange", "zone"],
        vec!["--profile", "contest"],
        vec!["--profile", "dx", "--dx-call", "3y0j"],
        vec!["--profile", "dx"],
    ] {
        let mut args = vec!["--context", "--lm", lm];
        args.extend(extra.iter().copied());
        let o = base(&args);
        assert!(o.status.success(), "{extra:?}: {}", err(&o));
    }
    std::fs::remove_dir_all(&d).ok();
}

/// Text of the single channel line `[id] f Hz: text` of plain `decode` output.
#[cfg(unix)]
fn channel_text(out: &str) -> String {
    let line = out.lines().next().unwrap();
    line.split_once(": ").unwrap().1.to_string()
}

#[cfg(unix)]
#[test]
fn decode_writes_ascii_crlf_lines_to_the_tnc_port() {
    let d = tmpdir("tnc");
    let wav = gen(&d);
    // a named pipe stands in for the serial port (a plain file is refused)
    let cap = cw_testkit::FifoCapture::new(d.join("com16"));
    let mut want = String::new();
    for mode in ["fixed", "single"] {
        let o = cli(&[
            "decode",
            &wav,
            "--freq",
            "700",
            "--mode",
            mode,
            "--tnc-port",
            cap.name(),
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let text = channel_text(&stdout(&o));
        assert!(text.contains("CQ TEST SP9ABC"), "{text}");
        want.push_str(&format!(
            "{}\r\n",
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    let got = cap.finish();
    assert_eq!(got, want.as_bytes(), "{:?}", String::from_utf8_lossy(&got));
    std::fs::remove_dir_all(&d).ok();
}

/// T12.6: a port whose other side is not open does not hang `decode`: it finishes, the text is on
/// stdout, and stderr says the port did not answer.
#[cfg(unix)]
#[test]
fn decode_finishes_when_the_tnc_port_does_not_answer() {
    let d = tmpdir("tncnoreader");
    let wav = gen(&d);
    let fifo = d.join("com15");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let t0 = std::time::Instant::now();
    let o = cli(&[
        "decode",
        &wav,
        "--freq",
        "700",
        "--mode",
        "fixed",
        "--tnc-port",
        fifo.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("not answering"), "{err}");
    assert!(err.contains("not sent"), "{err}");
    assert!(channel_text(&stdout(&o)).contains("CQ TEST SP9ABC"));
    assert!(t0.elapsed() < std::time::Duration::from_secs(30));
    std::fs::remove_dir_all(&d).ok();
}

/// T12.6 (B7): the other side closes the port while decoding: `decode` still finishes.
#[cfg(target_os = "linux")]
#[test]
fn decode_finishes_when_the_reader_of_the_tnc_port_is_gone() {
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    let d = tmpdir("tncgone");
    let wav = gen(&d);
    let fifo = d.join("com15");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    // the reader is there from the start, and the pipe is full: nothing that `decode` writes gets through before the reader closes. (A
    // reader that closed after the first byte was too late on a busy computer: all of the text was in the pipe by then, and none was lost.)
    let open = |read: bool| {
        std::fs::OpenOptions::new()
            .read(read)
            .write(!read)
            .custom_flags(0o4000) // O_NONBLOCK on Linux
            .open(&fifo)
            .unwrap()
    };
    let mut reader = open(true);
    let mut filler = open(false);
    for chunk in [&[b'.'; 4096][..], b"."] {
        while filler.write(chunk).is_ok() {}
    }
    drop(filler);
    let args = [
        "decode",
        &wav,
        "--freq",
        "700",
        "--mode",
        "fixed",
        "--tnc-port",
        fifo.to_str().unwrap(),
    ];
    // a hang is a failure after 60 s, and the program is killed, not left behind
    let limit = std::time::Duration::from_secs(60);
    let o = cli_within(&args, limit, |pid| {
        // the reader reads one byte and closes as soon as the program has the port open
        let real = fifo.canonicalize().unwrap();
        let has_it_open = || {
            let fds = std::fs::read_dir(format!("/proc/{pid}/fd"));
            fds.is_ok_and(|mut l| {
                l.any(|f| f.is_ok_and(|f| std::fs::read_link(f.path()).is_ok_and(|p| p == real)))
            })
        };
        let t0 = std::time::Instant::now();
        while !has_it_open() && t0.elapsed() < limit {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(has_it_open(), "decode never opened the TNC port");
        reader.read_exact(&mut [0u8; 1]).unwrap();
        drop(reader);
    });
    let o = o.expect("decode did not finish: it hung on the TNC port");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("warning: TNC port") && err.contains("not sent"),
        "the lost port is a warning, and the text that was not sent is counted: {err}"
    );
    assert!(channel_text(&stdout(&o)).contains("CQ TEST SP9ABC"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_plain_file_is_never_used_as_the_tnc_port() {
    let d = tmpdir("tncfile");
    let wav = gen(&d);
    let file = d.join("log.adi");
    std::fs::write(&file, b"precious data").unwrap();
    let o = cli(&["decode", &wav, "--tnc-port", file.to_str().unwrap()]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("cannot open TNC port"), "{err}");
    assert!(err.contains("log.adi"), "{err}");
    assert_eq!(std::fs::read(&file).unwrap(), b"precious data");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn tnc_port_errors_are_reported() {
    let d = tmpdir("tncerr");
    let wav = gen(&d);
    let bad = d.join("no-such-dir").join("port");
    let o = cli(&["decode", &wav, "--tnc-port", bad.to_str().unwrap()]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("cannot open TNC port"), "{err}");
    let port = d.join("p.txt");
    let o = cli(&[
        "decode",
        &wav,
        "--mode",
        "multi",
        "--tnc-port",
        port.to_str().unwrap(),
    ]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--mode fixed or single"));
    assert!(!port.exists(), "nothing is opened for a rejected mode");
    std::fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn a_pause_of_more_than_3_s_starts_a_new_tnc_line() {
    // two transmissions with 6 s of band noise between them (T12.4); the noise level is
    // that of the clip's lead-in (the first 1 s, before the keying starts)
    let d = tmpdir("tncpause");
    let wav = gen(&d);
    let (one, rate) = cw_engine::wav::read_wav(std::path::Path::new(&wav)).unwrap();
    let lead = &one[..rate as usize];
    let sd = (lead.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / lead.len() as f64).sqrt();
    let mut rng = cw_core::rng::Rng::from_seed(7);
    let mut two = one.clone();
    two.extend((0..6 * rate as usize).map(|_| (sd * rng.normal()) as f32));
    two.extend(&one);
    let wav2 = d.join("two.wav");
    cw_sim::wav::write_wav_i16(&wav2, &two, rate).unwrap();
    let cap = cw_testkit::FifoCapture::new(d.join("com16"));
    let o = cli(&[
        "decode",
        wav2.to_str().unwrap(),
        "--freq",
        "700",
        "--mode",
        "fixed",
        "--tnc-port",
        cap.name(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got = String::from_utf8(cap.finish()).unwrap();
    let lines: Vec<&str> = got.split_terminator("\r\n").collect();
    assert_eq!(lines.len(), 2, "{got:?}");
    for l in &lines {
        assert!(l.contains("CQ TEST SP9ABC"), "{got:?}");
    }
    assert!(
        got.ends_with("\r\n") && !got.contains("\r\n\r\n"),
        "{got:?}"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// T10.4: `decode --context --profile contest --exchange zone --cty` reports the zone of the CQ
/// station that does not fit its country (SP9ABC is zone 15) and nothing for a fitting one.
#[test]
fn the_zone_check_reports_a_zone_that_does_not_fit_the_cq_station() {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/cw-v1-s-v6");
    let cty = concat!(env!("CARGO_MANIFEST_DIR"), "/../../databases/cty.dat");
    let d = tmpdir("zone");
    let clip = |name: &str, text: &str, seed: &str| -> (Vec<f32>, u32) {
        let o = cli(&[
            "gen",
            "--out",
            d.join(name).to_str().unwrap(),
            "--text",
            text,
            "--wpm",
            "24",
            "--snr",
            "15",
            "--freq",
            "700",
            "--seed",
            seed,
        ]);
        assert!(o.status.success());
        let w = d.join(name).join(format!("clip-{seed:0>6}.wav"));
        cw_engine::wav::read_wav(&w).unwrap()
    };
    let (cq, rate) = clip("a", "CQ TEST SP9ABC SP9ABC TEST", "1");
    let sd = (cq[..rate as usize]
        .iter()
        .map(|x| f64::from(*x).powi(2))
        .sum::<f64>()
        / f64::from(rate))
    .sqrt();
    let mut rng = cw_core::rng::Rng::from_seed(5);
    let mut noise = |s: f64| -> Vec<f32> {
        (0..(s * f64::from(rate)) as usize)
            .map(|_| (sd * rng.normal()) as f32)
            .collect()
    };
    let mut run = |exchange: &str| -> serde_json::Value {
        let (ex, _) = clip("b", exchange, "2");
        let mut all = cq.clone();
        all.extend(noise(4.0));
        all.extend(&ex);
        all.extend(noise(3.0));
        let wav = d.join("qso.wav");
        cw_sim::wav::write_wav_i16(&wav, &all, rate).unwrap();
        let o = cli(&[
            "decode",
            wav.to_str().unwrap(),
            "--decoder",
            "neural",
            "--model",
            model,
            "--mode",
            "fixed",
            "--freq",
            "700",
            "--context",
            "--lm",
            LM,
            "--profile",
            "contest",
            "--exchange",
            "zone",
            "--cty",
            cty,
            "--json",
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_str(&stdout(&o)).unwrap()
    };
    let bad = run("DL1XYZ 5NN 14");
    let ch = &bad["channels"][0];
    let zw = ch["zone_warnings"].as_array().unwrap();
    assert_eq!(zw.len(), 1, "{ch}");
    let w = &zw[0]["warnings"][0];
    assert_eq!(
        (w["call"].as_str(), w["zone"].as_u64()),
        (Some("SP9ABC"), Some(14)),
        "{w}"
    );
    assert_eq!(w["allowed"], serde_json::json!([15]));
    let good = run("DL1XYZ 5NN 15");
    assert!(
        good["channels"][0]["zone_warnings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{good}"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn decode_events_out_writes_a_deterministic_log() {
    let d = tmpdir("ev");
    let wav = gen(&d);
    let run = |name: &str, extra: &[&str]| {
        let out = d.join(name);
        let mut args = vec![
            "decode",
            &wav,
            "--freq",
            "700",
            "--mode",
            "fixed",
            "--events-out",
            out.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        let o = cli(&args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        (std::fs::read_to_string(&out).unwrap(), stdout(&o))
    };
    let (a, printed) = run("a.jsonl", &["--start-utc", "2026-11-28T00:00:00Z"]);
    let (b, _) = run("b.jsonl", &["--start-utc", "2026-11-28T00:00:00Z"]);
    assert_eq!(a, b, "two runs must give the same bytes");
    let lines: Vec<serde_json::Value> = a
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        a.lines().next().unwrap(), // raw text: the field order is what is tested
        r#"{"ev":"header","version":1,"sample_rate":8000,"source":"clip-000000.wav","mode":"fixed","decoder":"classic"}"#
    );
    assert_eq!(
        a.lines().nth(1).unwrap(),
        r#"{"ev":"anchor","t_stream":0.0,"unix_s":1795824000.0,"utc":"2026-11-28T00:00:00Z"}"#
    );
    assert_eq!(lines[2]["ev"], "channel_opened");
    assert_eq!(lines.last().unwrap()["ev"], "channel_closed");
    // the characters of the log are the text `decode` printed
    let text: String = lines
        .iter()
        .filter(|l| l["ev"] == "char")
        .map(|l| l["c"].as_str().unwrap())
        .collect();
    assert!(text.contains("CQ TEST SP9ABC"), "{text}");
    assert!(printed.contains(&text), "{printed} vs {text}");
    // without --start-utc: no anchor
    let (c, _) = run("c.jsonl", &[]);
    assert!(!c.contains("\"ev\":\"anchor\""));
    // a bad time is refused
    let bad = cli(&[
        "decode",
        &wav,
        "--freq",
        "700",
        "--mode",
        "fixed",
        "--events-out",
        d.join("d.jsonl").to_str().unwrap(),
        "--start-utc",
        "yesterday",
    ]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--start-utc"));
    // --start-utc needs --events-out
    let o = cli(&["decode", &wav, "--start-utc", "2026-11-28T00:00:00Z"]);
    assert!(!o.status.success());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn spots_out_writes_the_spot_of_the_scene_and_changes_nothing_else() {
    let d = tmpdir("spots");
    let o = cli(&[
        "gen",
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ TEST SP9ABC SP9ABC K",
        "--wpm",
        "22",
        "--snr",
        "25",
        "--freq",
        "700",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let wav = d.join("clip-000000.wav").to_str().unwrap().to_string();
    let plain = cli(&["decode", &wav, "--mode", "multi", "--json"]);
    assert!(plain.status.success());
    let run = |name: &str| {
        let out = d.join(name);
        let o = cli(&[
            "decode",
            &wav,
            "--mode",
            "multi",
            "--json",
            "--spots-out",
            out.to_str().unwrap(),
            "--qrg",
            "7010000",
            "--pitch",
            "600",
            "--start-utc",
            "2026-11-28T00:00:00Z",
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        (std::fs::read_to_string(&out).unwrap(), o)
    };
    let (a, oa) = run("a.jsonl");
    let (b, _) = run("b.jsonl");
    assert_eq!(a, b, "two runs give the same bytes");
    assert_eq!(
        stdout(&oa),
        stdout(&plain),
        "the decoded text does not change"
    );
    let spots: Vec<serde_json::Value> = a
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(!spots.is_empty(), "{a}");
    let s = &spots[0];
    assert_eq!(s["call"], "SP9ABC");
    assert_eq!(s["cq"], true);
    let rf = s["rf_hz"].as_f64().unwrap();
    // the tone of the station (700 Hz) is 100 Hz above the pitch (600 Hz)
    assert!((rf - 7_010_100.0).abs() < 40.0, "{rf}");
    assert!(s["snr_db"].as_f64().unwrap().is_finite());
    assert!(s["t_first"].as_f64().unwrap() >= 1_795_824_000.0);
    assert!(a.lines().all(|l| l.starts_with(r#"{"call":"#)), "{a}");
}

/// T67.33f: the spot carries the speed that the screens show, not the one of the classic decoder, which said 50 WPM here.
#[test]
fn the_spot_of_a_weak_station_has_its_speed() {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/cw-v1-s-v7");
    let d = tmpdir("spots-weak");
    let mut args = vec!["gen", "--out", d.to_str().unwrap()];
    args.extend(["--text", "CQ TEST SP9ABC SP9ABC TEST", "--freq", "700"]);
    args.extend(["--wpm", "28", "--snr", "-7"]);
    assert!(cli(&args).status.success());
    let (wav, out) = (d.join("clip-000000.wav"), d.join("spots.jsonl"));
    let mut args = vec!["decode", wav.to_str().unwrap(), "--mode", "multi"];
    args.extend(["--decoder", "neural", "--model", model]);
    args.extend(["--qrg", "7010000", "--spots-out", out.to_str().unwrap()]);
    let o = cli(&args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let spots = std::fs::read_to_string(&out).unwrap();
    let s: serde_json::Value = serde_json::from_str(spots.lines().next().unwrap()).unwrap();
    assert_eq!(s["call"], "SP9ABC");
    let wpm = s["wpm"].as_f64().unwrap();
    assert!((wpm / 28.0 - 1.0).abs() < 0.1, "{wpm}");
}

#[test]
fn spots_out_needs_qrg_and_qrg_needs_spots_out() {
    let d = tmpdir("spots-args");
    let wav = gen(&d);
    let out = d.join("s.jsonl");
    let o = cli(&["decode", &wav, "--spots-out", out.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--qrg"));
    let o = cli(&["decode", &wav, "--qrg", "7010000"]);
    assert!(!o.status.success());
    let o = cli(&["decode", &wav, "--start-utc", "2026-11-28T00:00:00Z"]);
    assert!(!o.status.success());
    assert!(!out.exists(), "nothing is written for refused arguments");
}

#[test]
fn spots_port_serves_the_spots_of_the_scene_to_a_logger_that_logs_in() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    let d = tmpdir("spots-port");
    let o = cli(&[
        "gen",
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ TEST SP9ABC SP9ABC K",
        "--wpm",
        "22",
        "--snr",
        "25",
        "--freq",
        "700",
    ]);
    assert!(o.status.success());
    let wav = d.join("clip-000000.wav");
    let mut child = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args([
            "decode",
            wav.to_str().unwrap(),
            "--mode",
            "multi",
            "--spots-port",
            "0",
            "--qrg",
            "7010000",
            "--spots-node",
            "sp0xxx",
            "--spots-min-reads",
            "1",
            "--spots-wait",
            "20",
            "--spots-linger",
            "1",
            "--start-utc",
            "2026-11-28T12:34:00Z",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    err.read_line(&mut line).unwrap();
    let port: u16 = line
        .split("127.0.0.1:")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("no port in {line:?}"));
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 512];
    while !String::from_utf8_lossy(&got).contains("Login:") {
        let n = c.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    c.write_all(b"n1mm\r\n").unwrap();
    // the rest until the server closes at the end of the run
    loop {
        match c.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    let text = String::from_utf8_lossy(&got).to_string();
    let spot = text
        .lines()
        .find(|l| l.starts_with("DX de "))
        .unwrap_or_else(|| panic!("no spot in {text:?}"));
    assert!(spot.starts_with("DX de SP0XXX-#:"), "{spot:?}");
    assert!(spot.contains(" SP9ABC "), "{spot:?}");
    assert!(
        spot.contains(" CQ ") && spot.contains("WPM") && spot.contains(" dB"),
        "{spot:?}"
    );
    // 7010000 + (700 - 600) = 7010100 Hz, the line says kHz
    assert!(spot.contains("7010.") || spot.contains("7011."), "{spot:?}");
    assert!(
        spot.trim_end().ends_with("1234Z") || spot.trim_end().ends_with("1235Z"),
        "{spot:?}"
    );
    assert!(text.contains("Welcome"));
    assert!(
        !text.contains("n1mm") && !text.contains("N1MM"),
        "no echo of what the client said"
    );
}

#[test]
fn spots_port_needs_qrg_and_node_and_opens_nothing_without_the_option() {
    let d = tmpdir("spots-port-args");
    let wav = gen(&d);
    for args in [
        vec!["--spots-port", "0", "--spots-node", "SP0XXX"],
        vec!["--spots-port", "0", "--qrg", "7010000"],
        vec![
            "--spots-port",
            "0",
            "--qrg",
            "7010000",
            "--spots-node",
            "BAD NODE",
        ],
    ] {
        let mut a = vec!["decode", &wav];
        a.extend(args);
        let o = cli(&a);
        assert!(!o.status.success(), "{a:?}");
    }
    // without the option nothing is announced on stderr
    let o = cli(&["decode", &wav, "--mode", "fixed", "--freq", "700"]);
    assert!(o.status.success());
    assert!(!String::from_utf8_lossy(&o.stderr).contains("spots:"));
}

/// A WAV file of 16-bit PCM with the given channels (each `Vec<i16>` is one channel), the size fields as given.
fn wav_bytes(channels: &[Vec<i16>], riff: u32, data: u32) -> Vec<u8> {
    let n = channels[0].len();
    let ch = channels.len() as u16;
    let mut v = b"RIFF".to_vec();
    v.extend(riff.to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(ch.to_le_bytes());
    v.extend(8000u32.to_le_bytes());
    v.extend((8000 * u32::from(ch) * 2).to_le_bytes());
    v.extend((ch * 2).to_le_bytes());
    v.extend(16u16.to_le_bytes());
    v.extend(b"data");
    v.extend(data.to_le_bytes());
    for i in 0..n {
        for c in channels {
            v.extend(c[i].to_le_bytes());
        }
    }
    v
}

#[test]
fn decode_reads_the_channel_that_is_asked_for_and_open_headers() {
    // T55.1 and T55.3: a file with the signal in the right channel only decodes with `--channel right` (and says nothing with the
    // left one); a header a writer left open (RIFF 0xFFFFFFFF, RIFF 0 with data 0) is read to the end of the file
    let d = tmpdir("chan");
    let wav = gen(&d);
    let (audio, rate) = cw_engine::wav::read_wav(std::path::Path::new(&wav)).unwrap();
    assert_eq!(rate, 8000);
    let right: Vec<i16> = audio.iter().map(|x| (x * 32768.0) as i16).collect();
    let silent = vec![0i16; right.len()];
    let size = (right.len() * 4) as u32;
    let stereo = d.join("right.wav");
    std::fs::write(
        &stereo,
        wav_bytes(&[silent.clone(), right.clone()], 36 + size, size),
    )
    .unwrap();
    let run = |file: &std::path::Path, extra: &[&str]| {
        let mut args = vec![
            "decode",
            file.to_str().unwrap(),
            "--freq",
            "700",
            "--mode",
            "fixed",
        ];
        args.extend_from_slice(extra);
        let o = cli(&args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        stdout(&o)
    };
    assert!(
        !run(&stereo, &[]).contains("CQ TEST"),
        "the left channel is silent"
    );
    assert!(run(&stereo, &["--channel", "right"]).contains("CQ TEST SP9ABC"));
    assert!(run(&stereo, &["--channel", "mix"]).contains("CQ TEST SP9ABC"));
    // open size fields
    let mono = [right];
    let n = (mono[0].len() * 2) as u32;
    for (name, riff, data) in [
        ("riff-max", u32::MAX, n),
        ("open", 0, 0),
        ("open-data-max", u32::MAX, u32::MAX),
    ] {
        let f = d.join(format!("{name}.wav"));
        std::fs::write(&f, wav_bytes(&mono, riff, data)).unwrap();
        assert!(run(&f, &[]).contains("CQ TEST SP9ABC"), "{name}");
    }
    // a file that is cut short is still refused
    let cut = wav_bytes(&mono, 36 + n, n);
    let f = d.join("cut.wav");
    std::fs::write(&f, &cut[..cut.len() / 2]).unwrap();
    let o = cli(&[
        "decode",
        f.to_str().unwrap(),
        "--freq",
        "700",
        "--mode",
        "fixed",
    ]);
    assert!(!o.status.success());
    std::fs::remove_dir_all(&d).ok();
}
