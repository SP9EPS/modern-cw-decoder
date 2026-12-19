#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;
use std::time::Instant;

fn selftest(args: &[&str]) -> (std::process::Output, f64) {
    let t0 = Instant::now();
    let o = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("selftest")
        .args(args)
        .output()
        .unwrap();
    (o, t0.elapsed().as_secs_f64())
}

#[test]
fn selftest_passes_quickly() {
    let (o, secs) = selftest(&[]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success(),
        "{out}\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    for name in [
        "rng",
        "dsp-golden",
        "classic-clean",
        "classic-noise",
        "engine-48k",
        "speed",
    ] {
        assert!(out.contains(&format!("| {name} | PASS")), "{name}: {out}");
    }
    assert!(out.contains("commit"));
    assert!(secs < 30.0, "{secs}");
}

#[test]
fn selftest_fails_for_unavailable_model() {
    let (o, _) = selftest(&["--model", "/nonexistent/model"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stdout).contains("FAIL"));
}
