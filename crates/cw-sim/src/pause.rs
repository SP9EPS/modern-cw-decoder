//! The `pause-v1` suite (T14.12): a station that comes back after a long break.
//!
//! One station sends a callsign, is silent for 5-20 s and sends a second callsign (28 WPM,
//! machine keying, 400-900 Hz, noise-only lead-in of 6-10 s). The suite measures what the decoder
//! writes into the noise between the two transmissions and whether the second callsign comes out
//! as a word of its own. Every cell exists in `Fixed`
//! and `Multi` tuning on the same clips. Own seed family.
//! **FROZEN once its baseline is measured**: a changed cell, seed rule or text rule invalidates the baseline.

use crate::fading::Fading;
use crate::keying::{Fist, Pause};
use crate::pileup::PileupTune;
use crate::rx::RxParams;
use crate::scenario::{Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are 20_261_115, _117, _119, _120, _121, _123).
pub const PAUSE_SEED: u64 = 20_261_124;

/// Number of clips per cell required for a result to be reported (SPEC §11 interval).
pub const PAUSE_CLIPS: u32 = 50;

/// Keying speed.
pub const PAUSE_WPM: f64 = 28.0;

/// Noise after the second callsign.
pub const PAUSE_LEAD_OUT_S: f64 = 3.0;

/// Breaks of the suite in seconds (added to the nominal word gap).
pub const PAUSE_LENGTHS_S: [f64; 4] = [5.0, 8.0, 13.0, 20.0];

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const PAUSE_SNRS_DB: [f64; 2] = [10.0, -3.0];

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct PauseCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Seed identity of the clips; the `Fixed` and `Multi` cells of a pair share it.
    pub seed_id: u64,
    /// Name in tables and JSON, e.g. `pause-13+10-fixed`.
    pub name: String,
    /// SNR in dB.
    pub snr_db: f64,
    /// Break between the two callsigns in seconds.
    pub pause_s: f64,
    /// Decoder tuning.
    pub tune: PileupTune,
}

/// All cells of the suite, in suite order: each (break, SNR) as a `Fixed`/`Multi` pair.
pub fn pause_cells() -> Vec<PauseCell> {
    let mut v = Vec::new();
    for (pi, &pause_s) in PAUSE_LENGTHS_S.iter().enumerate() {
        for (si, &snr_db) in PAUSE_SNRS_DB.iter().enumerate() {
            let seed_id = (pi as u64 + 1) * 100 + (si as u64 + 1) * 10;
            for (k, tune) in [PileupTune::Fixed, PileupTune::Multi]
                .into_iter()
                .enumerate()
            {
                v.push(PauseCell {
                    id: seed_id + k as u64 + 1,
                    seed_id,
                    name: format!("pause-{pause_s:.0}{snr_db:+.0}-{}", tune.name()),
                    snr_db,
                    pause_s,
                    tune,
                });
            }
        }
    }
    v
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed is derived from `PAUSE_SEED`, the
/// cell's `seed_id` and the clip index only, so the two cells of a pair have identical clips.
/// The text is two different callsigns; `callsigns` lists them in order.
pub fn pause_scenario(cell: &PauseCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(PAUSE_SEED) ^ cell.seed_id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1124);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(6.0, 10.0);
    let first = gen_callsign(&mut rng);
    let mut second = gen_callsign(&mut rng);
    for _ in 0..20 {
        if second != first {
            break;
        }
        second = gen_callsign(&mut rng);
    }
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: PAUSE_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: format!("{first} {second}"),
            fist: Fist {
                pause: Some(Pause {
                    word: 0,
                    seconds: cell.pause_s,
                }),
                ..Fist::machine(PAUSE_WPM)
            },
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: vec![first, second],
        snr_db: cell.snr_db,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pileup::{pileup_cells, pileup_scenario, PILEUP_CLIPS};
    use crate::render::render;
    use std::collections::HashSet;

    #[test]
    fn cells_are_unique_and_paired() {
        let cells = pause_cells();
        assert_eq!(cells.len(), 16);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (16, 16));
        assert!(names.contains("pause-13+10-fixed") && names.contains("pause-5-3-multi"));
        for pair in cells.chunks(2) {
            assert_eq!(pair[0].seed_id, pair[1].seed_id);
            assert_eq!(
                (pair[0].tune, pair[1].tune),
                (PileupTune::Fixed, PileupTune::Multi)
            );
            assert_eq!(
                (pair[0].snr_db, pair[0].pause_s),
                (pair[1].snr_db, pair[1].pause_s)
            );
        }
    }

    #[test]
    fn scenarios_follow_the_definition_and_the_break_is_in_the_audio() {
        for c in pause_cells() {
            for clip in 0..5 {
                let s = pause_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((400.0..=900.0).contains(&s.primary.tx.freq_hz));
                assert!((6.0..=10.0).contains(&s.lead_in_s));
                assert_eq!(s.callsigns.len(), 2);
                assert_ne!(s.callsigns[0], s.callsigns[1]);
                assert_eq!(
                    s.primary.text,
                    format!("{} {}", s.callsigns[0], s.callsigns[1])
                );
                assert!(s.qrm.is_empty());
                let (_, l) = render(&s);
                // the gap between the two words: the break plus the 7-dit word gap
                let n1 = s.callsigns[0].chars().count();
                let gap = l.chars[n1].t_start - l.chars[n1 - 1].t_end;
                let want = c.pause_s + 7.0 * 1.2 / PAUSE_WPM;
                assert!((gap - want).abs() < 1e-9, "{}: {gap}", c.name);
            }
        }
    }

    #[test]
    fn pairs_share_audio_and_render_is_deterministic() {
        let cells = pause_cells();
        let (x, _) = render(&pause_scenario(&cells[0], 3));
        let (y, _) = render(&pause_scenario(&cells[1], 3));
        let (z, _) = render(&pause_scenario(&cells[0], 3));
        assert_eq!(x.len(), y.len());
        assert!(x.iter().zip(&y).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert!(x.iter().zip(&z).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(pause_scenario(&cells[0], 3), pause_scenario(&cells[0], 4));
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in pause_cells() {
            if c.tune == PileupTune::Multi {
                continue; // pairs share clips on purpose
            }
            for clip in 0..PAUSE_CLIPS {
                assert!(seen.insert(pause_scenario(&c, clip).seed), "{}", c.name);
            }
        }
        for c in pileup_cells() {
            for clip in 0..PILEUP_CLIPS {
                assert!(!seen.contains(&pileup_scenario(&c, clip).seed));
            }
        }
    }
}
