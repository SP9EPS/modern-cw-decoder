#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.11c: `cw-cli bridge` keeps the contract of the radio bridge of the page: the checks of `tools/web/test-rig-bridge.mjs` (stand-in
//! rigctld and flrig, every refusal, every limit) run against this program instead of the Node bridge. Needs `node`; without it the test says so and passes.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest time one contract script may run before it is killed and the test fails with a message (T47.20).
const SCRIPT_LIMIT: Duration = Duration::from_secs(180);

/// Runs `node script` with one environment variable and a time limit. A script that hangs (for example because a module cannot
/// be found and a child keeps the pipes open) is killed after `SCRIPT_LIMIT` and reported, instead of blocking the test forever.
/// `NODE_PATH` is set to the global modules when the caller has not set it and `/usr/lib/node_modules` exists.
fn run_node(script: &str, key: &str, value: &str) -> (bool, String, String) {
    let mut cmd = Command::new("node");
    cmd.arg(script)
        .env(key, value)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if std::env::var_os("NODE_PATH").is_none()
        && std::path::Path::new("/usr/lib/node_modules").is_dir()
    {
        cmd.env("NODE_PATH", "/usr/lib/node_modules");
    }
    let mut child = cmd.spawn().unwrap();
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        let mut b = Vec::new();
        so.read_to_end(&mut b).ok();
        s.push_str(&String::from_utf8_lossy(&b));
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        se.read_to_end(&mut b).ok();
        String::from_utf8_lossy(&b).into_owned()
    });
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if start.elapsed() > SCRIPT_LIMIT {
            timed_out = true;
            child.kill().ok();
            break child.wait().unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = t_out.join().unwrap();
    let mut err = t_err.join().unwrap();
    if timed_out {
        err.push_str(&format!(
            "\nTIMEOUT: `node {script}` was killed after {} s (is NODE_PATH set so that its modules are found?)",
            SCRIPT_LIMIT.as_secs()
        ));
    }
    (status.success() && !timed_out, out, err)
}

#[test]
fn the_rust_bridge_passes_the_contract_checks_of_the_node_bridge() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node is not installed: the contract test of the Rust bridge was not run");
        return;
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/web/test-rig-bridge.mjs"
    );
    let (ok, text, err) = run_node(script, "RIG_BRIDGE_BIN", env!("CARGO_BIN_EXE_cw-cli"));
    let failed: Vec<&str> = text.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(ok && failed.is_empty(), "{failed:?}\n{err}");
    assert!(text.contains("ALL PASS (39)"), "{text}");
}

#[test]
fn the_rust_bridge_passes_the_contract_checks_of_the_spots_part() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node is not installed: the contract test of the spots bridge was not run");
        return;
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/web/test-spots-bridge.mjs"
    );
    let (ok, text, err) = run_node(script, "SPOTS_BRIDGE_BIN", env!("CARGO_BIN_EXE_cw-cli"));
    let failed: Vec<&str> = text.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(ok && failed.is_empty(), "{failed:?}\n{err}");
    assert!(text.contains("ALL PASS (31)"), "{text}");
}

#[test]
fn a_bad_origin_on_the_command_line_is_refused() {
    let out = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(["bridge", "--port", "0", "--allow-origin", "page.example/x"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--allow-origin"));
}
