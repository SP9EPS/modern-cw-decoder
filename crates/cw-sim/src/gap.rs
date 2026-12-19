//! The `gap-v1` suite (T21.18): are the word gaps of 3.5 to 7 dits kept?
//!
//! One station, a fixed tone, no QRM, no fading, a character gap of 3 dits, and a word gap that
//! is the variable of the suite. Each clip is [`GAP_WORDS`] words long, mixed from callsigns,
//! plain English words of two or more letters (the list of `stress-v1`), short contest words and numbers (the kinds of
//! text of the T21.13 examples), so that every clip has `GAP_WORDS - 1` word gaps and the
//! reference label keeps every space. Cells: word gap x speed x SNR x keying (a machine, perfect
//! timing; a hand key = the hand model of `synthetic-v1`, a bug or a straight key with the
//! jitter of `sample_fist`, whose word and character gaps are replaced by the cell's and 3 dits).
//! The suite measures how many reference word gaps the decoder writes as a space.
//! Own seed family ([`GAP_SEED`]).
//! **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule or text rule means a
//! new suite with a new name.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{Fist, FistKind};
use crate::plain::plain_words;
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are `20_261_115` ... `_126`, `_130` ... `_134`).
pub const GAP_SEED: u64 = 20_261_135;

/// Default number of clips per cell.
pub const GAP_CLIPS: u32 = 50;

/// Words in a clip (so nine word gaps).
pub const GAP_WORDS: usize = 10;

/// Word gaps of the suite in dits (the character gap is 3).
pub const GAP_WORD_GAPS: [f64; 6] = [3.5, 4.0, 4.5, 5.0, 6.0, 7.0];

/// Keying speeds of the suite.
pub const GAP_WPMS: [f64; 4] = [16.0, 22.0, 28.0, 36.0];

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const GAP_SNRS_DB: [f64; 2] = [10.0, 0.0];

/// Silence before the text.
pub const GAP_LEAD_IN_S: f64 = 1.5;

/// Silence after the text.
pub const GAP_LEAD_OUT_S: f64 = 1.5;

/// Character gap of every cell in dits.
pub const GAP_CHAR_GAP: f64 = 3.0;

/// Short contest words of the text (none is one character long).
const CONTEST_WORDS: [&str; 12] = [
    "CQ", "TEST", "TU", "5NN", "599", "UP", "DE", "QRZ", "73", "GL", "AGN", "PSE",
];

/// The keying of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapKey {
    /// Computer keying, nominal timing, no jitter.
    Machine,
    /// A bug or a straight key (half each), the `hand` model of `synthetic-v1`.
    Hand,
}

impl GapKey {
    /// Both keyings in suite order.
    pub const ALL: [GapKey; 2] = [GapKey::Machine, GapKey::Hand];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            GapKey::Machine => "machine",
            GapKey::Hand => "hand",
        }
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct GapCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `gap4.0-28wpm+10-machine`.
    pub name: String,
    /// Word gap in dits.
    pub word_gap: f64,
    /// Keying speed.
    pub wpm: f64,
    /// SNR in dB.
    pub snr_db: f64,
    /// Keying.
    pub key: GapKey,
}

/// All cells in suite order: each word gap at each speed at each SNR with each keying.
pub fn gap_cells() -> Vec<GapCell> {
    let mut v = Vec::new();
    for (gi, &word_gap) in GAP_WORD_GAPS.iter().enumerate() {
        for (wi, &wpm) in GAP_WPMS.iter().enumerate() {
            for (si, &snr_db) in GAP_SNRS_DB.iter().enumerate() {
                for (ki, &key) in GapKey::ALL.iter().enumerate() {
                    v.push(GapCell {
                        id: (gi as u64 + 1) * 1000
                            + (wi as u64 + 1) * 100
                            + (si as u64 + 1) * 10
                            + (ki as u64 + 1),
                        name: format!(
                            "gap{:.1}-{:.0}wpm{:+.0}-{}",
                            word_gap,
                            wpm,
                            snr_db,
                            key.name()
                        ),
                        word_gap,
                        wpm,
                        snr_db,
                        key,
                    });
                }
            }
        }
    }
    v
}

/// One word of the text: a callsign (0.40), a word of the plain list (0.35), a contest word
/// (0.15) or a number of two to four digits (0.10).
fn gen_word(plain: &[&str], rng: &mut Rng) -> String {
    match rng.choose_weighted(&[0.40, 0.35, 0.15, 0.10]) {
        0 => gen_callsign(rng),
        1 => plain[rng.int_range(0, plain.len() as i64) as usize].to_string(),
        2 => CONTEST_WORDS[rng.int_range(0, CONTEST_WORDS.len() as i64) as usize].to_string(),
        _ => {
            let digits = rng.int_range(2, 5);
            let mut s = String::new();
            for i in 0..digits {
                // no leading zero
                let lo = i64::from(i == 0);
                s.push((b'0' + rng.int_range(lo, 10) as u8) as char);
            }
            s
        }
    }
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `GAP_SEED`, the cell's
/// `id` and the clip index only. The callsigns of the text are not listed (the suite scores gaps).
pub fn gap_scenario(cell: &GapCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(GAP_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1135);
    let freq = rng.range(450.0, 800.0);
    let plain: Vec<&str> = plain_words()
        .into_iter()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    let words: Vec<String> = (0..GAP_WORDS).map(|_| gen_word(&plain, &mut rng)).collect();
    let mut fist = match cell.key {
        GapKey::Machine => Fist::machine(cell.wpm),
        GapKey::Hand => {
            let kind = if rng.bool(0.5) {
                FistKind::Bug
            } else {
                FistKind::Straight
            };
            sample_fist(kind, cell.wpm, &mut rng)
        }
    };
    fist.char_gap = GAP_CHAR_GAP;
    fist.word_gap = cell.word_gap;
    Scenario {
        seed: s,
        lead_in_s: GAP_LEAD_IN_S,
        lead_out_s: GAP_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: words.join(" "),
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
pub fn gap_clip(cell: &GapCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = gap_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = gap_cells();
        assert_eq!(cells.len(), 6 * 4 * 2 * 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (96, 96));
        assert!(names.contains("gap4.0-28wpm+10-machine") && names.contains("gap7.0-36wpm+0-hand"));
    }

    #[test]
    fn texts_have_ten_words_and_single_spaces() {
        for c in gap_cells() {
            for clip in 0..3 {
                let s = gap_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((450.0..=800.0).contains(&s.primary.tx.freq_hz));
                assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
                let t = &s.primary.text;
                assert_eq!(t.split(' ').count(), GAP_WORDS, "{t}");
                assert!(t.split(' ').all(|w| w.chars().count() >= 2), "{t}");
                assert!(!t.starts_with(' ') && !t.ends_with(' ') && !t.contains("  "));
                assert_eq!(s.primary.fist.char_gap, GAP_CHAR_GAP);
                assert_eq!(s.primary.fist.word_gap, c.word_gap);
            }
        }
    }

    #[test]
    fn the_text_mixes_callsigns_plain_words_and_numbers() {
        let c = &gap_cells()[0];
        let (mut with_digit_only, mut with_letters_only, mut with_both) = (0, 0, 0);
        for clip in 0..50 {
            for w in gap_scenario(c, clip).primary.text.split(' ') {
                let d = w.chars().any(|x| x.is_ascii_digit());
                let l = w.chars().any(|x| x.is_ascii_alphabetic());
                match (d, l) {
                    (true, false) => with_digit_only += 1,
                    (false, true) => with_letters_only += 1,
                    _ => with_both += 1,
                }
            }
        }
        assert!(with_digit_only > 20 && with_letters_only > 100 && with_both > 100);
    }

    #[test]
    fn machine_gaps_are_exact_and_hand_gaps_jitter() {
        let find = |n: &str| gap_cells().into_iter().find(|c| c.name == n).unwrap();
        let m = find("gap4.5-22wpm+10-machine");
        let (s, a, l) = gap_clip(&m, 2);
        // the first word gap: after the characters of the first word
        let n = s.primary.text.split(' ').next().unwrap().chars().count();
        let gap = l.chars[n].t_start - l.chars[n - 1].t_end;
        assert!((gap - 4.5 * 1.2 / 22.0).abs() < 1e-9, "{gap}");
        let (b, _) = render(&gap_scenario(&m, 2));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(gap_scenario(&m, 2), gap_scenario(&m, 3));
        let h = find("gap4.5-22wpm+10-hand");
        let f = gap_scenario(&h, 0).primary.fist;
        assert!(matches!(f.kind, FistKind::Bug | FistKind::Straight));
        assert!(f.jitter_gap > 0.0 && f.jitter_mark > 0.0);
    }

    #[test]
    fn hand_keying_is_the_hand_model_of_synthetic_v1() {
        let c = gap_cells()
            .into_iter()
            .find(|c| c.key == GapKey::Hand)
            .unwrap();
        let (mut bug, mut straight) = (0, 0);
        for clip in 0..60 {
            match gap_scenario(&c, clip).primary.fist.kind {
                FistKind::Bug => bug += 1,
                FistKind::Straight => straight += 1,
                _ => panic!("other keying"),
            }
        }
        assert!(bug > 15 && straight > 15, "{bug} {straight}");
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in gap_cells() {
            for clip in 0..GAP_CLIPS {
                assert!(seen.insert(gap_scenario(&c, clip).seed), "{}", c.name);
            }
        }
    }
}
