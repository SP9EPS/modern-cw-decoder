#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.11c: `cw-cli bridge` keeps the contract of the radio bridge of the page: the checks of `tools/web/test-rig-bridge.mjs` (stand-in
//! rigctld and flrig, every refusal, every limit) run against this program instead of the Node bridge. Needs `node`; without it the test says so and passes.

use std::process::Command;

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
    let out = Command::new("node")
        .arg(script)
        .env("RIG_BRIDGE_BIN", env!("CARGO_BIN_EXE_cw-cli"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let failed: Vec<&str> = text.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(
        out.status.success() && failed.is_empty(),
        "{failed:?}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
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
    let out = Command::new("node")
        .arg(script)
        .env("SPOTS_BRIDGE_BIN", env!("CARGO_BIN_EXE_cw-cli"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let failed: Vec<&str> = text.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(
        out.status.success() && failed.is_empty(),
        "{failed:?}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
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
