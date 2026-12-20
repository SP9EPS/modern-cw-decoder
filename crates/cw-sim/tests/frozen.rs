#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Freeze test of the `synthetic-v1` benchmark suite (T11.1, step 0).
//!
//! The digest covers the JSON of every scenario of the suite (all conditions, SNRs, speeds, clips
//! 0 and 1) and the audio bits of six corner clips. Any change to the generator, the scenario
//! format or the renderer that alters `synthetic-v1` changes it. Do not update the constants to
//! make a test pass: a changed digest means the frozen suite changed (CLAUDE.md, SPEC §11).

use cw_core::rng::mix;
use cw_sim::bench::{bench_scenario, BENCH_CONDS, BENCH_SNRS, BENCH_WPMS};
use cw_sim::callrep::{callrep_cells, callrep_scenario, generated_book};
use cw_sim::clean::{clean_cells, clean_scenario};
use cw_sim::dist::{sample_scenario, ScenarioDist};
use cw_sim::fist::{fist_cells, fist_scenario};
use cw_sim::gap::{gap_cells, gap_scenario};
use cw_sim::glue::{glue_cells, glue_scenario};
use cw_sim::leak::{leak_cells, leak_scenario};
use cw_sim::mycall::{mycall2_cells, mycall_cells, mycall_scenario};
use cw_sim::pause::{pause_cells, pause_scenario};
use cw_sim::pileup::{pileup2_cells, pileup_cells, pileup_scenario};
use cw_sim::qrn::{qrn_cells, qrn_clip, qrn_scene};
use cw_sim::ragchew_open::{open_scenario_v1, OPEN_WPMS};
use cw_sim::render::render;
use cw_sim::rtty::render as rtty_render;
use cw_sim::rtty_sets::{rtty_book, rtty_cells, rtty_clip, RttySet};
use cw_sim::stress::{stress_cells, stress_scenario};
use cw_sim::tokens::{tokens_cells, tokens_scenario};

/// Folds bytes into a running digest with the project's `mix` function (not cryptographic).
fn fold(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = mix(h ^ u64::from(b));
    }
    h
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// Digest of the scenario JSON of the whole grid, clips 0 and 1.
fn scenario_digest() -> u64 {
    let mut h = 0u64;
    for cond in BENCH_CONDS {
        for snr in 0..BENCH_SNRS.len() {
            for wpm in 0..BENCH_WPMS.len() {
                for clip in 0..2u32 {
                    let s = bench_scenario(cond, snr, wpm, clip);
                    h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
                }
            }
        }
    }
    h
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// Digest of the audio bits of the corner clips (first and last condition, SNR and speed).
fn audio_digest() -> u64 {
    let mut h = 0u64;
    let last_c = BENCH_CONDS.len() - 1;
    for (c, snr, wpm) in [
        (0, 0, 0),
        (0, BENCH_SNRS.len() - 1, BENCH_WPMS.len() - 1),
        (3, 4, 2),
        (last_c, 0, 0),
        (last_c, BENCH_SNRS.len() - 1, BENCH_WPMS.len() - 1),
        (2, 4, 1),
    ] {
        let (audio, _) = render(&bench_scenario(BENCH_CONDS[c], snr, wpm, 0));
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of every `stress-v1` cell, clips 0 and 1 (paired cells included).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn stress_digest() -> u64 {
    let mut h = 0u64;
    for c in stress_cells() {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = stress_scenario(&c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of every `pileup-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of the first `onset` and the first `crowd` pair.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn pileup_digest() -> u64 {
    let mut h = 0u64;
    let cells = pileup_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = pileup_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    for name in ["onset-r1+10-fixed", "crowd-r2+3-fixed"] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (audio, _) = render(&pileup_scenario(c, 0));
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of every `pause-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of the first pair.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn pause_digest() -> u64 {
    let mut h = 0u64;
    let cells = pause_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = pause_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let (audio, _) = render(&pause_scenario(&cells[0], 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

/// Digest of the scenario JSON of every `pileup-v2` cell, clips 0 and 1, and the audio bits of
/// clip 0 of the first `rep` and the first `crowd` pair.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn pileup2_digest() -> u64 {
    let mut h = 0u64;
    let cells = pileup2_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = pileup_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    for name in ["rep-r2-9-fixed", "crowd-r3-3-fixed"] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (audio, _) = render(&pileup_scenario(c, 0));
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of the old training presets: seeds 0..100 of each.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_presets_digest() -> u64 {
    let mut h = 0u64;
    for name in ["train-v1", "train-v2", "train-easy"] {
        let d = ScenarioDist::preset(name).unwrap();
        h = fold(h, name.as_bytes());
        for seed in 0..100u64 {
            let s = sample_scenario(&d, seed);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of the training presets `train-v3` … `train-v5`: seeds 0..100 of
/// each (T21.3 froze them before `train-v6` was added).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v3_to_v5_digest() -> u64 {
    let mut h = 0u64;
    for name in ["train-v3", "train-v4", "train-v5"] {
        let d = ScenarioDist::preset(name).unwrap();
        h = fold(h, name.as_bytes());
        for seed in 0..100u64 {
            let s = sample_scenario(&d, seed);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    h
}

/// Digest of the scenario JSON of `train-v6` (T21.3): seeds 0..100 and 7000..7100 (the second
/// range is the one `textstat` measures). Frozen at its creation; a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v6_digest() -> u64 {
    let d = ScenarioDist::preset("train-v6").unwrap();
    let mut h = fold(0, b"train-v6");
    for seed in (0..100u64).chain(7000..7100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

// Linux only: scenario parameters and audio come from `ln`, `cos`, `exp` of the platform's libm,
// which may differ in the last bit between platforms (see QUESTIONS, the `call_acc` gate entry: MSVC vs glibc). The
// cross-platform freeze of the suite stays in `bench.rs::suite_is_frozen`.
#[cfg(target_os = "linux")]
const SCENARIO_DIGEST: u64 = 6_090_524_872_237_341_678;
#[cfg(target_os = "linux")]
const AUDIO_DIGEST: u64 = 3_397_003_102_976_414_228;

#[cfg(target_os = "linux")]
#[test]
fn synthetic_v1_scenarios_unchanged() {
    assert_eq!(scenario_digest(), SCENARIO_DIGEST);
}

#[cfg(target_os = "linux")]
#[test]
fn synthetic_v1_audio_unchanged() {
    assert_eq!(audio_digest(), AUDIO_DIGEST);
}

#[cfg(target_os = "linux")]
const STRESS_DIGEST: u64 = 3_640_063_725_475_590_403;

#[cfg(target_os = "linux")]
#[test]
fn stress_v1_scenarios_unchanged() {
    assert_eq!(stress_digest(), STRESS_DIGEST);
}

#[cfg(target_os = "linux")]
const PILEUP_DIGEST: u64 = 15_704_943_372_447_386_824;

#[cfg(target_os = "linux")]
#[test]
fn pileup_v1_scenarios_unchanged() {
    assert_eq!(pileup_digest(), PILEUP_DIGEST);
}

#[cfg(target_os = "linux")]
const PILEUP2_DIGEST: u64 = 13_603_144_886_637_259_644;

#[cfg(target_os = "linux")]
#[test]
fn pileup_v2_scenarios_unchanged() {
    assert_eq!(pileup2_digest(), PILEUP2_DIGEST);
}

#[cfg(target_os = "linux")]
const TRAIN_PRESETS_DIGEST: u64 = 5_206_185_455_567_134_343;

#[cfg(target_os = "linux")]
#[test]
fn old_training_presets_unchanged() {
    assert_eq!(train_presets_digest(), TRAIN_PRESETS_DIGEST);
}

#[cfg(target_os = "linux")]
const PAUSE_DIGEST: u64 = 6_512_492_924_923_879_942;

#[cfg(target_os = "linux")]
#[test]
fn pause_v1_scenarios_unchanged() {
    assert_eq!(pause_digest(), PAUSE_DIGEST);
}

/// Digest of the scenario JSON of every `mycall-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of the first machine cell and of `hand-exact+3`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn mycall_digest() -> u64 {
    let mut h = 0u64;
    let cells = mycall_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = mycall_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    for name in ["exact+10", "hand-exact+3"] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (audio, _) = render(&mycall_scenario(c, 0));
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

#[cfg(target_os = "linux")]
const MYCALL_DIGEST: u64 = 1_037_029_599_011_672;

#[cfg(target_os = "linux")]
#[test]
fn mycall_v1_scenarios_unchanged() {
    assert_eq!(mycall_digest(), MYCALL_DIGEST);
}

/// Digest of the scenario JSON of every `mycall-v2` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `exact-20wpm+3`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn mycall2_digest() -> u64 {
    let mut h = 0u64;
    let cells = mycall2_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = mycall_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells.iter().find(|c| c.name == "exact-20wpm+3").unwrap();
    let (audio, _) = render(&mycall_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const MYCALL2_DIGEST: u64 = 12_944_408_862_070_106_473;

#[cfg(target_os = "linux")]
#[test]
fn mycall_v2_scenarios_unchanged() {
    assert_eq!(mycall2_digest(), MYCALL2_DIGEST);
}

/// Digest of the scenario JSON of every `glue-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `up-d-call-24wpm+6`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn glue_digest() -> u64 {
    let mut h = 0u64;
    let cells = glue_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = glue_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells
        .iter()
        .find(|c| c.name == "up-d-call-24wpm+6")
        .unwrap();
    let (audio, _) = render(&glue_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const GLUE_DIGEST: u64 = 12_154_367_100_418_732_862;

#[cfg(target_os = "linux")]
#[test]
fn glue_v1_scenarios_unchanged() {
    assert_eq!(glue_digest(), GLUE_DIGEST);
}

/// Digest of the scenario JSON of every `tokens-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `paddle-28wpm-3`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn tokens_digest() -> u64 {
    let mut h = 0u64;
    let cells = tokens_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = tokens_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells.iter().find(|c| c.name == "paddle-28wpm-3").unwrap();
    let (audio, _) = render(&tokens_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const TOKENS_DIGEST: u64 = 13_847_471_136_680_401_547;

#[cfg(target_os = "linux")]
#[test]
fn tokens_v1_scenarios_unchanged() {
    assert_eq!(tokens_digest(), TOKENS_DIGEST);
}

/// Digest of the scenario JSON of every `clean-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `28wpmnone-r1` (digital silence) and of `45wpm+80-r5`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn clean_digest() -> u64 {
    let mut h = 0u64;
    let cells = clean_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = clean_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    for name in ["28wpmnone-r1", "45wpm+80-r5"] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (audio, _) = render(&clean_scenario(c, 0));
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

#[cfg(target_os = "linux")]
const CLEAN_DIGEST: u64 = 5_525_769_443_109_181_618;

#[cfg(target_os = "linux")]
#[test]
fn clean_v1_scenarios_unchanged() {
    assert_eq!(clean_digest(), CLEAN_DIGEST);
}

#[cfg(target_os = "linux")]
const TRAIN_V3_TO_V5_DIGEST: u64 = 9_784_476_937_762_276_900;

#[cfg(target_os = "linux")]
#[test]
fn training_presets_v3_to_v5_unchanged() {
    assert_eq!(train_v3_to_v5_digest(), TRAIN_V3_TO_V5_DIGEST);
}

/// Digest of the scenario JSON of `train-v7` (T21.18): seeds 0..100 and 9000..9100 (the second
/// range is the one the unit tests draw). Frozen at its creation; a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v7_digest() -> u64 {
    let d = ScenarioDist::preset("train-v7").unwrap();
    let mut h = fold(0, b"train-v7");
    for seed in (0..100u64).chain(9000..9100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

/// Digest of the scenario JSON of `train-v8` (T21.20): the same seeds as `train-v7`. Frozen at its
/// creation; a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v8_digest() -> u64 {
    let d = ScenarioDist::preset("train-v8").unwrap();
    let mut h = fold(0, b"train-v8");
    for seed in (0..100u64).chain(9000..9100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

/// Digest of the scenario JSON of `train-v9` (T21.23): the same seeds as `train-v8`. Frozen at its
/// creation (first use, SPEC §15.14); a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v9_digest() -> u64 {
    let d = ScenarioDist::preset("train-v9").unwrap();
    let mut h = fold(0, b"train-v9");
    for seed in (0..100u64).chain(9000..9100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const TRAIN_V6_DIGEST: u64 = 5_646_989_073_960_707_941;

#[cfg(target_os = "linux")]
#[test]
fn train_v6_scenarios_unchanged() {
    assert_eq!(train_v6_digest(), TRAIN_V6_DIGEST);
}

/// Digest of the scenario JSON of every `callrep-v1` cell, clips 0..6 (all three groups and both
/// arrangements), for a book generated here (`generated_book(2000, 20_261_134)`: no file, so the
/// freeze does not depend on any callsign book on disk), and the audio bits of clip 0 of
/// `r2-9-machine-none` and of clip 3 (separate transmissions) of `r3-6-paddle-rayleigh`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn callrep_digest() -> u64 {
    let book = generated_book(2000, 20_261_134);
    let mut h = 0u64;
    let cells = callrep_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..6u32 {
            let s = callrep_scenario(c, clip, &book).unwrap();
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    for (name, clip) in [("r2-9-machine-none", 0), ("r3-6-paddle-rayleigh", 3)] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (audio, _) = render(&callrep_scenario(c, clip, &book).unwrap());
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

#[cfg(target_os = "linux")]
const CALLREP_DIGEST: u64 = 17_211_438_193_970_547_186;

#[cfg(target_os = "linux")]
#[test]
fn callrep_v1_scenarios_unchanged() {
    assert_eq!(callrep_digest(), CALLREP_DIGEST);
}

/// Digest of the scenario JSON of every `gap-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `gap4.0-28wpm+10-machine` (T21.18).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn gap_digest() -> u64 {
    let mut h = 0u64;
    let cells = gap_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = gap_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells
        .iter()
        .find(|c| c.name == "gap4.0-28wpm+10-machine")
        .unwrap();
    let (audio, _) = render(&gap_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const GAP_DIGEST: u64 = 9_462_333_380_682_450_266;

#[cfg(target_os = "linux")]
#[test]
fn gap_v1_scenarios_unchanged() {
    assert_eq!(gap_digest(), GAP_DIGEST);
}

/// Digest of the scenario JSON of every `fist-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `fuse1.5-hand-28wpm+10` (T21.21).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn fist_digest() -> u64 {
    let mut h = 0u64;
    let cells = fist_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = fist_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells
        .iter()
        .find(|c| c.name == "fuse1.5-hand-28wpm+10")
        .unwrap();
    let (audio, _) = render(&fist_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const FIST_DIGEST: u64 = 4_781_018_492_661_085_569;

#[cfg(target_os = "linux")]
#[test]
fn fist_v1_scenarios_unchanged() {
    assert_eq!(fist_digest(), FIST_DIGEST);
}

/// Digest of the scenario JSON of every `leak-v1` cell, clips 0 and 1, and the audio bits of
/// clip 0 of `pair-d30-w+20-s+30-drift` (T26.3).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn leak_digest() -> u64 {
    let mut h = 0u64;
    let cells = leak_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = leak_scenario(c, clip);
            h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
        }
    }
    let c = cells
        .iter()
        .find(|c| c.name == "pair-d30-w+20-s+30-drift")
        .unwrap();
    let (audio, _) = render(&leak_scenario(c, 0));
    for x in audio {
        h = fold(h, &x.to_bits().to_le_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const LEAK_DIGEST: u64 = 7_512_801_102_300_974_102;

#[cfg(target_os = "linux")]
#[test]
fn leak_v1_scenarios_unchanged() {
    assert_eq!(leak_digest(), LEAK_DIGEST);
}

/// Digest of the scene of every `qrn-v1` cell, clips 0 and 1 (scenario JSON and the debug text
/// of the sources, the receiver and the callsign), and the audio bits of clip 0 of four cells
/// (T31.2).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn qrn_digest() -> u64 {
    let mut h = 0u64;
    let cells = qrn_cells();
    for c in &cells {
        h = fold(h, c.name.as_bytes());
        for clip in 0..2u32 {
            let s = qrn_scene(c, clip);
            h = fold(h, serde_json::to_string(&s.scenario).unwrap().as_bytes());
            h = fold(
                h,
                format!("{:?}|{:?}|{:?}", s.sources, s.rx, s.callsign).as_bytes(),
            );
        }
    }
    for name in [
        "tg-d10-l+20",
        "sweep-l+20",
        "impulses-r10-l+35",
        "near-d100-cw+5",
    ] {
        let c = cells.iter().find(|c| c.name == name).unwrap();
        let (_, audio, _) = qrn_clip(c, 0);
        for x in audio {
            h = fold(h, &x.to_bits().to_le_bytes());
        }
    }
    h
}

#[cfg(target_os = "linux")]
const QRN_DIGEST: u64 = 737_539_687_793_786_254;

#[cfg(target_os = "linux")]
#[test]
fn qrn_v1_scenarios_unchanged() {
    assert_eq!(qrn_digest(), QRN_DIGEST);
}

#[cfg(target_os = "linux")]
const TRAIN_V7_DIGEST: u64 = 7_279_504_310_815_028_964;

#[cfg(target_os = "linux")]
#[test]
fn train_v7_scenarios_unchanged() {
    assert_eq!(train_v7_digest(), TRAIN_V7_DIGEST);
}

#[cfg(target_os = "linux")]
const TRAIN_V8_DIGEST: u64 = 5_159_624_755_560_342_302;

#[cfg(target_os = "linux")]
#[test]
fn train_v8_scenarios_unchanged() {
    assert_eq!(train_v8_digest(), TRAIN_V8_DIGEST);
}

#[cfg(target_os = "linux")]
const TRAIN_V9_DIGEST: u64 = 15_456_772_400_896_126_637;

#[cfg(target_os = "linux")]
#[test]
fn train_v9_scenarios_unchanged() {
    assert_eq!(train_v9_digest(), TRAIN_V9_DIGEST);
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// Digest of the RTTY sets (`rtty-awgn-v1`, `rtty-contest-v1`, `rtty-oov-v1`, M36): the callsign book,
/// the clip JSON of every cell (clips 0 and 1) and the audio bits of clip 0 of the first and last
/// cell of each set.
fn rtty_v1_digest() -> u64 {
    let book = rtty_book();
    let mut h = 0u64;
    for c in &book {
        h = fold(h, c.as_bytes());
    }
    for set in [RttySet::Awgn, RttySet::Contest, RttySet::Oov] {
        let cells = rtty_cells(set);
        for cell in &cells {
            for k in 0..2u32 {
                let c = rtty_clip(cell, k, &book);
                h = fold(h, serde_json::to_string(&c).unwrap().as_bytes());
            }
        }
        for cell in [cells[0], cells[cells.len() - 1]] {
            let (audio, _) = rtty_render(&rtty_clip(&cell, 0, &book).scenario).unwrap();
            for x in audio {
                h = fold(h, &x.to_bits().to_le_bytes());
            }
        }
    }
    h
}

#[cfg(target_os = "linux")]
const RTTY_V1_DIGEST: u64 = 2_519_191_772_142_055_389;

#[cfg(target_os = "linux")]
#[test]
fn rtty_v1_sets_unchanged() {
    assert_eq!(rtty_v1_digest(), RTTY_V1_DIGEST);
}

/// Digest of the scenario JSON of `train-v10` (T47.19): the same seeds as `train-v9`. Frozen at its
/// creation; a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v10_digest() -> u64 {
    let d = ScenarioDist::preset("train-v10").unwrap();
    let mut h = fold(0, b"train-v10");
    for seed in (0..100u64).chain(9000..9100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const TRAIN_V10_DIGEST: u64 = 11_010_029_026_581_102_342;

#[cfg(target_os = "linux")]
#[test]
fn train_v10_scenarios_unchanged() {
    assert_eq!(train_v10_digest(), TRAIN_V10_DIGEST);
}

/// `train-v10` is the stream of `train-v10-draft` without parameters, bit for bit ( decision
/// 2026-12-15): the scenarios of both agree for the seeds of the digest and many more.
#[test]
fn train_v10_equals_the_draft_stream() {
    let (a, b) = (
        ScenarioDist::preset("train-v10").unwrap(),
        ScenarioDist::preset("train-v10-draft").unwrap(),
    );
    assert_eq!(a, b);
    for seed in (0..300u64).chain(9000..9100) {
        assert_eq!(
            serde_json::to_string(&sample_scenario(&a, seed)).unwrap(),
            serde_json::to_string(&sample_scenario(&b, seed)).unwrap(),
            "seed {seed}"
        );
    }
}

/// Digest of the scenario JSON of `train-v11` (T64.6): the same seeds as `train-v10`. Frozen at the start of the night of
/// M64; a change = a new preset name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn train_v11_digest() -> u64 {
    let d = ScenarioDist::preset("train-v11").unwrap();
    let mut h = fold(0, b"train-v11");
    for seed in (0..100u64).chain(9000..9100) {
        let s = sample_scenario(&d, seed);
        h = fold(h, serde_json::to_string(&s).unwrap().as_bytes());
    }
    h
}

#[cfg(target_os = "linux")]
const TRAIN_V11_DIGEST: u64 = 11_477_136_611_873_516_165;

#[cfg(target_os = "linux")]
#[test]
fn train_v11_scenarios_unchanged() {
    assert_eq!(train_v11_digest(), TRAIN_V11_DIGEST);
}

/// `train-v11` is the stream of `train-v11-draft` without parameters, bit for bit, and differs from `train-v10` only in the SNR
/// of the clips of the law (all other draws are those of `train-v10`).
#[test]
fn train_v11_equals_the_draft_stream_and_changes_only_the_snr() {
    let (a, b, v10) = (
        ScenarioDist::preset("train-v11").unwrap(),
        ScenarioDist::preset_with_params("train-v11-draft")
            .unwrap()
            .unwrap(),
        ScenarioDist::preset("train-v10").unwrap(),
    );
    assert_eq!(a, b);
    for seed in (0..300u64).chain(9000..9100) {
        let (x, y) = (sample_scenario(&a, seed), sample_scenario(&b, seed));
        assert_eq!(
            serde_json::to_string(&x).unwrap(),
            serde_json::to_string(&y).unwrap(),
            "seed {seed}"
        );
        let mut z = sample_scenario(&v10, seed);
        z.snr_db = x.snr_db;
        assert_eq!(x, z, "seed {seed}: only the SNR may differ from train-v10");
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// Digest of `ragchew-open-v1` (T47.17): the scenario JSON of both halves, every SNR and speed,
/// clips 0 to 3 (the four lead-in phases, `1.5 + 0.004 * (clip mod 4)` s), and the audio bits of
/// clip 1 and 2 of the first and last cell of each half. Callsign book empty (`is_known` false).
fn ragchew_open_v1_digest() -> u64 {
    let none = |_: &str| false;
    let mut h = 0u64;
    for hand in [false, true] {
        for si in 0..BENCH_SNRS.len() {
            for wi in 0..OPEN_WPMS.len() {
                for clip in 0..4u32 {
                    let (sc, _) = open_scenario_v1(hand, si, wi, clip, &none).unwrap();
                    h = fold(h, serde_json::to_string(&sc).unwrap().as_bytes());
                    let corner = (si == 0 && wi == 0)
                        || (si == BENCH_SNRS.len() - 1 && wi == OPEN_WPMS.len() - 1);
                    if corner && (clip == 1 || clip == 2) {
                        for x in render(&sc).0 {
                            h = fold(h, &x.to_bits().to_le_bytes());
                        }
                    }
                }
            }
        }
    }
    h
}

#[cfg(target_os = "linux")]
const RAGCHEW_OPEN_V1_DIGEST: u64 = 8_692_721_375_612_394_285;

#[cfg(target_os = "linux")]
#[test]
fn ragchew_open_v1_unchanged() {
    assert_eq!(ragchew_open_v1_digest(), RAGCHEW_OPEN_V1_DIGEST);
}
