//! The `stress-v1` suite (T11.1): probes of signal classes that `synthetic-v1` does not cover.
//!
//! Speeds 8-50 WPM (plus informational 5, 7 and 60), Farnsworth spacing, a short word gap,
//! detuning, plain text and random groups at low SNR, a two-station QRM condition in fixed and
//! automatic tuning, and 5-minute streams. `synthetic-v1` is untouched; this suite has its own
//! seed family. **FROZEN once its baseline is measured**: a changed cell, seed rule, text rule or
//! word list invalidates the baseline.

use crate::fading::Fading;
use crate::keying::Fist;
use crate::plain::gen_plain_text;
pub use crate::plain::plain_words;
use crate::rx::RxParams;
use crate::scenario::{QrmStation, Scenario, Station};
pub use crate::textgen::keyed_duration_s;
use crate::textgen::{gen_message_weighted, gen_text_for_duration, Message};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are 20_261_115, _117, _119, _123).
pub const STRESS_SEED: u64 = 20_261_120;

/// Number of clips per cell required for a result to be reported (SPEC §11 interval).
pub const STRESS_CLIPS: u32 = 50;

/// Group of cells; the `--conds` filter of `cw-cli bench --suite stress-v1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StressGroup {
    /// Keying speed.
    Speed,
    /// Farnsworth and short word gaps.
    Gap,
    /// Detuning of the decoder channel.
    Detune,
    /// Text kind at low SNR.
    Text,
    /// Two interfering stations.
    Qrm,
    /// Five-minute streams.
    Stream,
}

impl StressGroup {
    /// Name used on the command line and in the JSON.
    pub fn name(self) -> &'static str {
        match self {
            StressGroup::Speed => "speed",
            StressGroup::Gap => "gap",
            StressGroup::Detune => "detune",
            StressGroup::Text => "text",
            StressGroup::Qrm => "qrm",
            StressGroup::Stream => "stream",
        }
    }

    /// All groups in suite order.
    pub const ALL: [StressGroup; 6] = [
        StressGroup::Speed,
        StressGroup::Gap,
        StressGroup::Detune,
        StressGroup::Text,
        StressGroup::Qrm,
        StressGroup::Stream,
    ];
}

/// How the decoder is tuned for a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StressTune {
    /// `Mode::Fixed` at the transmitted frequency plus the cell's tune error.
    Fixed,
    /// `Mode::Single` with the transmitted frequency as the target.
    Auto,
}

/// Kind of text of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StressText {
    /// Contest traffic (the mixture of `synthetic-v1`).
    Contest,
    /// Random groups of letters and digits.
    Groups,
    /// Random plain English words from `plain_words.txt`.
    Plain,
}

/// One cell of the suite.
#[derive(Clone, Debug)]
pub struct StressCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Seed identity of the clips: equal to `id`, except for paired cells that share clips.
    pub seed_id: u64,
    /// Name in tables and JSON.
    pub name: &'static str,
    /// Group.
    pub group: StressGroup,
    /// Nominal speed in WPM.
    pub wpm: f64,
    /// SNR in a 2500 Hz band (SPEC §5).
    pub snr_db: f64,
    /// Gap between characters in dits (nominal 3).
    pub char_gap: f64,
    /// Gap between words in dits (nominal 7).
    pub word_gap: f64,
    /// Decoder tuning error in Hz (0 except in the detune group).
    pub tune_err_hz: f64,
    /// Text kind.
    pub text: StressText,
    /// Target keying time of the primary text in seconds (min, max).
    pub dur_s: (f64, f64),
    /// Two interfering stations as in the `qrm` condition of `synthetic-v1`.
    pub qrm: bool,
    /// Decoder tuning mode.
    pub tune: StressTune,
    /// `false` for informational cells outside the 8-50 WPM product range.
    pub gate: bool,
}

const CONTEST_WEIGHTS: [f64; 8] = [3.0, 3.0, 3.0, 1.5, 1.0, 0.0, 0.0, 1.0];
const GROUP_WEIGHTS: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

#[allow(clippy::too_many_arguments)]
const fn cell(
    id: u64,
    name: &'static str,
    group: StressGroup,
    wpm: f64,
    snr_db: f64,
    dur_s: (f64, f64),
    gate: bool,
) -> StressCell {
    StressCell {
        id,
        seed_id: id,
        name,
        group,
        wpm,
        snr_db,
        char_gap: 3.0,
        word_gap: 7.0,
        tune_err_hz: 0.0,
        text: StressText::Contest,
        dur_s,
        qrm: false,
        tune: StressTune::Fixed,
        gate,
    }
}

/// All cells of the suite, in suite order.
pub fn stress_cells() -> Vec<StressCell> {
    use StressGroup::*;
    let mut v = Vec::new();
    // speed: 8-50 WPM gated, 5, 7 and 60 informational; slow clips are longer
    for (id, name, wpm, gate) in [
        (1, "speed-5", 5.0, false),
        (2, "speed-7", 7.0, false),
        (3, "speed-8", 8.0, true),
        (4, "speed-9", 9.0, true),
        (5, "speed-10", 10.0, true),
        (6, "speed-12", 12.0, true),
        (7, "speed-20", 20.0, true),
        (8, "speed-36", 36.0, true),
        (9, "speed-45", 45.0, true),
        (10, "speed-50", 50.0, true),
        (11, "speed-60", 60.0, false),
    ] {
        let dur = if wpm <= 10.0 {
            (40.0, 60.0)
        } else {
            (20.0, 30.0)
        };
        v.push(cell(id, name, Speed, wpm, 10.0, dur, gate));
    }
    // gap: Farnsworth (character gap 9 and 15 dits, word gap 7/3 of it) and a short word gap
    let mut c = cell(20, "farn-9", Gap, 20.0, 10.0, (40.0, 60.0), true);
    c.char_gap = 9.0;
    c.word_gap = 21.0;
    v.push(c);
    let mut c = cell(21, "farn-15", Gap, 20.0, 10.0, (40.0, 60.0), true);
    c.char_gap = 15.0;
    c.word_gap = 35.0;
    v.push(c);
    let mut c = cell(22, "wordgap-4", Gap, 28.0, 10.0, (40.0, 60.0), true);
    c.word_gap = 4.0;
    v.push(c);
    // detune: the decoder channel is off by a known error
    for (id, name, err) in [
        (30, "detune-0", 0.0),
        (31, "detune+10", 10.0),
        (32, "detune-10", -10.0),
        (33, "detune+20", 20.0),
        (34, "detune-20", -20.0),
        (35, "detune+25", 25.0),
        (36, "detune-25", -25.0),
    ] {
        let mut c = cell(id, name, Detune, 28.0, 3.0, (20.0, 30.0), true);
        c.tune_err_hz = err;
        v.push(c);
    }
    // text kinds at low SNR
    for (id, name, text) in [
        (40, "text-contest", StressText::Contest),
        (41, "text-groups", StressText::Groups),
        (42, "text-plain", StressText::Plain),
    ] {
        let mut c = cell(id, name, Text, 28.0, -8.0, (20.0, 30.0), true);
        c.text = text;
        v.push(c);
    }
    // qrm: the same clips in fixed and automatic tuning (paired cells share `seed_id`)
    for (id, seed_id, name, snr, tune) in [
        (50, 50, "qrm+3-fixed", 3.0, StressTune::Fixed),
        (51, 50, "qrm+3-auto", 3.0, StressTune::Auto),
        (52, 52, "qrm+10-fixed", 10.0, StressTune::Fixed),
        (53, 52, "qrm+10-auto", 10.0, StressTune::Auto),
    ] {
        let mut c = cell(id, name, Qrm, 28.0, snr, (20.0, 30.0), true);
        c.seed_id = seed_id;
        c.qrm = true;
        c.tune = tune;
        v.push(c);
    }
    // five-minute streams
    for (id, name, text) in [
        (60, "stream-contest", StressText::Contest),
        (61, "stream-groups", StressText::Groups),
    ] {
        let mut c = cell(id, name, Stream, 28.0, 10.0, (295.0, 305.0), true);
        c.text = text;
        v.push(c);
    }
    v
}

/// Text for a cell: grows until the keying time reaches `min_s` and never exceeds `max_s` (the
/// first message may). Contest and group text are made of the messages of `textgen`; plain text
/// of uniformly drawn words.
fn build_text(c: &StressCell, rng: &mut Rng) -> Message {
    let dur = |t: &str| keyed_duration_s(t, c.wpm, c.char_gap, c.word_gap);
    let (min_s, max_s) = c.dur_s;
    if c.text == StressText::Plain {
        return gen_plain_text(&dur, min_s, max_s, rng);
    }
    let weights = if c.text == StressText::Groups {
        &GROUP_WEIGHTS
    } else {
        &CONTEST_WEIGHTS
    };
    let mut msg = gen_message_weighted(weights, rng);
    while dur(&msg.text) < min_s {
        let mut extended = false;
        for _ in 0..20 {
            let next = gen_message_weighted(weights, rng);
            let text = format!("{} {}", msg.text, next.text);
            if dur(&text) <= max_s {
                msg.text = text;
                for cs in next.callsigns {
                    if !msg.callsigns.contains(&cs) {
                        msg.callsigns.push(cs);
                    }
                }
                extended = true;
                break;
            }
        }
        if !extended {
            break;
        }
    }
    msg
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed is derived from `STRESS_SEED`, the
/// cell's `seed_id` and the clip index only.
pub fn stress_scenario(cell: &StressCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(STRESS_SEED) ^ cell.seed_id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(911);
    let freq = rng.range(450.0, 800.0);
    let msg = build_text(cell, &mut rng);
    let (lead_in_s, lead_out_s) = (1.5, 1.0);
    let mut fist = Fist::machine(cell.wpm);
    fist.char_gap = cell.char_gap;
    fist.word_gap = cell.word_gap;
    let mut qrm = Vec::new();
    if cell.qrm {
        let total_s = lead_in_s
            + keyed_duration_s(&msg.text, cell.wpm, cell.char_gap, cell.word_gap)
            + lead_out_s;
        for _ in 0..2 {
            let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
            let off = sign * rng.range(60.0, 150.0);
            let rel_db = rng.range(0.0, 10.0);
            let w = rng.range(18.0, 35.0);
            let text =
                gen_text_for_duration(&CONTEST_WEIGHTS, w, total_s + 5.0, total_s + 10.0, &mut rng)
                    .text;
            qrm.push(QrmStation {
                station: Station {
                    text,
                    fist: Fist::machine(w),
                    tx: TxParams::clean(freq + off),
                    fading: Fading::None,
                },
                rel_db,
                start_s: -2.0,
            });
        }
    }
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s,
        min_content_s: 0.0,
        primary: Station {
            text: msg.text,
            fist,
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: msg.callsigns,
        snr_db: cell.snr_db,
        qrm,
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: cell.tune_err_hz,
        noise: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{seeded_scenario, BenchCond, BENCH_SEED, OOV_SEED, VAL_SEED};
    use crate::render::render;
    use std::collections::HashSet;

    fn by_name(name: &str) -> StressCell {
        stress_cells()
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no cell {name}"))
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = stress_cells();
        assert_eq!(cells.len(), 30);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name).collect();
        assert_eq!((ids.len(), names.len()), (30, 30));
        for g in StressGroup::ALL {
            assert!(cells.iter().any(|c| c.group == g), "{g:?}");
        }
        assert_eq!(cells.iter().filter(|c| !c.gate).count(), 3);
        for c in &cells {
            assert!(
                (c.wpm >= 8.0 && c.wpm <= 50.0) || !c.gate,
                "{} gated outside 8-50 WPM",
                c.name
            );
        }
    }

    #[test]
    fn plain_words_are_the_frozen_list() {
        let w = plain_words();
        assert_eq!(w.len(), 474);
        let unique: HashSet<&&str> = w.iter().collect();
        assert_eq!(unique.len(), 474);
        assert!(w
            .iter()
            .all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_uppercase())));
        assert_eq!((w[0], w[w.len() - 1]), ("AN", "PRESIDENT"));
    }

    #[test]
    fn keyed_duration_matches_nominal_timing() {
        // "E" = one dit: 1 dit * 1.2 / wpm
        assert!((keyed_duration_s("E", 12.0, 3.0, 7.0) - 0.1).abs() < 1e-12);
        // "E E": dit + word gap + dit
        assert!((keyed_duration_s("E E", 12.0, 3.0, 7.0) - 0.9).abs() < 1e-12);
        // "EE": dit + char gap + dit
        assert!((keyed_duration_s("EE", 12.0, 3.0, 7.0) - 0.5).abs() < 1e-12);
        assert!((keyed_duration_s("EE", 12.0, 9.0, 21.0) - 1.1).abs() < 1e-12);
        // agrees with the textgen estimate for nominal gaps
        let t = "CQ TEST SP9ABC";
        let a = keyed_duration_s(t, 25.0, 3.0, 7.0);
        let b = crate::textgen::nominal_duration_s(t, 25.0);
        assert!((a - b).abs() < 1e-12);
    }

    #[test]
    fn scenarios_are_deterministic_and_valid() {
        for c in stress_cells() {
            if c.group == StressGroup::Stream {
                continue; // covered by `stream_has_the_target_length`
            }
            let a = stress_scenario(&c, 3);
            let b = stress_scenario(&c, 3);
            assert_eq!(a, b, "{}", c.name);
            assert!(a.validate().is_ok(), "{}", c.name);
            assert_ne!(a, stress_scenario(&c, 4), "{}", c.name);
        }
    }

    #[test]
    fn render_is_bit_for_bit_deterministic() {
        for name in ["speed-36", "detune+25", "text-plain", "qrm+3-auto"] {
            let c = by_name(name);
            let (x, lx) = render(&stress_scenario(&c, 1));
            let (y, ly) = render(&stress_scenario(&c, 1));
            assert_eq!(lx.text, ly.text);
            assert_eq!(x.len(), y.len(), "{name}");
            assert!(
                x.iter().zip(&y).all(|(p, q)| p.to_bits() == q.to_bits()),
                "{name}"
            );
        }
    }

    #[test]
    fn cell_parameters_follow_the_definition() {
        let f9 = stress_scenario(&by_name("farn-9"), 0);
        assert_eq!(
            (f9.primary.fist.char_gap, f9.primary.fist.word_gap),
            (9.0, 21.0)
        );
        let f15 = stress_scenario(&by_name("farn-15"), 0);
        assert_eq!(
            (f15.primary.fist.char_gap, f15.primary.fist.word_gap),
            (15.0, 35.0)
        );
        let w4 = stress_scenario(&by_name("wordgap-4"), 0);
        assert_eq!(
            (w4.primary.fist.char_gap, w4.primary.fist.word_gap),
            (3.0, 4.0)
        );
        for (name, err) in [("detune+25", 25.0), ("detune-20", -20.0), ("detune-0", 0.0)] {
            let s = stress_scenario(&by_name(name), 5);
            assert_eq!(s.tune_err_hz, err, "{name}");
            assert_eq!(s.snr_db, 3.0);
        }
        assert_eq!(stress_scenario(&by_name("text-groups"), 0).snr_db, -8.0);
        for name in ["qrm+3-fixed", "qrm+10-auto"] {
            assert_eq!(stress_scenario(&by_name(name), 2).qrm.len(), 2, "{name}");
        }
        assert!(stress_scenario(&by_name("speed-36"), 2).qrm.is_empty());
    }

    #[test]
    fn paired_qrm_cells_share_their_clips() {
        let a = stress_scenario(&by_name("qrm+3-fixed"), 7);
        let b = stress_scenario(&by_name("qrm+3-auto"), 7);
        assert_eq!(a, b);
        let c = stress_scenario(&by_name("qrm+10-fixed"), 7);
        assert_ne!(a, c);
    }

    #[test]
    fn text_kinds_have_their_content() {
        let words: HashSet<&str> = plain_words().into_iter().collect();
        for clip in 0..5 {
            let s = stress_scenario(&by_name("text-plain"), clip);
            assert!(!s.primary.text.is_empty());
            assert!(s.callsigns.is_empty());
            assert!(s.primary.text.split(' ').all(|w| words.contains(w)));
        }
        // contest text carries callsigns for the score
        let n: usize = (0..5)
            .map(|k| stress_scenario(&by_name("text-contest"), k).callsigns.len())
            .sum();
        assert!(n > 0);
    }

    #[test]
    fn clips_have_the_target_length() {
        for name in ["speed-8", "speed-50", "farn-15", "wordgap-4", "text-plain"] {
            let c = by_name(name);
            for clip in 0..10 {
                let s = stress_scenario(&c, clip);
                let d = keyed_duration_s(&s.primary.text, c.wpm, c.char_gap, c.word_gap);
                assert!(
                    d >= c.dur_s.0 - 1e-9 && d <= c.dur_s.1 + 3.0,
                    "{name} clip {clip}: {d}"
                );
            }
        }
    }

    #[test]
    fn stream_has_the_target_length() {
        for name in ["stream-contest", "stream-groups"] {
            let c = by_name(name);
            let s = stress_scenario(&c, 0);
            let d = keyed_duration_s(&s.primary.text, c.wpm, c.char_gap, c.word_gap);
            assert!((290.0..=310.0).contains(&d), "{name}: {d}");
        }
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in stress_cells() {
            if c.seed_id != c.id {
                continue; // paired cells share clips on purpose
            }
            for clip in 0..STRESS_CLIPS {
                assert!(seen.insert(stress_scenario(&c, clip).seed), "{}", c.name);
            }
        }
        for base in [BENCH_SEED, OOV_SEED, VAL_SEED] {
            for clip in 0..STRESS_CLIPS {
                let s = seeded_scenario(base, BenchCond::Awgn, 4, 1, clip).seed;
                assert!(!seen.contains(&s));
            }
        }
    }
}
