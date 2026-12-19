#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Acceptance of `models/lm-v1.json` (T8.2). The file is produced by
//! the data command `lm-train --tokens 3000000 --seed 1 --out models/lm-v1.json`.

use cw_core::token::encode;
use cw_lang::NgramModel;
use std::path::Path;

fn lm() -> NgramModel {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/lm-v1.json");
    NgramModel::load(&p).expect("models/lm-v1.json (generate it with the data command `lm-train`)")
}

fn tok(s: &str) -> Vec<u8> {
    encode(s).unwrap()
}

#[test]
fn the_size_limit_holds() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/lm-v1.json");
    assert!(std::fs::metadata(p).unwrap().len() < 20_000_000);
}

#[test]
fn test_follows_tes_and_5nn_is_common() {
    let m = lm();
    let s_t = m.score(&tok("TES"), tok("T")[0]);
    let s_n = m.score(&tok("5N"), tok("N")[0]);
    eprintln!("S(T|TES) = {s_t:.3}, S(N|5N) = {s_n:.3}");
    assert!(s_t > 0.3, "{s_t}");
    assert!(s_n > 0.5, "{s_n}");
}

#[test]
fn a_real_word_scores_higher_than_a_random_string() {
    let m = lm();
    let test = m.sequence_log_score(&tok("TEST"));
    let junk = m.sequence_log_score(&tok("QZXJ"));
    eprintln!("TEST {test:.2}  QZXJ {junk:.2}");
    assert!(junk < test, "{junk} !< {test}");
    // and a typical exchange against the same letters shuffled
    let good = m.sequence_log_score(&tok("CQ TEST SP9ABC"));
    let bad = m.sequence_log_score(&tok("TQC SETT BC9PAS"));
    assert!(bad < good);
}

#[test]
fn every_score_is_in_zero_one() {
    let m = lm();
    for h in ["", "C", "CQ ", "TES", "5N", "SP9", "QZX"] {
        for t in 1..49u8 {
            let s = m.score(&tok(h), t);
            assert!(s > 0.0 && s <= 1.0, "S({t} | {h}) = {s}");
        }
    }
}
