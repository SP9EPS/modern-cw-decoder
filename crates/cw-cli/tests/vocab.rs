#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

#[test]
fn vocab_table() {
    let o = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .arg("vocab")
        .output()
        .unwrap();
    assert!(o.status.success());
    let out = String::from_utf8(o.stdout).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 49);
    assert_eq!(lines[0], "0\t");
    assert_eq!(lines[1], "1\tSPACE");
    assert_eq!(lines[2], "2\tA");
    assert_eq!(lines[45], "45\t<SK>");
    assert_eq!(lines[48], "48\t<ERR>");
}
