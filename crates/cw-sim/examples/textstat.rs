#![allow(clippy::unwrap_used)]
//! One-character words in the training text generator (T14.19):
//! `cargo run --release -p cw-sim --example textstat`. Prints, for 3000 scenarios of each preset
//! (seeds 7000..10000), how often one-character words and a digit followed by a callsign occur.
//! Deterministic; does not touch any frozen suite.

use cw_core::score::callsign_shaped;
use cw_core::token::{encode_lossy, token_str};
use cw_sim::dist::{sample_scenario, ScenarioDist};
use std::collections::BTreeMap;

fn is_digit_word(w: &str) -> bool {
    w.chars().count() == 1 && w.chars().all(|c| c.is_ascii_digit())
}

fn main() {
    for name in ["train-v3", "train-v4", "train-v5", "train-v6"] {
        let d = ScenarioDist::preset(name).unwrap();
        let n = 3000u64;
        let (mut words, mut one, mut one_digit, mut texts_one, mut empty) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut digit_then, mut digit_call, mut up, mut up_digit) = (0u64, 0u64, 0u64, 0u64);
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        let mut tokens = [0u64; 49];
        // digit 1-9 as a one-character word followed by a word of more than one character
        let mut digit_before_multi = [0u64; 10];
        for s in 0..n {
            let sc = sample_scenario(&d, 7000 + s);
            let w: Vec<&str> = sc.primary.text.split_whitespace().collect();
            if w.is_empty() {
                empty += 1;
                continue;
            }
            words += w.len() as u64;
            for t in encode_lossy(&sc.primary.text) {
                tokens[usize::from(t)] += 1;
            }
            for pair in w.windows(2) {
                if is_digit_word(pair[0]) && pair[1].chars().count() > 1 {
                    if let Some(d) = pair[0].chars().next().and_then(|c| c.to_digit(10)) {
                        digit_before_multi[d as usize] += 1;
                    }
                }
            }
            let mut has = false;
            for (i, x) in w.iter().enumerate() {
                if x.chars().count() == 1 {
                    one += 1;
                    has = true;
                    *seen.entry((*x).to_string()).or_default() += 1;
                    if is_digit_word(x) {
                        one_digit += 1;
                        if i + 1 < w.len() {
                            digit_then += 1;
                            digit_call += u64::from(callsign_shaped(w[i + 1]));
                        }
                    }
                }
                if *x == "UP" {
                    up += 1;
                    up_digit += u64::from(i + 1 < w.len() && is_digit_word(w[i + 1]));
                }
            }
            texts_one += u64::from(has);
        }
        let mut top: Vec<_> = seen.into_iter().collect();
        top.sort_by_key(|b| std::cmp::Reverse(b.1));
        println!(
            "{name}: texts {n} (empty {empty}), words {words}, one-char words {one} ({:.2}% of words), digit ones {one_digit}; texts with a one-char word {texts_one} ({:.1}%); digit word followed by a word {digit_then}, of which callsign-shaped {digit_call}; UP {up}, UP followed by a digit {up_digit}",
            100.0 * one as f64 / words.max(1) as f64,
            100.0 * texts_one as f64 / n as f64
        );
        println!("  one-char words by count: {top:?}");
        println!(
            "  digit 1-9 as a one-char word before a multi-char word: {:?}",
            &digit_before_multi[1..]
        );
        let total: u64 = tokens[1..].iter().sum();
        let line: Vec<String> = (1..49u8)
            .map(|t| format!("{}={}", token_str(t).unwrap_or("?"), tokens[usize::from(t)]))
            .collect();
        println!(
            "  tokens (total {total}, min {}): {}",
            tokens[1..].iter().min().copied().unwrap_or(0),
            line.join(" ")
        );
    }
}
