//! The `fist-v1` suite (T21.21): does the decoder survive fused letters and short dahs?
//!
//! Two keying defects heard on real recordings (SPEC §15.10, `train-v8`): two letters of a word
//! sent with almost no gap between them (`UR5BV` read as `C5BV`) and dahs shorter than three
//! dits (`RW9RN` read as `S9RN`). One station, a fixed tone, no QRM, no fading. Each clip is
//! [`FIST_CALLS`] callsigns separated by spaces. Cells: defect x fist x speed x SNR. A fused
//! cell fuses **every second** character boundary inside a word on average (`p = 0.5`) with a gap
//! of exactly 1.0, 1.5 or 2.0 dits; a short-dah cell fixes `dah_ratio` at 2.0, 2.3 or 2.6; the
//! `none` cell is the control. The fist is a machine (no jitter) or a hand fist (`sample_fist`
//! of a paddle). The suite counts the callsigns decoded exactly and the fused boundaries whose
//! two letters were both decoded correctly (SPEC §15.11). Own seed family
//! ([`FIST_SEED`]). **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule or
//! text rule means a new suite with a new name.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{Fist, FistKind, Fuse};
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; `gap-v1` has `20_261_135`).
pub const FIST_SEED: u64 = 20_261_136;

/// Default number of clips per cell.
pub const FIST_CLIPS: u32 = 50;

/// Callsigns in a clip.
pub const FIST_CALLS: usize = 6;

/// Keying speeds of the suite.
pub const FIST_WPMS: [f64; 2] = [20.0, 28.0];

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const FIST_SNRS_DB: [f64; 2] = [10.0, 0.0];

/// Silence before the text.
pub const FIST_LEAD_IN_S: f64 = 1.5;

/// Silence after the text.
pub const FIST_LEAD_OUT_S: f64 = 1.5;

/// Probability that a character boundary inside a word is fused in a fused cell.
pub const FIST_FUSE_P: f64 = 0.5;

/// Smallest gap between characters of a hand fist in dits (the gap of `sample_fist` is never
/// shorter; a fused boundary is the only shorter one).
pub const FIST_MIN_CHAR_GAP: f64 = 2.5;

/// The keying defect of a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FistDefect {
    /// Control: no defect.
    None,
    /// Fused letters: the gap (dits) of a fused boundary.
    Fuse(f64),
    /// Short dahs: the `dah_ratio`.
    Dah(f64),
}

impl FistDefect {
    /// The seven defects in suite order.
    pub const ALL: [FistDefect; 7] = [
        FistDefect::None,
        FistDefect::Fuse(1.0),
        FistDefect::Fuse(1.5),
        FistDefect::Fuse(2.0),
        FistDefect::Dah(2.0),
        FistDefect::Dah(2.3),
        FistDefect::Dah(2.6),
    ];

    /// Name in tables and JSON: `none`, `fuse1.5`, `dah2.3`.
    pub fn name(self) -> String {
        match self {
            FistDefect::None => "none".to_string(),
            FistDefect::Fuse(g) => format!("fuse{g:.1}"),
            FistDefect::Dah(r) => format!("dah{r:.1}"),
        }
    }

    /// True for the fused-letter defects.
    pub fn is_fuse(self) -> bool {
        matches!(self, FistDefect::Fuse(_))
    }
}

/// The fist of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FistKey {
    /// Computer keying, nominal timing, no jitter.
    Machine,
    /// A hand fist: `sample_fist` of a paddle.
    Hand,
}

impl FistKey {
    /// Both fists in suite order.
    pub const ALL: [FistKey; 2] = [FistKey::Machine, FistKey::Hand];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            FistKey::Machine => "machine",
            FistKey::Hand => "hand",
        }
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct FistCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `fuse1.5-hand-28wpm+10`.
    pub name: String,
    /// The keying defect.
    pub defect: FistDefect,
    /// The fist.
    pub key: FistKey,
    /// Keying speed.
    pub wpm: f64,
    /// SNR in dB.
    pub snr_db: f64,
}

/// All cells in suite order: each defect with each fist at each speed at each SNR (56).
pub fn fist_cells() -> Vec<FistCell> {
    let mut v = Vec::new();
    for (di, &defect) in FistDefect::ALL.iter().enumerate() {
        for (ki, &key) in FistKey::ALL.iter().enumerate() {
            for (wi, &wpm) in FIST_WPMS.iter().enumerate() {
                for (si, &snr_db) in FIST_SNRS_DB.iter().enumerate() {
                    v.push(FistCell {
                        id: (di as u64 + 1) * 1000
                            + (ki as u64 + 1) * 100
                            + (wi as u64 + 1) * 10
                            + (si as u64 + 1),
                        name: format!(
                            "{}-{}-{:.0}wpm{:+.0}",
                            defect.name(),
                            key.name(),
                            wpm,
                            snr_db
                        ),
                        defect,
                        key,
                        wpm,
                        snr_db,
                    });
                }
            }
        }
    }
    v
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `FIST_SEED`, the cell's
/// `id` and the clip index only. Draw order: tone, six callsigns, the hand fist (hand cells),
/// the seed of the fuse decisions (every cell, used only by fused cells). The callsigns are
/// listed in `Scenario::callsigns`.
pub fn fist_scenario(cell: &FistCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(FIST_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1136);
    let freq = rng.range(450.0, 800.0);
    let calls: Vec<String> = (0..FIST_CALLS).map(|_| gen_callsign(&mut rng)).collect();
    let mut fist = match cell.key {
        FistKey::Machine => Fist::machine(cell.wpm),
        FistKey::Hand => {
            let mut f = sample_fist(FistKind::Paddle, cell.wpm, &mut rng);
            f.char_gap = f.char_gap.max(FIST_MIN_CHAR_GAP);
            f
        }
    };
    let fuse_seed = rng.next_u64();
    match cell.defect {
        FistDefect::None => {}
        FistDefect::Fuse(g) => {
            fist.fuse = Some(Fuse {
                p: FIST_FUSE_P,
                gap: (g, g),
                seed: fuse_seed,
            });
        }
        FistDefect::Dah(r) => fist.dah_ratio = r,
    }
    Scenario {
        seed: s,
        lead_in_s: FIST_LEAD_IN_S,
        lead_out_s: FIST_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: calls.join(" "),
            fist,
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: calls,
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
pub fn fist_clip(cell: &FistCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = fist_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

/// How a character of the text is joined to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    /// First character of a word (no boundary inside a word).
    WordStart,
    /// An ordinary gap between two characters of a word.
    Plain,
    /// A fused gap between two characters of a word.
    Fused,
}

/// The boundary before every character of `text` (spaces are not characters: the list is in the
/// order of `Labels::chars`). Replays the decisions of `key_text`: one `bool(p)` per boundary
/// inside a word from `Rng::from_seed(fuse.seed)`, and one `range` when the boundary is fused.
/// Without `fuse` every boundary inside a word is [`Boundary::Plain`].
pub fn boundaries(text: &str, fuse: Option<&Fuse>) -> Vec<Boundary> {
    let mut rng = fuse.map(|f| Rng::from_seed(f.seed));
    let mut out = Vec::new();
    let mut after_space = true;
    for c in text.chars() {
        if c == ' ' {
            after_space = true;
            continue;
        }
        if after_space {
            out.push(Boundary::WordStart);
            after_space = false;
            continue;
        }
        let mut fused = false;
        if let (Some(f), Some(r)) = (fuse, rng.as_mut()) {
            if r.bool(f.p) {
                let _ = r.range(f.gap.0, f.gap.1);
                fused = true;
            }
        }
        out.push(if fused {
            Boundary::Fused
        } else {
            Boundary::Plain
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn find(n: &str) -> FistCell {
        fist_cells().into_iter().find(|c| c.name == n).unwrap()
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = fist_cells();
        assert_eq!(cells.len(), 7 * 2 * 2 * 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (56, 56));
        assert!(names.contains("fuse1.5-hand-28wpm+10") && names.contains("none-machine-20wpm+0"));
        assert!(names.contains("dah2.3-machine-20wpm+10"));
    }

    #[test]
    fn texts_are_six_callsigns_and_defects_are_set() {
        for c in fist_cells() {
            for clip in 0..3 {
                let s = fist_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((450.0..=800.0).contains(&s.primary.tx.freq_hz));
                assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
                assert_eq!(s.callsigns.len(), FIST_CALLS);
                assert_eq!(s.primary.text, s.callsigns.join(" "));
                let f = &s.primary.fist;
                match c.defect {
                    FistDefect::None => assert!(f.fuse.is_none()),
                    FistDefect::Fuse(g) => {
                        let fu = f.fuse.as_ref().unwrap();
                        assert_eq!((fu.p, fu.gap), (FIST_FUSE_P, (g, g)));
                    }
                    FistDefect::Dah(r) => {
                        assert!(f.fuse.is_none());
                        assert_eq!(f.dah_ratio, r);
                    }
                }
                if c.key == FistKey::Hand {
                    assert!(f.char_gap >= FIST_MIN_CHAR_GAP && f.jitter_gap > 0.0);
                } else {
                    assert!(f.jitter_gap == 0.0 && f.jitter_mark == 0.0 && f.char_gap == 3.0);
                }
            }
        }
    }

    #[test]
    fn boundaries_replay_the_fused_gaps_of_the_keying() {
        // machine cell: a fused gap is exactly `g` dits, an ordinary one exactly 3 dits
        let c = find("fuse1.5-machine-28wpm+10");
        let dit = 1.2 / 28.0;
        let (mut fused, mut plain) = (0, 0);
        for clip in 0..6 {
            let (s, _, l) = fist_clip(&c, clip);
            let b = boundaries(&s.primary.text, s.primary.fist.fuse.as_ref());
            assert_eq!(b.len(), l.chars.len());
            for (i, &kind) in b.iter().enumerate().skip(1) {
                let gap = (l.chars[i].t_start - l.chars[i - 1].t_end) / dit;
                match kind {
                    Boundary::Fused => {
                        fused += 1;
                        assert!((gap - 1.5).abs() < 1e-6, "{gap}");
                    }
                    Boundary::Plain => {
                        plain += 1;
                        assert!((gap - 3.0).abs() < 1e-6, "{gap}");
                    }
                    Boundary::WordStart => assert!((gap - 7.0).abs() < 1e-6, "{gap}"),
                }
            }
        }
        assert!(fused > 20 && plain > 20, "{fused} {plain}");
        // a cell without fuse has no fused boundary
        let n = fist_scenario(&find("none-hand-20wpm+0"), 0);
        let b = boundaries(&n.primary.text, n.primary.fist.fuse.as_ref());
        assert!(!b.contains(&Boundary::Fused) && b.contains(&Boundary::Plain));
    }

    #[test]
    fn short_dahs_are_keyed_and_clips_are_deterministic() {
        let c = find("dah2.0-machine-20wpm+10");
        let (s, a, l) = fist_clip(&c, 1);
        let dit = 1.2 / 20.0;
        // the first character of the text that ends in a dah: its length shows the ratio
        let first = &l.chars[0];
        let pat =
            cw_core::morse::pattern(cw_core::token::encode(&s.primary.text).unwrap()[0]).unwrap();
        let dits = pat.chars().filter(|&e| e == '.').count() as f64;
        let dahs = pat.chars().filter(|&e| e == '-').count() as f64;
        let expect = (dits + 2.0 * dahs + (dits + dahs - 1.0)) * dit;
        assert!((first.t_end - first.t_start - expect).abs() < 1e-6);
        let (b, _) = render(&fist_scenario(&c, 1));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(fist_scenario(&c, 1), fist_scenario(&c, 2));
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in fist_cells() {
            for clip in 0..FIST_CLIPS {
                assert!(seen.insert(fist_scenario(&c, clip).seed), "{}", c.name);
            }
        }
    }
}
