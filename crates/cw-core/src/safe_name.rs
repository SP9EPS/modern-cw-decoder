//! File names that come from data files (an annotation's `file`, a contest list's path): they
//! must stay inside the directory of the file that names them (security review item S9).
//!
//! The rules hold on every platform, so a catalogue that is safe on Linux is safe on Windows:
//! both `/` and `\` count as separators, and only `/` is accepted (a backslash, a drive prefix
//! `C:` or a stream `name:stream` is always refused), no component is empty, `.` or `..`.

use std::path::PathBuf;
use thiserror::Error;

/// A name that is not a plain relative name.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{name:?} is not a plain name inside the directory: {why}")]
pub struct UnsafeName {
    /// The refused name.
    pub name: String,
    /// What is wrong with it.
    pub why: &'static str,
}

fn refuse(name: &str, why: &'static str) -> UnsafeName {
    UnsafeName {
        name: name.to_string(),
        why,
    }
}

fn check_component(name: &str, c: &str) -> Result<(), UnsafeName> {
    if c.is_empty() {
        return Err(refuse(name, "empty name, absolute path or `//`"));
    }
    if c == "." || c == ".." {
        return Err(refuse(name, "`.` and `..` are not allowed"));
    }
    if c.contains('\\') {
        return Err(refuse(name, "a backslash is not allowed"));
    }
    if c.contains(':') {
        return Err(refuse(
            name,
            "a drive prefix or stream (`:`) is not allowed",
        ));
    }
    if c.chars().any(char::is_control) {
        return Err(refuse(name, "control characters are not allowed"));
    }
    Ok(())
}

/// A plain file name: one component, no separator (an annotation's `file`).
pub fn plain_file_name(name: &str) -> Result<&str, UnsafeName> {
    if name.contains('/') {
        return Err(refuse(name, "a file name has no directory part"));
    }
    check_component(name, name)?;
    Ok(name)
}

/// A relative path of plain components separated by `/` (a contest list: `lists/x.txt`).
pub fn relative_path(name: &str) -> Result<PathBuf, UnsafeName> {
    let mut path = PathBuf::new();
    for c in name.split('/') {
        check_component(name, c)?;
        path.push(c);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTILE: &[&str] = &[
        "",
        ".",
        "..",
        "/etc/passwd",
        "../x.wav",
        "a/../../x.wav",
        r"..\x.wav",
        r"a\..\..\x",
        r"\x.wav",
        r"\\server\share\x.wav",
        r"C:\Windows\x.wav",
        "C:x.wav",
        "c:/x.wav",
        "x.wav:stream",
        "a//b",
        "a/",
        "x\0.wav",
        "x\n.wav",
    ];

    #[test]
    fn plain_names_pass() {
        for ok in [
            "x.wav",
            "2026-11-29_1405Z_20m_500Hz_fast.wav",
            "clip-000007.wav",
            "a b.wav",
            "...x",
            "ąę.wav",
        ] {
            assert_eq!(plain_file_name(ok).unwrap(), ok);
        }
    }

    #[test]
    fn hostile_names_are_refused_as_file_names() {
        for bad in HOSTILE.iter().chain(&["lists/x.txt"]) {
            let e = plain_file_name(bad).unwrap_err();
            assert_eq!(e.name, *bad);
            assert!(e.to_string().contains("not a plain name"), "{e}");
        }
    }

    #[test]
    fn relative_paths_keep_their_components() {
        assert_eq!(
            relative_path("lists/arrl-dx-wve.txt").unwrap(),
            PathBuf::from("lists").join("arrl-dx-wve.txt")
        );
        assert_eq!(relative_path("x.txt").unwrap(), PathBuf::from("x.txt"));
    }

    #[test]
    fn hostile_names_are_refused_as_relative_paths() {
        for bad in HOSTILE {
            assert!(relative_path(bad).is_err(), "{bad:?}");
        }
        assert!(relative_path("lists/../x").is_err());
        assert!(relative_path("lists/x/..").is_err());
    }
}
