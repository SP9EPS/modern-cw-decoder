//! The `pileup-v1` suite (T14.1) and `pileup-v2` (T14.8): the start of short transmissions in fixed and multi tuning.
//!
//! One primary station sends one callsign `repeats` times (28 WPM, machine keying, 400-900 Hz)
//! after a noise-only lead-in of 6-15 s, so the detector is warm when it starts. Every cell exists
//! twice, in `Fixed` and `Multi` tuning, on the same clips (paired cells share `seed_id`). The
//! `crowd` cells add three other stations at least 150 Hz from the primary. Own seed family.
//! **FROZEN once its baseline is measured**: a changed cell, seed rule or text rule invalidates the baseline.

use crate::fading::Fading;
use crate::keying::Fist;
use crate::rx::RxParams;
use crate::scenario::{QrmStation, Scenario, Station};
use crate::textgen::{gen_callsign, gen_text_for_duration, keyed_duration_s};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are 20_261_115, _117, _119, _120, _123).
pub const PILEUP_SEED: u64 = 20_261_121;

/// Seed base of `pileup-v2` (T14.8), an own family next to `PILEUP_SEED`.
pub const PILEUP2_SEED: u64 = 20_261_122;

/// Number of clips per cell required for a result to be reported (SPEC §11 interval).
pub const PILEUP_CLIPS: u32 = 50;

/// Keying speed of the primary station.
pub const PILEUP_WPM: f64 = 28.0;

/// Silence after the primary's last character.
pub const PILEUP_LEAD_OUT_S: f64 = 3.0;

/// Smallest distance of another station from the primary in the `crowd` cells.
pub const CROWD_MIN_OFFSET_HZ: f64 = 150.0;

/// Which suite a cell belongs to: `pileup-v1` (T14.1) or the harder `pileup-v2` (T14.8, more
/// repeats at lower SNR and stronger neighbours, for the callsign tracker).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PileupSuite {
    /// `pileup-v1`.
    V1,
    /// `pileup-v2`.
    V2,
}

impl PileupSuite {
    /// Suite name as in `--suite`.
    pub fn name(self) -> &'static str {
        match self {
            PileupSuite::V1 => "pileup-v1",
            PileupSuite::V2 => "pileup-v2",
        }
    }

    /// Seed base of the suite.
    pub fn seed(self) -> u64 {
        match self {
            PileupSuite::V1 => PILEUP_SEED,
            PileupSuite::V2 => PILEUP2_SEED,
        }
    }

    /// Range of the other stations' level relative to the primary, in dB (`crowd` cells).
    fn crowd_rel_db(self) -> (f64, f64) {
        match self {
            PileupSuite::V1 => (-3.0, 3.0),
            PileupSuite::V2 => (0.0, 6.0),
        }
    }
}

/// How the decoder is tuned for a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PileupTune {
    /// `Mode::Fixed` at the primary's frequency.
    Fixed,
    /// `Mode::Multi`: the detector opens channels by itself.
    Multi,
}

impl PileupTune {
    /// Name used in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            PileupTune::Fixed => "fixed",
            PileupTune::Multi => "multi",
        }
    }
}

/// One cell of the suite.
#[derive(Clone, Debug)]
pub struct PileupCell {
    /// The suite the cell belongs to.
    pub suite: PileupSuite,
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Seed identity of the clips; the `Fixed` and `Multi` cells of a pair share it.
    pub seed_id: u64,
    /// Name in tables and JSON.
    pub name: &'static str,
    /// SNR in a 2500 Hz band (SPEC §5).
    pub snr_db: f64,
    /// How many times the primary sends its callsign.
    pub repeats: u32,
    /// Number of other stations.
    pub others: u32,
    /// Decoder tuning.
    pub tune: PileupTune,
}

type Cond = (u64, &'static str, &'static str, f64, u32, u32);

fn paired(suite: PileupSuite, conds: &[Cond]) -> Vec<PileupCell> {
    use PileupTune::*;
    let mut v = Vec::new();
    for &(id, fixed, multi, snr_db, repeats, others) in conds {
        for (cid, name, tune) in [(id, fixed, Fixed), (id + 1, multi, Multi)] {
            v.push(PileupCell {
                suite,
                id: cid,
                seed_id: id,
                name,
                snr_db,
                repeats,
                others,
                tune,
            });
        }
    }
    v
}

/// All cells of `pileup-v1`, in suite order: each condition as a `Fixed`/`Multi` pair.
pub fn pileup_cells() -> Vec<PileupCell> {
    paired(
        PileupSuite::V1,
        &[
            (1, "onset-r1+10-fixed", "onset-r1+10-multi", 10.0, 1, 0),
            (3, "onset-r1+3-fixed", "onset-r1+3-multi", 3.0, 1, 0),
            (5, "onset-r1-3-fixed", "onset-r1-3-multi", -3.0, 1, 0),
            (11, "onset-r2+3-fixed", "onset-r2+3-multi", 3.0, 2, 0),
            (13, "onset-r2-3-fixed", "onset-r2-3-multi", -3.0, 2, 0),
            (21, "onset-r3-3-fixed", "onset-r3-3-multi", -3.0, 3, 0),
            (23, "onset-r3-6-fixed", "onset-r3-6-multi", -6.0, 3, 0),
            (31, "crowd-r2+3-fixed", "crowd-r2+3-multi", 3.0, 2, 3),
            (33, "crowd-r2+10-fixed", "crowd-r2+10-multi", 10.0, 2, 3),
        ],
    )
}

/// All cells of `pileup-v2` (T14.8): many repeats at low SNR and a crowd of other stations that
/// are 0-6 dB stronger than the primary, where repeats can still be wrong or mixed up.
pub fn pileup2_cells() -> Vec<PileupCell> {
    paired(
        PileupSuite::V2,
        &[
            (101, "rep-r2-9-fixed", "rep-r2-9-multi", -9.0, 2, 0),
            (103, "rep-r3-9-fixed", "rep-r3-9-multi", -9.0, 3, 0),
            (105, "rep-r4-9-fixed", "rep-r4-9-multi", -9.0, 4, 0),
            (107, "rep-r4-12-fixed", "rep-r4-12-multi", -12.0, 4, 0),
            (111, "crowd-r3-3-fixed", "crowd-r3-3-multi", -3.0, 3, 3),
            (113, "crowd-r3+3-fixed", "crowd-r3+3-multi", 3.0, 3, 3),
            (115, "crowd-r4-6-fixed", "crowd-r4-6-multi", -6.0, 4, 3),
        ],
    )
}

/// The cells of a suite.
pub fn pileup_cells_for(suite: PileupSuite) -> Vec<PileupCell> {
    match suite {
        PileupSuite::V1 => pileup_cells(),
        PileupSuite::V2 => pileup2_cells(),
    }
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed is derived from `PILEUP_SEED`, the
/// cell's `seed_id` and the clip index only, so the two cells of a pair have identical clips.
pub fn pileup_scenario(cell: &PileupCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(cell.suite.seed()) ^ cell.seed_id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1121);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(6.0, 15.0);
    let call = gen_callsign(&mut rng);
    let text = vec![call.as_str(); cell.repeats.max(1) as usize].join(" ");
    let total_s = lead_in_s + keyed_duration_s(&text, PILEUP_WPM, 3.0, 7.0) + PILEUP_LEAD_OUT_S;
    let mut qrm: Vec<QrmStation> = Vec::new();
    for _ in 0..cell.others {
        // 150-400 Hz from the primary, inside 250-1500 Hz, at least 80 Hz from the other callers
        let mut f = freq + CROWD_MIN_OFFSET_HZ;
        for _ in 0..100 {
            let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
            let cand = freq + sign * rng.range(CROWD_MIN_OFFSET_HZ, 400.0);
            let apart = qrm
                .iter()
                .all(|q| (q.station.tx.freq_hz - cand).abs() >= 80.0);
            if (250.0..=1500.0).contains(&cand) && apart {
                f = cand;
                break;
            }
        }
        let wpm = rng.range(22.0, 34.0);
        let start_s = rng.range(0.0, lead_in_s);
        let len = total_s - start_s;
        let text = gen_text_for_duration(
            &[3.0, 3.0, 3.0, 1.5, 1.0, 0.0, 0.0, 1.0],
            wpm,
            len + 2.0,
            len + 6.0,
            &mut rng,
        )
        .text;
        qrm.push(QrmStation {
            station: Station {
                text,
                fist: Fist::machine(wpm),
                tx: TxParams::clean(f),
                fading: Fading::None,
            },
            rel_db: rng.range(cell.suite.crowd_rel_db().0, cell.suite.crowd_rel_db().1),
            start_s,
        });
    }
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: PILEUP_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text,
            fist: Fist::machine(PILEUP_WPM),
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: vec![call],
        snr_db: cell.snr_db,
        qrm,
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
    use crate::bench::{seeded_scenario, BenchCond, BENCH_SEED, OOV_SEED, VAL_SEED};
    use crate::render::render;
    use crate::stress::{stress_cells, stress_scenario, STRESS_CLIPS};
    use std::collections::HashSet;

    fn by_name(name: &str) -> PileupCell {
        pileup_cells()
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no cell {name}"))
    }

    #[test]
    fn cells_are_unique_and_paired() {
        let cells = pileup_cells();
        assert_eq!(cells.len(), 18);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name).collect();
        assert_eq!((ids.len(), names.len()), (18, 18));
        for pair in cells.chunks(2) {
            assert_eq!(pair[0].seed_id, pair[1].seed_id);
            assert_eq!(
                (pair[0].tune, pair[1].tune),
                (PileupTune::Fixed, PileupTune::Multi)
            );
            assert_eq!(pair[0].snr_db, pair[1].snr_db);
            assert_eq!(
                (pair[0].repeats, pair[0].others),
                (pair[1].repeats, pair[1].others)
            );
        }
        let crowd = cells.iter().filter(|c| c.others == 3).count();
        assert_eq!(crowd, 4);
    }

    #[test]
    fn scenarios_follow_the_definition() {
        for c in pileup_cells() {
            for clip in 0..10 {
                let s = pileup_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                let f = s.primary.tx.freq_hz;
                assert!((400.0..=900.0).contains(&f), "{}", c.name);
                assert!((6.0..=15.0).contains(&s.lead_in_s), "{}", c.name);
                assert_eq!(s.lead_out_s, 3.0);
                assert_eq!(s.primary.fist, Fist::machine(28.0));
                assert_eq!(s.callsigns.len(), 1);
                let words: Vec<&str> = s.primary.text.split(' ').collect();
                assert_eq!(words.len(), c.repeats as usize, "{}", c.name);
                assert!(words.iter().all(|w| *w == s.callsigns[0]));
                assert_eq!(s.qrm.len(), c.others as usize, "{}", c.name);
                for q in &s.qrm {
                    assert!((q.station.tx.freq_hz - f).abs() >= 150.0, "{}", c.name);
                    assert!(q.start_s >= 0.0 && q.start_s <= s.lead_in_s);
                }
            }
        }
    }

    #[test]
    fn pairs_have_identical_audio() {
        for (a, b) in [
            ("onset-r1+10-fixed", "onset-r1+10-multi"),
            ("crowd-r2+3-fixed", "crowd-r2+3-multi"),
        ] {
            let (x, _) = render(&pileup_scenario(&by_name(a), 4));
            let (y, _) = render(&pileup_scenario(&by_name(b), 4));
            assert_eq!(x.len(), y.len());
            assert!(x.iter().zip(&y).all(|(p, q)| p.to_bits() == q.to_bits()));
        }
    }

    #[test]
    fn render_is_bit_for_bit_deterministic() {
        for name in ["onset-r3-6-multi", "crowd-r2+10-fixed"] {
            let c = by_name(name);
            let (x, lx) = render(&pileup_scenario(&c, 2));
            let (y, ly) = render(&pileup_scenario(&c, 2));
            assert_eq!(lx.text, ly.text);
            assert_eq!(x.len(), y.len());
            assert!(x.iter().zip(&y).all(|(p, q)| p.to_bits() == q.to_bits()));
            assert_ne!(pileup_scenario(&c, 2), pileup_scenario(&c, 3));
        }
    }

    #[test]
    fn crowd_stations_cover_the_primary() {
        // the other callers are on the air before the primary starts and until its end
        for clip in 0..10 {
            let c = by_name("crowd-r2+3-multi");
            let s = pileup_scenario(&c, clip);
            let (_, l) = render(&s);
            for q in &s.qrm {
                let d = keyed_duration_s(&q.station.text, q.station.fist.wpm, 3.0, 7.0);
                assert!(q.start_s < s.lead_in_s);
                assert!(q.start_s + d >= l.duration_s, "clip {clip}");
            }
        }
    }

    #[test]
    fn v2_cells_are_unique_paired_and_follow_the_definition() {
        let cells = pileup2_cells();
        assert_eq!(cells.len(), 14);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name).collect();
        assert_eq!((ids.len(), names.len()), (14, 14));
        let v1_names: HashSet<&str> = pileup_cells().iter().map(|c| c.name).collect();
        assert!(names.is_disjoint(&v1_names));
        for pair in cells.chunks(2) {
            assert_eq!(pair[0].seed_id, pair[1].seed_id);
            assert_eq!(
                (pair[0].tune, pair[1].tune),
                (PileupTune::Fixed, PileupTune::Multi)
            );
        }
        for c in &cells {
            assert_eq!(c.suite, PileupSuite::V2);
            for clip in 0..5 {
                let s = pileup_scenario(c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                let words: Vec<&str> = s.primary.text.split(' ').collect();
                assert_eq!(words.len(), c.repeats as usize);
                assert_eq!(s.qrm.len(), c.others as usize);
                for q in &s.qrm {
                    assert!((0.0..=6.0).contains(&q.rel_db), "{}", c.name);
                    assert!((q.station.tx.freq_hz - s.primary.tx.freq_hz).abs() >= 150.0);
                }
            }
        }
        // the pair shares its clips
        let a = pileup_scenario(&cells[0], 3);
        let b = pileup_scenario(&cells[1], 3);
        assert_eq!(a, b);
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in pileup_cells() {
            if c.tune == PileupTune::Multi {
                continue; // pairs share clips on purpose
            }
            for clip in 0..PILEUP_CLIPS {
                assert!(seen.insert(pileup_scenario(&c, clip).seed), "{}", c.name);
            }
        }
        for c in pileup2_cells() {
            if c.tune == PileupTune::Multi {
                continue;
            }
            for clip in 0..PILEUP_CLIPS {
                assert!(seen.insert(pileup_scenario(&c, clip).seed), "{}", c.name);
            }
        }
        for c in stress_cells() {
            for clip in 0..STRESS_CLIPS {
                assert!(!seen.contains(&stress_scenario(&c, clip).seed));
            }
        }
        for base in [BENCH_SEED, OOV_SEED, VAL_SEED] {
            for clip in 0..PILEUP_CLIPS {
                let s = seeded_scenario(base, BenchCond::Awgn, 4, 1, clip).seed;
                assert!(!seen.contains(&s));
            }
        }
    }
}
