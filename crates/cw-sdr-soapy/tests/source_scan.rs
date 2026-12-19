#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The sources of the crate hold no `unsafe` and no transmit stream, and no other crate depends on the helper
//! (T44.8: the helper is a separate program, never a hard dependency).

use std::fs;
use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The code of a source file without comments (whole-line and trailing `//`; the sources have no `//` inside strings).
fn code_of(text: &str) -> String {
    text.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn contains_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(i, _)| {
        let before = code[..i].chars().next_back();
        let after = code[i + word.len()..].chars().next();
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        !part(before) && !part(after)
    })
}

#[test]
fn the_sources_have_no_unsafe_and_no_transmit_stream() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() >= 5, "found {files:?}");
    for f in files {
        let code = code_of(&fs::read_to_string(&f).unwrap());
        for word in [
            "unsafe",
            "tx_stream",
            "tx_stream_args",
            "TxStream",
            "write_stream",
        ] {
            assert!(!contains_word(&code, word), "{} uses `{word}`", f.display());
        }
    }
}

#[test]
fn the_scan_sees_what_it_should() {
    assert!(contains_word("let x = unsafe { 1 };", "unsafe"));
    assert!(!contains_word("let unsafely = 1;", "unsafe"));
    assert!(!code_of("// unsafe\nlet a = 1; // tx_stream").contains("unsafe"));
    assert!(!code_of("let a = 1; // tx_stream").contains("tx_stream"));
    assert!(contains_word("dev.tx_stream::<f32>(&[0])", "tx_stream"));
}

#[test]
fn no_other_crate_depends_on_the_helper() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut seen = 0;
    for entry in fs::read_dir(&crates).unwrap() {
        let dir = entry.unwrap().path();
        if dir.file_name().is_some_and(|n| n == "cw-sdr-soapy") {
            continue;
        }
        let Ok(toml) = fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        seen += 1;
        assert!(
            !toml.contains("cw-sdr-soapy"),
            "{} depends on cw-sdr-soapy",
            dir.display()
        );
    }
    assert!(seen > 10, "looked at {seen} crates");
}

#[test]
fn the_feature_is_off_by_default_and_the_library_is_optional() {
    let toml =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    assert!(toml.contains("soapy = [\"dep:soapysdr\", \"dep:num-complex\"]"));
    assert!(!toml.contains("default = "), "no default features");
    assert!(toml.contains("soapysdr = { workspace = true, optional = true }"));
    let root =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml")).unwrap();
    assert!(root.contains("soapysdr = { version = \"=0.5.1\", default-features = false }"));
}
