//! The `clean-v1` suite (T21.2, steps 1-2): very strong and digitally clean signals.
//!
//! One station, machine keying with the standard spacing (word gap 7 dits), a fixed tone, no QRM,
//! no fading, no receiver filter or AGC (the audio goes to the decoder as `f32`, never through a
//! 16-bit file). Speeds 12, 20, 28, 36 and 45 WPM, SNRs +30, +45, +60 and +80 dB and "no noise"
//! (the noise amplitude is exactly zero, so the gaps are digital silence), envelope rise and fall
//! of 1 and 5 ms. The text of every other clip is contest traffic, of the others plain words. Own
//! seed family ([`CLEAN_SEED`]). **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a changed cell,
//! seed rule or text rule means a new suite with a new name.

use crate::fading::Fading;
use crate::keying::Fist;
use crate::plain::gen_plain_text;
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::{gen_text_for_duration, keyed_duration_s};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are `20_261_115` ... `_126` and `_130` ...
/// `_132`).
pub const CLEAN_SEED: u64 = 20_261_133;

/// Default number of clips per cell.
pub const CLEAN_CLIPS: u32 = 50;

/// Keying speeds of the suite.
pub const CLEAN_WPMS: [f64; 5] = [12.0, 20.0, 28.0, 36.0, 45.0];

/// Finite SNRs of the suite in dB (2500 Hz band, SPEC §5); the fifth condition is "no noise".
pub const CLEAN_SNRS_DB: [f64; 4] = [30.0, 45.0, 60.0, 80.0];

/// Rise = fall time of the keying envelope, ms.
pub const CLEAN_RISE_MS: [f64; 2] = [1.0, 5.0];

/// `snr_db` that stands for "no noise": the noise standard deviation is then about `1e-50`
/// times the signal amplitude, which is zero in `f32`, so the noise is exactly zero.
pub const NO_NOISE_SNR_DB: f64 = 1000.0;

/// Noise before and after the text (silence in the "no noise" condition).
pub const CLEAN_LEAD_IN_S: f64 = 2.0;
/// Time after the text.
pub const CLEAN_LEAD_OUT_S: f64 = 2.0;

/// Shortest and longest keying time of the text, seconds.
pub const CLEAN_DUR_S: (f64, f64) = (12.0, 18.0);

/// Weights of the contest messages (the same as in `stress-v1`, copied so that this suite stays
/// frozen when that one is touched).
const CONTEST_WEIGHTS: [f64; 8] = [3.0, 3.0, 3.0, 1.5, 1.0, 0.0, 0.0, 1.0];

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `28wpm+60-r5` or `28wpm-none-r5`.
    pub name: String,
    /// Keying speed.
    pub wpm: f64,
    /// SNR in dB; [`NO_NOISE_SNR_DB`] for "no noise".
    pub snr_db: f64,
    /// Envelope rise = fall time, ms.
    pub rise_ms: f64,
}

impl CleanCell {
    /// True for the "no noise" condition.
    pub fn no_noise(&self) -> bool {
        self.snr_db >= NO_NOISE_SNR_DB
    }
}

/// Name of the noise condition of an SNR: `+60` or `none`.
pub fn snr_label(snr_db: f64) -> String {
    if snr_db >= NO_NOISE_SNR_DB {
        "none".to_string()
    } else {
        format!("{snr_db:+.0}")
    }
}

/// All noise conditions of the suite in order: the finite SNRs, then "no noise".
pub fn clean_snrs() -> Vec<f64> {
    let mut v = CLEAN_SNRS_DB.to_vec();
    v.push(NO_NOISE_SNR_DB);
    v
}

/// A cell of the grid at `wpm`, `snr_db` and `rise_ms` (the `id` follows the position of the
/// three in the suite's lists; a value outside them, used by the informational probes of the
/// benchmark, gets the id of its neighbours' scheme with the SNR rounded).
pub fn clean_cell(wpm: f64, snr_db: f64, rise_ms: f64) -> CleanCell {
    let pos = |v: f64, l: &[f64]| {
        l.iter()
            .position(|x| (x - v).abs() < 1e-9)
            .map_or(0, |p| p + 1)
    };
    let w = pos(wpm, &CLEAN_WPMS) as u64;
    let r = pos(rise_ms, &CLEAN_RISE_MS) as u64;
    // the SNR enters the id as a number, so a probe at 55 dB has its own, stable id
    let s = if snr_db >= NO_NOISE_SNR_DB {
        999
    } else {
        (snr_db.round() as i64 + 500) as u64
    };
    CleanCell {
        id: w * 1_000_000 + r * 100_000 + s,
        name: format!("{:.0}wpm{}-r{:.0}", wpm, snr_label(snr_db), rise_ms),
        wpm,
        snr_db,
        rise_ms,
    }
}

/// All cells in suite order: each speed at each noise condition at each rise time.
pub fn clean_cells() -> Vec<CleanCell> {
    let snrs = clean_snrs();
    let mut v = Vec::new();
    for &wpm in &CLEAN_WPMS {
        for &snr in &snrs {
            for &rise in &CLEAN_RISE_MS {
                v.push(clean_cell(wpm, snr, rise));
            }
        }
    }
    v
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `CLEAN_SEED`, the cell's
/// speed, rise time and the clip index only (**not** from the SNR: the same clip, i.e. the same
/// text, tone and noise realisation, is sent at every noise level). Even clips carry contest
/// traffic, odd clips plain words.
pub fn clean_scenario(cell: &CleanCell, clip: u32) -> Scenario {
    let key = (cell.wpm.round() as u64) * 100 + cell.rise_ms.round() as u64;
    let s = mix(mix(mix(CLEAN_SEED) ^ key) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1133);
    let freq = rng.range(400.0, 900.0);
    let text = if clip.is_multiple_of(2) {
        gen_text_for_duration(
            &CONTEST_WEIGHTS,
            cell.wpm,
            CLEAN_DUR_S.0,
            CLEAN_DUR_S.1,
            &mut rng,
        )
        .text
    } else {
        let dur = |t: &str| keyed_duration_s(t, cell.wpm, 3.0, 7.0);
        gen_plain_text(&dur, CLEAN_DUR_S.0, CLEAN_DUR_S.1, &mut rng).text
    };
    let mut tx = TxParams::clean(freq);
    tx.rise_ms = cell.rise_ms;
    tx.fall_ms = cell.rise_ms;
    Scenario {
        seed: s,
        lead_in_s: CLEAN_LEAD_IN_S,
        lead_out_s: CLEAN_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text,
            fist: Fist::machine(cell.wpm),
            tx,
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
pub fn clean_clip(cell: &CleanCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = clean_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{BENCH_SEED, OOV_SEED, PROFILE_SEED, VAL_SEED};
    use crate::glue::GLUE_SEED;
    use crate::mycall::{MYCALL2_SEED, MYCALL_SEED};
    use crate::pause::PAUSE_SEED;
    use crate::pileup::{PILEUP2_SEED, PILEUP_SEED};
    use crate::stress::STRESS_SEED;
    use crate::tokens::TOKENS_SEED;
    use std::collections::HashSet;

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = clean_cells();
        assert_eq!(cells.len(), 5 * 5 * 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (50, 50));
        assert!(names.contains("28wpm+60-r5") && names.contains("45wpmnone-r1"));
        assert_eq!(cells.iter().filter(|c| c.no_noise()).count(), 10);
    }

    #[test]
    fn a_clip_is_the_same_at_every_noise_level_but_the_noise() {
        let a = clean_scenario(&clean_cell(28.0, 30.0, 5.0), 3);
        let b = clean_scenario(&clean_cell(28.0, NO_NOISE_SNR_DB, 5.0), 3);
        assert_eq!(a.primary, b.primary);
        assert_eq!(a.seed, b.seed);
        assert_ne!(a.snr_db, b.snr_db);
        // the rise time and the speed do change the clip
        assert_ne!(clean_scenario(&clean_cell(28.0, 30.0, 1.0), 3).seed, a.seed);
        assert_ne!(clean_scenario(&clean_cell(20.0, 30.0, 5.0), 3).seed, a.seed);
    }

    #[test]
    fn scenarios_follow_the_definition() {
        for c in clean_cells() {
            for clip in 0..4 {
                let s = clean_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((400.0..=900.0).contains(&s.primary.tx.freq_hz));
                assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
                assert!(s.rx.filter.is_none() && s.rx.agc.is_none());
                assert!((s.primary.tx.rise_ms - c.rise_ms).abs() < 1e-12);
                assert!((s.primary.tx.fall_ms - c.rise_ms).abs() < 1e-12);
                assert!((s.primary.fist.word_gap - 7.0).abs() < 1e-12);
                let dur = keyed_duration_s(&s.primary.text, c.wpm, 3.0, 7.0);
                assert!(dur >= CLEAN_DUR_S.0 - 1e-9, "{} {dur}", c.name);
                assert!(!s.primary.text.is_empty());
            }
        }
    }

    #[test]
    fn even_clips_are_contest_text_and_odd_clips_plain_words() {
        let c = clean_cell(20.0, 30.0, 5.0);
        let words: HashSet<&str> = crate::plain::plain_words().into_iter().collect();
        for clip in 0..8 {
            let t = clean_scenario(&c, clip).primary.text;
            let plain = t.split(' ').all(|w| words.contains(w));
            assert_eq!(plain, clip % 2 == 1, "clip {clip}: {t}");
        }
    }

    #[test]
    fn no_noise_means_exact_digital_silence_before_the_text() {
        let c = clean_cell(28.0, NO_NOISE_SNR_DB, 5.0);
        assert!(c.no_noise());
        let (s, audio, _) = clean_clip(&c, 0);
        let n = ((s.lead_in_s - 0.1) * 8000.0) as usize;
        assert!(audio[..n].iter().all(|&x| x == 0.0));
        assert!(audio.iter().any(|&x| x.abs() > 0.01), "the signal is there");
        // +80 dB is noisy in comparison: not exactly zero
        let (_, noisy, _) = clean_clip(&clean_cell(28.0, 80.0, 5.0), 0);
        assert!(noisy[..n].iter().any(|&x| x != 0.0));
    }

    #[test]
    fn the_render_is_deterministic() {
        let c = clean_cell(36.0, 60.0, 1.0);
        let (_, a, _) = clean_clip(&c, 5);
        let (b, _) = render(&clean_scenario(&c, 5));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
    }

    #[test]
    fn the_seed_family_is_separate_from_the_other_suites() {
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
            TOKENS_SEED,
            20_261_130, // demo clips (cw-web, cw-app)
        ];
        assert!(!others.contains(&CLEAN_SEED));
        // scenario seeds: distinct per (speed, rise, clip), mixes (never small numbers)
        let mut seen = HashSet::new();
        for &w in &CLEAN_WPMS {
            for &r in &CLEAN_RISE_MS {
                for clip in 0..CLEAN_CLIPS {
                    let s = clean_scenario(&clean_cell(w, 30.0, r), clip).seed;
                    assert!(seen.insert(s));
                    assert!(s > 1_000_000_000, "{s}");
                }
            }
        }
    }
}
