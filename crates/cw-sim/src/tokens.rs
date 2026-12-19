//! The `tokens-v1` suite (T21.3b): how often is each of the 11 rare tokens read correctly?
//!
//! The rare tokens are the non-alphanumeric ones of the vocabulary (ids 38-48): `/ ? . , = + - <SK>
//! <KN> <AS> <ERR>` (`+` is `<AR>`). One station, plain text from the word list of `stress-v1`
//! (words of 2-5 letters) with every rare token sent exactly [`TOKENS_PER_CLIP`] times per clip,
//! in a random order, each in a context like the one of the `train-v6` templates: `,` `.` `?`
//! after a word, `-` and `/` between two words, `=` `<AR>` `<SK>` `<KN>` `<AS>` as a word of their
//! own, `<ERR>` right after a broken-off word and before the whole word. Machine keying and a
//! paddle (random habits), 20 and 28 WPM, +10 and -3 dB (2500 Hz band, SPEC §5), a fixed tone,
//! no QRM, no fading. So a cell of [`TOKENS_CLIPS`] clips has `50 * 2 = 100` occurrences of every
//! token. Own seed family ([`TOKENS_SEED`]). **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a
//! changed cell, seed rule or text rule means a new suite with a new name.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{Fist, FistKind};
use crate::plain::plain_words;
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are `20_261_115` ... `_126`, `_130`, `_131`).
pub const TOKENS_SEED: u64 = 20_261_132;

/// Default number of clips per cell.
pub const TOKENS_CLIPS: u32 = 50;

/// Occurrences of every rare token in one clip.
pub const TOKENS_PER_CLIP: usize = 2;

/// Vocabulary ids of the 11 rare tokens (`cw-cli vocab`): `/ ? . , = + - <SK> <KN> <AS> <ERR>`.
pub const TOKENS_IDS: [u8; 11] = [38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48];

/// Keying speeds of the suite.
pub const TOKENS_WPMS: [f64; 2] = [20.0, 28.0];

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const TOKENS_SNRS_DB: [f64; 2] = [10.0, -3.0];

/// Noise after the text.
pub const TOKENS_LEAD_OUT_S: f64 = 2.0;

/// Shortest and longest word of the text, in letters.
const WORD_LEN: (usize, usize) = (2, 5);

/// Keying device of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokensKey {
    /// Computer keying, nominal timing.
    Machine,
    /// Iambic paddle with the habits of `sample_fist`.
    Paddle,
}

impl TokensKey {
    /// All keys in suite order.
    pub const ALL: [TokensKey; 2] = [TokensKey::Machine, TokensKey::Paddle];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            TokensKey::Machine => "machine",
            TokensKey::Paddle => "paddle",
        }
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct TokensCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `paddle-28wpm-3`.
    pub name: String,
    /// Keying device.
    pub key: TokensKey,
    /// Keying speed.
    pub wpm: f64,
    /// SNR in dB.
    pub snr_db: f64,
}

/// All cells in suite order: each key at each speed at each SNR.
pub fn tokens_cells() -> Vec<TokensCell> {
    let mut v = Vec::new();
    for (ki, &key) in TokensKey::ALL.iter().enumerate() {
        for (wi, &wpm) in TOKENS_WPMS.iter().enumerate() {
            for (si, &snr_db) in TOKENS_SNRS_DB.iter().enumerate() {
                v.push(TokensCell {
                    id: (ki as u64 + 1) * 1000 + (wi as u64 + 1) * 100 + (si as u64 + 1) * 10,
                    name: format!("{}-{:.0}wpm{:+.0}", key.name(), wpm, snr_db),
                    key,
                    wpm,
                    snr_db,
                });
            }
        }
    }
    v
}

/// The words of the text: letters only, 2-5 of them.
fn text_words() -> Vec<&'static str> {
    plain_words()
        .into_iter()
        .filter(|w| {
            (WORD_LEN.0..=WORD_LEN.1).contains(&w.chars().count())
                && w.chars().all(|c| c.is_ascii_alphabetic())
        })
        .collect()
}

/// One unit of the text that contains the rare token `id` once.
fn unit(id: u8, words: &[&'static str], rng: &mut Rng) -> String {
    let w = *rng.pick(words);
    match id {
        38 => format!("{w}/{}", *rng.pick(words)),
        39 => format!("{w}?"),
        40 => format!("{w}."),
        41 => format!("{w},"),
        42 => format!("{w} ="),
        43 => format!("{w} <AR>"),
        44 => format!("{w}-{}", *rng.pick(words)),
        45 => format!("{w} <SK>"),
        46 => format!("{w} <KN>"),
        47 => format!("{w} <AS>"),
        _ => {
            // a broken-off word, `<ERR>` without a gap, the whole word
            let cut = rng.int_range(1, w.chars().count() as i64) as usize;
            let prefix: String = w.chars().take(cut).collect();
            format!("{prefix}<ERR> {w}")
        }
    }
}

/// The text of one clip: [`TOKENS_PER_CLIP`] units of every rare token in a random order.
pub fn tokens_text(rng: &mut Rng) -> String {
    let words = text_words();
    let mut units: Vec<String> = Vec::new();
    for _ in 0..TOKENS_PER_CLIP {
        for &id in &TOKENS_IDS {
            units.push(unit(id, &words, rng));
        }
    }
    // Fisher-Yates
    for i in (1..units.len()).rev() {
        let j = rng.int_range(0, i as i64 + 1) as usize;
        units.swap(i, j);
    }
    units.join(" ")
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `TOKENS_SEED`, the
/// cell's `id` and the clip index only.
pub fn tokens_scenario(cell: &TokensCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(TOKENS_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1132);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(3.0, 6.0);
    let fist = match cell.key {
        TokensKey::Machine => Fist::machine(cell.wpm),
        TokensKey::Paddle => sample_fist(FistKind::Paddle, cell.wpm, &mut rng),
    };
    let text = tokens_text(&mut rng);
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: TOKENS_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text,
            fist,
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: cell.snr_db,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// Renders a clip (a convenience for the benchmark and the tests).
pub fn tokens_clip(cell: &TokensCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = tokens_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{BENCH_SEED, OOV_SEED, PROFILE_SEED, VAL_SEED};
    use crate::glue::{glue_cells, glue_scenario, GLUE_SEED};
    use crate::mycall::{MYCALL2_SEED, MYCALL_SEED};
    use crate::pause::PAUSE_SEED;
    use crate::pileup::{PILEUP2_SEED, PILEUP_SEED};
    use crate::stress::STRESS_SEED;
    use cw_core::token::{encode, token_str};
    use std::collections::HashSet;

    #[test]
    fn the_ids_are_the_non_alphanumeric_tokens_of_the_vocabulary() {
        let names: Vec<&str> = TOKENS_IDS.iter().filter_map(|&i| token_str(i)).collect();
        assert_eq!(
            names,
            ["/", "?", ".", ",", "=", "+", "-", "<SK>", "<KN>", "<AS>", "<ERR>"]
        );
        // ids 2..=37 are letters and digits, 38.. are the rare ones
        assert!((2..=37)
            .all(|i| token_str(i).is_some_and(|s| s.chars().all(|c| c.is_ascii_alphanumeric()))));
        assert!(token_str(49).is_none());
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = tokens_cells();
        assert_eq!(cells.len(), 8);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (8, 8));
        assert!(names.contains("machine-20wpm+10") && names.contains("paddle-28wpm-3"));
    }

    #[test]
    fn every_clip_has_every_rare_token_exactly_the_stated_number_of_times() {
        for c in tokens_cells() {
            for clip in 0..6 {
                let s = tokens_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((400.0..=900.0).contains(&s.primary.tx.freq_hz));
                assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
                let toks = encode(&s.primary.text).unwrap();
                for &id in &TOKENS_IDS {
                    let n = toks.iter().filter(|&&t| t == id).count();
                    assert_eq!(n, TOKENS_PER_CLIP, "{} clip {clip}: token {id}", c.name);
                }
                // every letter-or-digit word has 2-5 letters, `<ERR>` is not at a word start
                assert!(!s.primary.text.contains(" <ERR>") && !s.primary.text.starts_with("<ERR>"));
                let kind = s.primary.fist.kind;
                assert_eq!(
                    kind,
                    match c.key {
                        TokensKey::Machine => FistKind::Machine,
                        TokensKey::Paddle => FistKind::Paddle,
                    }
                );
            }
        }
    }

    #[test]
    fn contexts_follow_the_templates() {
        let mut rng = Rng::from_seed(5);
        let words = text_words();
        assert!(words.iter().all(|w| (2..=5).contains(&w.len())));
        for _ in 0..50 {
            assert!(unit(41, &words, &mut rng).ends_with(','));
            assert!(unit(40, &words, &mut rng).ends_with('.'));
            assert!(unit(39, &words, &mut rng).ends_with('?'));
            assert!(unit(42, &words, &mut rng).ends_with(" ="));
            assert!(unit(43, &words, &mut rng).ends_with(" <AR>"));
            let e = unit(48, &words, &mut rng);
            let (pre, whole) = e.split_once("<ERR> ").unwrap();
            assert!(!pre.is_empty() && pre.len() < whole.len() && whole.starts_with(pre));
            let h = unit(44, &words, &mut rng);
            assert!(h.split('-').count() == 2 && !h.contains(' '));
            let s = unit(38, &words, &mut rng);
            assert!(s.split('/').count() == 2 && !s.contains(' '));
        }
    }

    #[test]
    fn the_render_is_deterministic_and_the_machine_has_the_standard_spacing() {
        let c = tokens_cells()
            .into_iter()
            .find(|c| c.name == "machine-20wpm+10")
            .unwrap();
        let (s, a, _) = tokens_clip(&c, 2);
        assert!((s.primary.fist.word_gap - 7.0).abs() < 1e-12);
        let (b, _) = render(&tokens_scenario(&c, 2));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(tokens_scenario(&c, 2), tokens_scenario(&c, 3));
    }

    #[test]
    fn the_seed_family_is_separate_from_the_other_suites() {
        // the base differs from every other suite's base ...
        let others = [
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
            GLUE_SEED,
            20_261_130, // demo clips (cw-web, cw-app)
        ];
        assert!(!others.contains(&TOKENS_SEED));
        // ... the scenario seeds of every clip are distinct, are mixes (never a small number such
        // as the seeds of training and validation: 0..1_000_000 and 999_001...), and differ from
        // the glue-v1 ones
        let glue: HashSet<u64> = glue_cells()
            .iter()
            .flat_map(|c| (0..TOKENS_CLIPS).map(move |k| glue_scenario(c, k).seed))
            .collect();
        let mut seen = HashSet::new();
        for c in tokens_cells() {
            for clip in 0..TOKENS_CLIPS {
                let s = tokens_scenario(&c, clip).seed;
                assert!(seen.insert(s), "{}", c.name);
                assert!(s > 1_000_000_000, "{s}");
                assert!(!glue.contains(&s));
            }
        }
    }
}
