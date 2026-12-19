//! Token corpora of simulated traffic for the language models (T8.2, T38.4): the general corpus of
//! `lm-train`, the mode corpora of the decoder's context, and the callsigns of an SCP file. Shared
//! by the benchmarks of `cw-cli` and the data commands (`lm-train`).

use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, SPACE};
use cw_engine::LmMode;
use cw_sim::profile_text::{gen_traffic, Traffic};
use cw_sim::textgen::gen_message_weighted;

/// Message kind weights: no random groups (CQ, callers, reports, endings, fill, ragchew, -, lists).
const WEIGHTS: [f64; 8] = [3.0, 3.0, 3.0, 1.5, 1.0, 0.5, 0.0, 1.0];

/// Seed of the corpus of the contest mode model (`--traffic contest`). Its own family: not a seed
/// of any benchmark suite (test `mode_seeds_are_not_suite_seeds`).
pub(crate) const CONTEST_CORPUS_SEED: u64 = 20_261_140;
/// Seed of the corpus of the conversation mode model (`--traffic ragchew`).
pub(crate) const RAGCHEW_CORPUS_SEED: u64 = 20_261_141;
/// Seed of the corpus of the DX mode model (`--traffic dx`).
pub(crate) const DX_CORPUS_SEED: u64 = 20_261_142;
/// The speeds of the mode corpora: clip `i` of a corpus is generated at `TRAFFIC_CORPUS_WPMS[i % 5]`,
/// in turn, so that the corpus has the messages of every speed of the benchmark (a message at a
/// slow speed is longer, so at one speed a clip of 6 to 10 s can hold a single message).
pub(crate) const TRAFFIC_CORPUS_WPMS: [f64; 5] = cw_sim::bench::BENCH_WPMS;

/// Traffic kind and corpus seed of a mode model (the same as `lm-train --traffic` for that mode).
pub fn mode_traffic(mode: LmMode) -> (Traffic, u64) {
    match mode {
        LmMode::Contest => (Traffic::ContestZone, CONTEST_CORPUS_SEED),
        LmMode::Ragchew => (Traffic::Ragchew, RAGCHEW_CORPUS_SEED),
        LmMode::Dx => (Traffic::Dx, DX_CORPUS_SEED),
    }
}

/// Callsigns of an SCP file: first word of each line, upper case, letters and digits (and `/`).
pub fn parse_scp(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_ascii_uppercase)
        .filter(|c| c.len() >= 3 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '/'))
        .collect()
}

/// A token corpus of `n` tokens of `kind` traffic, reproducible from `seed`: clips of
/// [`gen_traffic`] (6 to 10 s each, as the benchmark's text), each followed by a space, cut at
/// `n`. Clip `i` is keyed at `TRAFFIC_CORPUS_WPMS[i % 5]`.
pub fn traffic_corpus(kind: Traffic, n: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng::from_seed(seed);
    let mut tokens: Vec<u8> = Vec::with_capacity(n + 64);
    let mut clip_no = 0usize;
    while tokens.len() < n {
        let wpm = TRAFFIC_CORPUS_WPMS[clip_no % TRAFFIC_CORPUS_WPMS.len()];
        clip_no += 1;
        let clip = gen_traffic(kind, wpm, 6.0, 10.0, &mut rng);
        tokens.extend(encode_lossy(&clip.text));
        tokens.push(SPACE);
    }
    tokens.truncate(n);
    tokens
}

/// The corpus of the mode model `mode` with `n` tokens (the corpus `lm-train --traffic` uses).
pub(crate) fn mode_corpus(mode: LmMode, n: usize) -> Vec<u8> {
    let (kind, seed) = mode_traffic(mode);
    traffic_corpus(kind, n, seed)
}

/// A token corpus of about `n` tokens (messages separated by a space), reproducible from `seed`.
/// With `scp`, each callsign of a message is replaced with probability 1/2 by one from the list.
pub fn corpus(n: usize, seed: u64, scp: &[String]) -> Vec<u8> {
    let mut rng = Rng::from_seed(seed);
    let mut tokens: Vec<u8> = Vec::with_capacity(n + 64);
    while tokens.len() < n {
        let msg = gen_message_weighted(&WEIGHTS, &mut rng);
        let mut text = msg.text;
        if !scp.is_empty() {
            for cs in &msg.callsigns {
                if rng.bool(0.5) {
                    let pick = &scp[rng.int_range(0, scp.len() as i64) as usize];
                    text = text
                        .split(' ')
                        .map(|w| if w == cs { pick.as_str() } else { w })
                        .collect::<Vec<_>>()
                        .join(" ");
                }
            }
        }
        tokens.extend(encode_lossy(&text));
        tokens.push(SPACE);
    }
    tokens.truncate(n);
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corpus_is_reproducible_and_has_the_requested_length() {
        let a = corpus(5000, 7, &[]);
        assert_eq!(a.len(), 5000);
        assert_eq!(a, corpus(5000, 7, &[]));
        assert_ne!(a, corpus(5000, 8, &[]));
        assert!(a.iter().all(|&t| t != 0), "no blanks in text");
    }

    #[test]
    fn traffic_corpus_is_reproducible_and_has_the_requested_length() {
        let a = traffic_corpus(Traffic::ContestZone, 5000, CONTEST_CORPUS_SEED);
        assert_eq!(a.len(), 5000);
        assert_eq!(
            a,
            traffic_corpus(Traffic::ContestZone, 5000, CONTEST_CORPUS_SEED)
        );
        assert_ne!(
            a,
            traffic_corpus(Traffic::ContestZone, 5000, CONTEST_CORPUS_SEED + 1)
        );
        assert!(a.iter().all(|&t| t != 0), "no blanks in text");
        assert_eq!(mode_corpus(LmMode::Dx, 3000), mode_corpus(LmMode::Dx, 3000));
    }

    /// Text of a corpus as words (the tokens are decoded with the usual table).
    fn words_of(tokens: &[u8]) -> Vec<String> {
        cw_core::token::decode(tokens)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Words that look like callsigns (a letter and a digit, not a report).
    fn callsign_words(words: &[String]) -> std::collections::HashSet<String> {
        words
            .iter()
            .filter(|w| {
                w.len() >= 3
                    && w.chars().any(|c| c.is_ascii_digit())
                    && w.chars().any(|c| c.is_ascii_alphabetic())
                    && *w != "5NN"
            })
            .cloned()
            .collect()
    }

    #[test]
    fn contest_corpus_has_cq_and_calls_and_ragchew_has_conversation() {
        let contest = words_of(&mode_corpus(LmMode::Contest, 60_000));
        assert!(
            contest.iter().any(|w| w == "5NN"),
            "reports in the contest corpus"
        );
        assert!(
            contest.iter().any(|w| w == "CQ"),
            "CQ in the contest corpus"
        );
        assert!(contest.iter().any(|w| w == "TU"));
        assert!(
            callsign_words(&contest).len() > 100,
            "stations in the contest corpus"
        );
        let ragchew = words_of(&mode_corpus(LmMode::Ragchew, 20_000));
        assert!(
            !ragchew.iter().any(|w| w == "5NN"),
            "no contest reports in conversation"
        );
        assert!(ragchew.len() > 500);
    }

    #[test]
    fn dx_corpus_has_many_stations_and_a_real_alphabet() {
        let tokens = mode_corpus(LmMode::Dx, 60_000);
        let dx = words_of(&tokens);
        assert!(dx.iter().any(|w| w == cw_sim::profile_text::DX_CALL));
        let calls = callsign_words(&dx);
        assert!(
            calls.len() > 100,
            "{} distinct callsigns in the DX corpus",
            calls.len()
        );
        // the model's alphabet (its unigrams, `counts[0]` of the stored model) has more than the
        // 24 symbols of the phrases alone: the stations of every speed are in it
        let mut lm = cw_lang::NgramModel::new();
        lm.train(&tokens);
        lm.prune();
        let json: serde_json::Value = serde_json::from_str(&lm.to_json().unwrap()).unwrap();
        let symbols = json["counts"][0].as_object().unwrap().len();
        assert!(symbols > 24, "{symbols} symbols in the DX model");
    }

    #[test]
    fn mode_seeds_are_distinct_and_not_suite_seeds() {
        use cw_sim::bench::{BENCH_SEED, OOV_SEED, PROFILE_SEED, VAL_SEED};
        use cw_sim::callrep::CALLREP_SEED;
        use cw_sim::fist::FIST_SEED;
        use cw_sim::glue::GLUE_SEED;
        use cw_sim::mycall::{MYCALL2_SEED, MYCALL_SEED};
        use cw_sim::pause::PAUSE_SEED;
        use cw_sim::pileup::{PILEUP2_SEED, PILEUP_SEED};
        use cw_sim::stress::STRESS_SEED;
        use cw_sim::tokens::TOKENS_SEED;
        let suites = [
            BENCH_SEED,
            OOV_SEED,
            VAL_SEED,
            PROFILE_SEED,
            STRESS_SEED,
            PILEUP_SEED,
            PILEUP2_SEED,
            PAUSE_SEED,
            MYCALL_SEED,
            MYCALL2_SEED,
            CALLREP_SEED,
            FIST_SEED,
            GLUE_SEED,
            TOKENS_SEED,
            1, // the default seed of the general corpus
        ];
        let mode = [CONTEST_CORPUS_SEED, RAGCHEW_CORPUS_SEED, DX_CORPUS_SEED];
        for s in mode {
            assert!(!suites.contains(&s), "mode corpus seed {s} is a suite seed");
        }
        let distinct: std::collections::HashSet<u64> = mode.into_iter().collect();
        assert_eq!(distinct.len(), 3);
    }

    #[test]
    fn scp_callsigns_appear_in_the_corpus() {
        let scp = vec!["ZZ9ZZZ".to_string()];
        let with = corpus(20000, 3, &scp);
        let text: String = with
            .iter()
            .map(|&t| cw_core::token::token_str(t).unwrap_or("?"))
            .collect();
        assert!(text.contains("ZZ9ZZZ"));
        let without: String = corpus(20000, 3, &[])
            .iter()
            .map(|&t| cw_core::token::token_str(t).unwrap_or("?"))
            .collect();
        assert!(!without.contains("ZZ9ZZZ"));
    }

    #[test]
    fn scp_parsing_skips_comments_and_junk() {
        let got = parse_scp("# header\nSP9ABC 12 x\n\ndl1xyz\nAB\n!!!!\nW1AW/4\n");
        assert_eq!(got, vec!["SP9ABC", "DL1XYZ", "W1AW/4"]);
    }
}

/// Security task S2: an SCP file from outside gives callsigns or nothing, never a panic.
#[cfg(test)]
mod hostile_tests {
    use super::*;
    use cw_testkit::hostile;

    #[test]
    fn scp_hostile_text() {
        for c in hostile::all_for(b"# c\nSP9ABC extra\nW1AW\n", 102) {
            let _ = parse_scp(&String::from_utf8_lossy(&c));
        }
        let long = format!("{}\nSP9ABC\n", hostile::long_line('A', 4_000_000));
        let v = parse_scp(&long);
        assert!(v.contains(&"SP9ABC".to_string()));
    }
}
