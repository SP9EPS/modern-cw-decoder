#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The helper program as a real child process: the protocol works in both builds (stub and with SoapySDR), and
//! `--self-check` and the options behave.

use cw_sdr::proto::SampleFormat;
use cw_sdr::spec::spawn_program;
use cw_sdr::{IqDevice, Settings};
use std::path::Path;
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_cw-sdr-soapy");

#[test]
fn the_helper_says_hello_lists_and_refuses_an_unknown_device() {
    let mut remote = spawn_program(Path::new(EXE), &[], Stdio::null()).unwrap();
    assert_eq!(remote.helper(), "cw-sdr-soapy");
    let devices = remote.list().unwrap();
    if !cw_sdr_soapy::soapy_enabled() {
        assert!(devices.is_empty());
    }
    for d in &devices {
        assert!(
            cw_sdr_soapy::plan::validate_label(&d.label).is_ok(),
            "{d:?}"
        );
    }
    // `open` of a device that is not there (and, in the stub, of any device) is an error reply, not a hang or a crash
    let mut dev = remote.into_device("driver=nosuchdriver", SampleFormat::Cs16);
    let settings = Settings {
        center_hz: 7e6,
        sample_rate: 1_000_000,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let e = dev.start(&settings).err().map(|e| e.to_string());
    assert!(e.is_some(), "open of a missing device must fail");
    if !cw_sdr_soapy::soapy_enabled() {
        assert!(e.is_some_and(|t| t.contains("soapy")), "the stub says why");
    }
    dev.stop();
}

#[test]
fn the_version_and_help_exit_cleanly_and_unknown_options_do_not() {
    let v = Command::new(EXE).arg("--version").output().unwrap();
    assert!(v.status.success());
    let text = String::from_utf8_lossy(&v.stdout).to_string();
    assert!(text.starts_with("cw-sdr-soapy "), "{text}");
    assert_eq!(text.contains("stub"), !cw_sdr_soapy::soapy_enabled());
    let h = Command::new(EXE).arg("--help").output().unwrap();
    assert!(h.status.success());
    assert!(String::from_utf8_lossy(&h.stdout).contains("--self-check"));
    let bad = Command::new(EXE).arg("--nope").output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
    let stray = Command::new(EXE)
        .args(["--device", "driver=x"])
        .output()
        .unwrap();
    assert_eq!(
        stray.status.code(),
        Some(2),
        "--device without --self-check"
    );
    // a number that is not finite is an error of the options, not a panic later (Duration from NaN)
    for args in [
        ["--self-check", "--seconds", "nan"],
        ["--self-check", "--seconds", "inf"],
        ["--self-check", "--center", "NaN"],
    ] {
        let out = Command::new(EXE)
            .args(args)
            .env("SOAPY_SDR_PLUGIN_PATH", "/nonexistent")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("finite"),
            "{args:?}"
        );
    }
}

#[test]
fn self_check_of_a_device_that_is_not_there_fails() {
    let out = Command::new(EXE)
        .args([
            "--self-check",
            "--device",
            "driver=nosuchdriver",
            "--seconds",
            "0.2",
        ])
        .env("SOAPY_SDR_PLUGIN_PATH", "/nonexistent")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("FAIL"), "{text}");
    assert!(
        text.contains("self-check: FAILED") || cfg!(feature = "soapy"),
        "{text}"
    );
}
