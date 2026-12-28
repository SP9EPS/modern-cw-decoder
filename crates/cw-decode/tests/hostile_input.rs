#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2: a model directory from outside (`model.json`, `model.onnx`) must give an
//! error, never a panic, a hang or an allocation sized by a field of the file.

use cw_decode::model::Model;
use cw_testkit::hostile;
use std::path::PathBuf;

fn tiny() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/model-tiny"
    ))
}

fn tmp(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-decode-hostile-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn meta_json_hostile() {
    let onnx = std::fs::read(tiny().join("model.onnx")).unwrap();
    let meta = std::fs::read_to_string(tiny().join("model.json")).unwrap();
    assert!(Model::from_bytes(&meta, &onnx).is_ok());
    for c in hostile::all_for(meta.as_bytes(), 71) {
        let _ = Model::from_bytes(&String::from_utf8_lossy(&c), &onnx);
    }
    for field in [
        "gru_layers",
        "gru_hidden",
        "n_feat",
        "vocab",
        "rf",
        "stride",
        "chunk",
    ] {
        for v in [
            "0",
            "1",
            "18446744073709551615",
            "-1",
            "1e999",
            "\"x\"",
            "null",
        ] {
            let pat = regex_free_replace(&meta, field, v);
            assert!(Model::from_bytes(&pat, &onnx).is_err(), "{field}={v}");
        }
    }
    assert!(Model::from_bytes(&meta.replace("\"tiny\"", "1e999"), &onnx).is_err());
}

/// Replaces the number after `"field":` (the file has one field per line).
fn regex_free_replace(meta: &str, field: &str, v: &str) -> String {
    meta.lines()
        .map(|l| {
            if l.trim_start().starts_with(&format!("\"{field}\"")) {
                format!("\"{field}\": {v},")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn onnx_bytes_hostile() {
    let onnx = std::fs::read(tiny().join("model.onnx")).unwrap();
    let meta = std::fs::read_to_string(tiny().join("model.json")).unwrap();
    for c in hostile::truncations(&onnx).iter().step_by(40) {
        assert!(Model::from_bytes(&meta, c).is_err());
    }
    for c in hostile::mutations(&onnx, 72, 60) {
        let _ = Model::from_bytes(&meta, &c); // a mutation may still be a valid graph
    }
    for c in hostile::random_bytes(73, 200, 4000) {
        let _ = Model::from_bytes(&meta, &c); // random bytes: an error or (never) a model
    }
    assert!(Model::from_bytes(&meta, &[]).is_err());
    assert!(Model::from_bytes(&meta, &vec![0xffu8; 1 << 20]).is_err());
    // length-delimited fields claiming gigabytes
    let mut v = vec![0x0au8];
    v.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
    assert!(Model::from_bytes(&meta, &v).is_err());
    // nested messages: prost's recursion limit must turn this into an error
    let nested: Vec<u8> = std::iter::repeat_n([0x3au8, 0x7f], 50_000)
        .flatten()
        .collect();
    assert!(Model::from_bytes(&meta, &nested).is_err());
}

#[test]
fn model_directory_hostile() {
    let d = tmp("dir");
    assert!(Model::load(&d).is_err()); // empty directory
    std::fs::write(d.join("model.json"), b"\xff\xfe").unwrap();
    assert!(Model::load(&d).is_err()); // not UTF-8
    std::fs::copy(tiny().join("model.json"), d.join("model.json")).unwrap();
    assert!(Model::load(&d).is_err()); // no model.onnx
    std::fs::write(d.join("model.onnx"), b"").unwrap();
    assert!(Model::load(&d).is_err()); // empty weights
    std::fs::write(d.join("model.onnx"), hostile::long_line('x', 100_000)).unwrap();
    assert!(Model::load(&d).is_err());
    std::fs::remove_file(d.join("model.onnx")).unwrap();
    std::fs::create_dir(d.join("model.onnx")).unwrap(); // a directory in place of the file
    assert!(Model::load(&d).is_err());
    std::fs::remove_dir_all(&d).ok();
}
