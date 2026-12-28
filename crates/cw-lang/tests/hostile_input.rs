#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Security task S2: external data of the language layer (callsign book, `cty.dat`, n-gram
//! model, contest catalogue, exchange lists, own callsign) must give an error or a sane value,
//! never a panic, a hang or unbounded memory.

use cw_lang::exchange::ExchangeFormat;
use cw_lang::owncall::{OwnCallConfig, OwnCallMatcher};
use cw_lang::{CallBook, Catalogue, ContextProfile, NgramModel};
use cw_testkit::hostile;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    cw_testkit::temp_dir().join(format!("cw-lang-hostile-{}-{name}", std::process::id()))
}

const CTY: &str = "Poland:                   15:  28:  EU:   52.28:   -18.67:    -1.0:  SP:\r\n    3Z,HF,SN,SO,SP,SQ,SR;\r\nUnited States:            05:  08:  NA:   37.60:    91.87:     5.0:  K:\r\n    AA,K,N,W,=AA0BY(3)[6],\r\n    =W6XX(3),W6Q(4);\r\n";

#[test]
fn callbook_from_bytes_never_panics_and_ignores_absurd_lines() {
    let valid = b"# comment\nSP9ABC\nW1AW\n";
    for c in hostile::all_for(valid, 1) {
        let b = CallBook::from_bytes(&c);
        let _ = b.contains("SP9ABC");
        let _ = b.len();
    }
    // a 4 MB "callsign" is not a callsign: it must not be kept
    let long = format!("SP9ABC\n{}\n", hostile::long_line('A', 4_000_000));
    let b = CallBook::from_bytes(long.as_bytes());
    assert!(b.contains("SP9ABC"));
    assert_eq!(b.len(), 1, "an overlong line is dropped");
}

#[test]
fn callbook_file_over_the_limit_is_an_error() {
    assert!(CallBook::load(Path::new("/nonexistent/MASTER.SCP")).is_err());
    let p = tmp("scp");
    std::fs::write(&p, b"SP9ABC\n\xff\xfe\n").unwrap();
    assert!(CallBook::load(&p).unwrap().contains("SP9ABC"));
    std::fs::remove_file(&p).ok();
}

#[test]
fn cty_parse_hostile_text() {
    assert!(cw_lang::cty::CtyTable::parse(CTY).is_ok());
    for c in hostile::all_for(CTY.as_bytes(), 2) {
        let text = String::from_utf8_lossy(&c);
        if let Ok(t) = cw_lang::cty::CtyTable::parse(&text) {
            let _ = t.lookup("SP9ABC");
            let _ = t.allowed_zones("W6QAB");
        }
    }
    for line in [
        "x:15:28:EU:1:1:1:SP:\n    (;\n",
        "x:15:28:EU:1:1:1:SP:\n    =(;\n",
        "x:15:28:EU:1:1:1:SP:\n    )(;\n",
        "x:15:28:EU:1:1:1:SP:\n    A(99999999999999999999);\n",
        "x:15:28:EU:1:1:1:SP:\n    A[;\n",
        "x:15:28:EU:1:1:1:SP:\n    Ażółć;\n",
        "ż:15:28:EU:1:1:1:ż:\n    SP;\n",
    ] {
        let _ = cw_lang::cty::CtyTable::parse(line);
    }
    // many records: parse stays linear
    let many = CTY.repeat(5000);
    let _ = cw_lang::cty::CtyTable::parse(&many);
}

#[test]
fn ngram_from_json_hostile() {
    let mut m = NgramModel::new();
    m.train(&cw_core::token::encode("CQ CQ DE SP9ABC SP9ABC K").unwrap());
    let valid = m.to_json().unwrap();
    for c in hostile::all_for(valid.as_bytes(), 3) {
        if let Ok(m) = NgramModel::from_json(&String::from_utf8_lossy(&c)) {
            // a model that loaded must also score without panicking
            let _ = m.log_score(&[1, 2, 3], 4);
            let _ = m.sequence_log_score(&[1, 2, 3, 4, 5]);
        }
    }
    // counts at the extremes must not overflow
    let big = valid
        .replace(":1", ":4294967295")
        .replace(":2", ":4294967295");
    if let Ok(m) = NgramModel::from_json(&big) {
        let s = m.sequence_log_score(&[1, 2, 3, 4, 5]);
        let _ = s; // reaching this line without a panic is the assertion
    }
    assert!(NgramModel::from_json("{\"total\":18446744073709551615}").is_err());
    assert!(NgramModel::load(Path::new("/nonexistent/lm.json")).is_err());
}

#[test]
fn smoothed_ngram_from_json_hostile() {
    let text = cw_core::token::encode("CQ CQ DE SP9ABC SP9ABC K").unwrap();
    let valid = NgramModel::kneser_ney(&[text], 3, &[]).unwrap();
    for c in hostile::all_for(valid.to_json().unwrap().as_bytes(), 5) {
        if let Ok(m) = NgramModel::from_json(&String::from_utf8_lossy(&c)) {
            // a model that loaded must also score, also a token it cannot know
            for h in [&[][..], &[1, 2, 3], &[48, 48, 48, 48]] {
                for t in 0..=49 {
                    assert!(m.log_score(h, t) <= 0.0);
                }
            }
        }
    }
}

#[test]
fn catalogue_hostile() {
    let valid = br#"{"version":1,"contests":[{"id":"a-b","name":"A","exchange":{"zone":true},"source":"t"},{"id":"c","name":"C","exchange":{"list":"lists/x.txt"},"source":"t"}]}"#;
    let none = |_: &str| Err::<String, String>("no file".into());
    for c in hostile::all_for(valid, 4) {
        let text = String::from_utf8_lossy(&c);
        let _ = Catalogue::from_json_with(&text, &none);
    }
    // list entries that nest `any_of` very deeply: serde_json's depth limit stops the parse,
    // and the recursion in `parse_format` stays within it
    let deep = format!(
        "{{\"version\":1,\"contests\":[{{\"id\":\"d\",\"name\":\"D\",\"source\":\"t\",\"exchange\":{}}}]}}",
        format_args!("{}{}{}", "{\"any_of\":[".repeat(100), "{\"any\":true}", "]}".repeat(100))
    );
    let _ = Catalogue::from_json_with(&deep, &none);
    let _ = Catalogue::from_json_with(&hostile::nested_objects(100_000), &none);
    // a list file of 4 MB of one line comes from the reader: the parser must cope
    let big = |_: &str| Ok::<String, String>(hostile::long_line('A', 4_000_000));
    let _ = Catalogue::from_json_with(
        r#"{"version":1,"contests":[{"id":"c","name":"C","exchange":{"list":"x"},"source":"t"}]}"#,
        &big,
    );
    assert!(Catalogue::from_file(Path::new("/nonexistent/contests.json")).is_err());
}

#[test]
fn exchange_lists_and_profile_options_hostile() {
    for c in hostile::all_for(b"AA\nBB\n# c\n", 5) {
        let _ = ExchangeFormat::list_from_text(&String::from_utf8_lossy(&c));
    }
    let p = tmp("list");
    for c in hostile::all_for(b"AA\nBB\n", 6).into_iter().take(80) {
        std::fs::write(&p, &c).unwrap();
        let _ =
            ContextProfile::from_options("contest", Some(&format!("list:{}", p.display())), None);
    }
    std::fs::remove_file(&p).ok();
    for opt in [
        "list:",
        "list:/nonexistent",
        "list:/dev/null",
        "ż",
        &hostile::long_line('x', 100_000),
    ] {
        let _ = ContextProfile::from_options("contest", Some(opt), None);
    }
    for call in [
        "",
        "ż",
        "\0",
        &hostile::long_line('A', 1_000_000),
        "A/B/C/D/E",
        "///",
    ] {
        let _ = ContextProfile::from_options("dx", None, Some(call));
        let _ = OwnCallMatcher::new(OwnCallConfig::with_call(call), None);
    }
}
