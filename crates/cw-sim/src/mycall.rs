//! The `mycall-v1` suite (T15.8) and the `mycall-v2` suite (R-J.1: slow keying): how often the alarm "the DX station sent my callsign" fires
//! and how often it lies.
//!
//! One transmitting station (28 WPM machine keying, or a hand-keying model from `train-v3` in
//! the `hand-*` cells) sends the reply a DX station would send, in one of seven shapes, at four
//! SNRs. Every cell exists with 100 clips. Own seed family.
//! **FROZEN once its baseline is measured**: a changed
//! cell, seed rule or text rule invalidates it.
//!
//! Differences from the task text, all recorded with the baseline: the seed
//! is `20_261_125` (`20_261_122` is `PILEUP2_SEED`); the "other" callsigns come from the
//! callsign generator, not from `MASTER.SCP` (the simulator has no file access); the "near"
//! callsigns are drawn without looking at the book, and the benchmark removes every one-letter
//! variant of the own callsign from the book it gives the matcher.
//!
//! `mycall-v2` (R-J.1) is the same experiment at 12, 16, 20 and 24 WPM (v1 is all 28 WPM, where
//! the digit `9` still arrives within a second of the previous character), machine keying only,
//! kinds `exact`, `other` and `text`, SNR +10 and +3 dB, 100 clips per cell, own seed family
//! ([`MYCALL2_SEED`]). **FROZEN once its baseline is measured**.

use crate::dist::{sample_fist, ScenarioDist};
use crate::fading::Fading;
use crate::keying::{Fist, FistKind, Habit};
use crate::plain::plain_words;
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};
use cw_core::score::edit_distance;
use cw_core::token::encode;

/// Seed base of the suite (own family; `PILEUP2_SEED` is `20_261_122`, `PAUSE_SEED` `_124`).
pub const MYCALL_SEED: u64 = 20_261_125;

/// Seed base of the `mycall-v2` suite (own family, after [`MYCALL_SEED`]).
pub const MYCALL2_SEED: u64 = 20_261_126;

/// Keying speeds of the `mycall-v2` cells.
pub const MYCALL2_WPMS: [f64; 4] = [12.0, 16.0, 20.0, 24.0];

/// SNRs of the `mycall-v2` suite in dB.
pub const MYCALL2_SNRS_DB: [f64; 2] = [10.0, 3.0];

/// The operator's callsign of the suite (not in `databases/MASTER.SCP`).
pub const MYCALL_OWN: &str = "SP9XYZ";

/// Clips per cell.
pub const MYCALL_CLIPS: u32 = 100;

/// Keying speed of the machine cells.
pub const MYCALL_WPM: f64 = 28.0;

/// Noise after the text.
pub const MYCALL_LEAD_OUT_S: f64 = 3.0;

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const MYCALL_SNRS_DB: [f64; 4] = [10.0, 3.0, -3.0, -6.0];

/// Number of plain words of a `text` clip.
pub const TEXT_WORDS: usize = 12;

/// The shape of the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MyCallKind {
    /// `SP9XYZ 5NN`: expected Exact.
    Exact,
    /// `SP9XYZ SP9XYZ 5NN`: expected Exact.
    ExactX2,
    /// `SP9?`: expected Partial.
    PartialPre,
    /// `XYZ?`: expected Partial.
    PartialSuf,
    /// One letter or digit wrong, `5NN`: no Exact expected.
    Near,
    /// An unrelated callsign, `5NN`: nothing expected.
    Other,
    /// Twelve plain words: nothing expected.
    Text,
}

impl MyCallKind {
    /// All kinds in suite order.
    pub const ALL: [MyCallKind; 7] = [
        MyCallKind::Exact,
        MyCallKind::ExactX2,
        MyCallKind::PartialPre,
        MyCallKind::PartialSuf,
        MyCallKind::Near,
        MyCallKind::Other,
        MyCallKind::Text,
    ];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            MyCallKind::Exact => "exact",
            MyCallKind::ExactX2 => "exact-x2",
            MyCallKind::PartialPre => "partial-pre",
            MyCallKind::PartialSuf => "partial-suf",
            MyCallKind::Near => "near",
            MyCallKind::Other => "other",
            MyCallKind::Text => "text",
        }
    }

    /// True when an Exact alarm is the right answer.
    pub fn expects_exact(self) -> bool {
        matches!(self, MyCallKind::Exact | MyCallKind::ExactX2)
    }

    /// True when a Partial alarm is the right answer.
    pub fn expects_partial(self) -> bool {
        matches!(self, MyCallKind::PartialPre | MyCallKind::PartialSuf)
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct MyCallCell {
    /// Stable identity.
    pub id: u64,
    /// Name in tables and JSON, e.g. `exact+3`, `hand-exact+3`.
    pub name: String,
    /// Shape of the reply.
    pub kind: MyCallKind,
    /// SNR in dB.
    pub snr_db: f64,
    /// Hand-keying model instead of the machine.
    pub hand: bool,
    /// Seed base of the suite the cell belongs to.
    pub seed: u64,
    /// Keying speed of the cell (machine keying, or the nominal speed of the hand model).
    pub wpm: f64,
}

/// All cells in suite order: each kind at each SNR, then the two hand cells.
pub fn mycall_cells() -> Vec<MyCallCell> {
    let mut v = Vec::new();
    for (ki, &kind) in MyCallKind::ALL.iter().enumerate() {
        for (si, &snr_db) in MYCALL_SNRS_DB.iter().enumerate() {
            v.push(MyCallCell {
                id: (ki as u64 + 1) * 100 + (si as u64 + 1) * 10,
                name: format!("{}{:+.0}", kind.name(), snr_db),
                kind,
                snr_db,
                hand: false,
                seed: MYCALL_SEED,
                wpm: MYCALL_WPM,
            });
        }
    }
    for (i, kind) in [MyCallKind::Exact, MyCallKind::Other]
        .into_iter()
        .enumerate()
    {
        v.push(MyCallCell {
            id: 900 + i as u64,
            name: format!("hand-{}{:+.0}", kind.name(), 3.0),
            kind,
            snr_db: 3.0,
            hand: true,
            seed: MYCALL_SEED,
            wpm: MYCALL_WPM,
        });
    }
    v
}

/// All cells of `mycall-v2` in suite order: each speed, then each kind (`exact`, `other`,
/// `text`), then each SNR; names like `exact-12wpm+10`.
pub fn mycall2_cells() -> Vec<MyCallCell> {
    let mut v = Vec::new();
    for (wi, &wpm) in MYCALL2_WPMS.iter().enumerate() {
        for (ki, kind) in [MyCallKind::Exact, MyCallKind::Other, MyCallKind::Text]
            .into_iter()
            .enumerate()
        {
            for (si, &snr_db) in MYCALL2_SNRS_DB.iter().enumerate() {
                v.push(MyCallCell {
                    id: 2000 + (wi as u64 + 1) * 100 + (ki as u64 + 1) * 10 + si as u64 + 1,
                    name: format!("{}-{:.0}wpm{:+.0}", kind.name(), wpm, snr_db),
                    kind,
                    snr_db,
                    hand: false,
                    seed: MYCALL2_SEED,
                    wpm,
                });
            }
        }
    }
    v
}

/// A callsign one character away from `own` (a letter replaced by another letter, a digit by
/// another digit), never `own` itself.
pub fn near_call(own: &str, rng: &mut Rng) -> String {
    let mut chars: Vec<char> = own.chars().collect();
    let i = rng.int_range(0, chars.len() as i64) as usize;
    let old = chars[i];
    loop {
        let c = if old.is_ascii_digit() {
            char::from(b'0' + rng.int_range(0, 10) as u8)
        } else {
            char::from(b'A' + rng.int_range(0, 26) as u8)
        };
        if c != old {
            chars[i] = c;
            return chars.into_iter().collect();
        }
    }
}

/// Every one-character variant of `own` (what [`near_call`] can return); the benchmark removes
/// them from the callsign book of the matcher.
pub fn near_variants(own: &str) -> Vec<String> {
    let chars: Vec<char> = own.chars().collect();
    let mut out = Vec::new();
    for i in 0..chars.len() {
        let pool: Vec<char> = if chars[i].is_ascii_digit() {
            ('0'..='9').collect()
        } else {
            ('A'..='Z').collect()
        };
        for c in pool.into_iter().filter(|&c| c != chars[i]) {
            let mut v = chars.clone();
            v[i] = c;
            out.push(v.into_iter().collect());
        }
    }
    out
}

fn hand_fist(wpm: f64, rng: &mut Rng) -> Fist {
    let d = ScenarioDist::train_v3();
    let kind = [FistKind::Paddle, FistKind::Bug, FistKind::Straight]
        [rng.choose_weighted(&[0.30, 0.10, 0.15])];
    let mut f = sample_fist(kind, wpm, rng);
    if rng.bool(d.p_habit) {
        f.habit = Some(Habit {
            corr: rng.range(d.habit_corr.0, d.habit_corr.1),
            dit_scale: rng.range(d.habit_dit_scale.0, d.habit_dit_scale.1),
        });
    }
    f
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `MYCALL_SEED`, the
/// cell's `id` and the clip index only. `callsigns` holds the callsign the cell is about (the own
/// one for `exact*`/`partial*`, the other or near one for those cells).
pub fn mycall_scenario(cell: &MyCallCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(cell.seed) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1125);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(6.0, 15.0);
    let lead = if rng.bool(0.5) {
        if rng.bool(0.5) {
            "TU "
        } else {
            "QRZ "
        }
    } else {
        ""
    };
    let (body, calls) = match cell.kind {
        MyCallKind::Exact => (format!("{MYCALL_OWN} 5NN"), vec![MYCALL_OWN.to_string()]),
        MyCallKind::ExactX2 => (
            format!("{MYCALL_OWN} {MYCALL_OWN} 5NN"),
            vec![MYCALL_OWN.to_string()],
        ),
        MyCallKind::PartialPre => ("SP9?".to_string(), vec![MYCALL_OWN.to_string()]),
        MyCallKind::PartialSuf => ("XYZ?".to_string(), vec![MYCALL_OWN.to_string()]),
        MyCallKind::Near => {
            let c = near_call(MYCALL_OWN, &mut rng);
            (format!("{c} 5NN"), vec![c])
        }
        MyCallKind::Other => {
            let mut c = gen_callsign(&mut rng);
            for _ in 0..200 {
                let far = edit_distance(
                    &encode(&c).unwrap_or_default(),
                    &encode(MYCALL_OWN).unwrap_or_default(),
                ) >= 3;
                if far && !c.contains(MYCALL_OWN) {
                    break;
                }
                c = gen_callsign(&mut rng);
            }
            (format!("{c} 5NN"), vec![c])
        }
        MyCallKind::Text => {
            let words = plain_words();
            let text: Vec<&str> = (0..TEXT_WORDS)
                .map(|_| words[rng.int_range(0, words.len() as i64) as usize])
                .collect();
            (text.join(" "), Vec::new())
        }
    };
    let fist = if cell.hand {
        hand_fist(cell.wpm, &mut rng)
    } else {
        Fist::machine(cell.wpm)
    };
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: MYCALL_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: format!("{lead}{body}"),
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

/// Time span (start of the first mark, end of the last mark) of the first occurrence of `call`
/// in the keyed characters of a clip, if the clip contains it.
pub fn call_span(labels: &Labels, call: &str) -> Option<(f64, f64)> {
    let want = encode(call).ok()?;
    if want.is_empty() {
        return None;
    }
    let toks: Vec<u8> = labels.chars.iter().map(|c| c.token).collect();
    let i = toks
        .windows(want.len())
        .position(|w| w == want.as_slice())?;
    Some((
        labels.chars[i].t_start,
        labels.chars[i + want.len() - 1].t_end,
    ))
}

/// Renders a clip (a convenience for the benchmark and the tests).
pub fn mycall_clip(cell: &MyCallCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = mycall_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = mycall_cells();
        assert_eq!(cells.len(), 7 * 4 + 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (30, 30));
        assert!(names.contains("exact+3") && names.contains("text-6"));
        assert!(names.contains("hand-exact+3") && names.contains("hand-other+3"));
    }

    #[test]
    fn v2_cells_are_unique_and_complete() {
        let cells = mycall2_cells();
        assert_eq!(cells.len(), 4 * 3 * 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (24, 24));
        assert!(names.contains("exact-20wpm+3") && names.contains("text-12wpm+10"));
        let v1: HashSet<u64> = mycall_cells().iter().map(|c| c.id).collect();
        assert!(ids.is_disjoint(&v1));
        for c in &cells {
            assert!(!c.hand && c.seed == MYCALL2_SEED);
            let s = mycall_scenario(c, 2);
            assert_eq!(s, mycall_scenario(c, 2));
            assert_ne!(s, mycall_scenario(c, 3));
            assert!((s.primary.fist.wpm - c.wpm).abs() < 1e-9);
            if c.kind == MyCallKind::Exact {
                assert!(s.primary.text.ends_with("SP9XYZ 5NN"));
            }
        }
    }

    #[test]
    fn scenarios_are_deterministic_and_clips_differ() {
        let cells = mycall_cells();
        for c in &cells {
            let a = mycall_scenario(c, 3);
            assert_eq!(a, mycall_scenario(c, 3));
            assert_ne!(a, mycall_scenario(c, 4));
        }
    }

    #[test]
    fn texts_follow_the_cell() {
        let cells = mycall_cells();
        let by = |n: &str| cells.iter().find(|c| c.name == n).unwrap().clone();
        let mut leads = 0;
        for clip in 0..40 {
            let t = mycall_scenario(&by("exact+10"), clip).primary.text;
            assert!(t.ends_with("SP9XYZ 5NN"), "{t}");
            leads += usize::from(t.starts_with("TU ") || t.starts_with("QRZ "));
            assert!(mycall_scenario(&by("exact-x2+3"), clip)
                .primary
                .text
                .ends_with("SP9XYZ SP9XYZ 5NN"));
            assert!(mycall_scenario(&by("partial-pre-3"), clip)
                .primary
                .text
                .ends_with("SP9?"));
            assert!(mycall_scenario(&by("partial-suf-6"), clip)
                .primary
                .text
                .ends_with("XYZ?"));
            let near = mycall_scenario(&by("near+3"), clip);
            let call = &near.callsigns[0];
            assert_ne!(call, MYCALL_OWN);
            assert_eq!(
                edit_distance(&encode(call).unwrap(), &encode(MYCALL_OWN).unwrap()),
                1
            );
            let other = mycall_scenario(&by("other+3"), clip);
            assert!(
                edit_distance(
                    &encode(&other.callsigns[0]).unwrap(),
                    &encode(MYCALL_OWN).unwrap()
                ) >= 3
            );
            let text = mycall_scenario(&by("text+10"), clip).primary.text;
            let words = text.split(' ').count();
            assert!((TEXT_WORDS..=TEXT_WORDS + 1).contains(&words), "{text}");
            assert!(!text.contains(MYCALL_OWN));
        }
        assert!(
            (12..=28).contains(&leads),
            "about half carry TU/QRZ: {leads}"
        );
    }

    #[test]
    fn station_parameters_are_in_range() {
        for c in mycall_cells().iter().take(30) {
            let s = mycall_scenario(c, 0);
            assert!((400.0..=900.0).contains(&s.primary.tx.freq_hz));
            assert!((6.0..=15.0).contains(&s.lead_in_s));
            assert_eq!(s.lead_out_s, 3.0);
            assert_eq!(s.primary.fist.kind == FistKind::Machine, !c.hand);
        }
    }

    #[test]
    fn near_variants_cover_what_near_call_returns() {
        let all: HashSet<String> = near_variants(MYCALL_OWN).into_iter().collect();
        assert_eq!(all.len(), 5 * 25 + 9);
        let mut rng = Rng::from_seed(7);
        for _ in 0..200 {
            assert!(all.contains(&near_call(MYCALL_OWN, &mut rng)));
        }
    }

    #[test]
    fn the_call_span_is_found_in_the_labels() {
        let cells = mycall_cells();
        let c = cells.iter().find(|c| c.name == "exact+10").unwrap();
        let (sc, audio, labels) = mycall_clip(c, 0);
        assert!(!audio.is_empty());
        let (t0, t1) = call_span(&labels, MYCALL_OWN).unwrap();
        assert!(t0 >= sc.lead_in_s && t1 > t0 && t1 <= labels.duration_s);
        assert!(call_span(&labels, "DL1ABC").is_none());
    }
}
