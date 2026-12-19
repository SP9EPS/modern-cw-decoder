#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

/// `cw-cli --version` exits with 0 and prints the version of the package (`Cargo.toml`).
#[test]
fn version_flag_prints_the_package_version() {
    for flag in ["--version", "-V"] {
        let o = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(o.status.success(), "{flag}");
        let out = String::from_utf8(o.stdout).unwrap();
        assert_eq!(
            out.trim_end(),
            format!("cw-cli {}", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
    }
}
