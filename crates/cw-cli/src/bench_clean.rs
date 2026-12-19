//! `cw-cli bench --suite clean-v1` (T21.2, steps 1-2): very strong and digitally clean signals.
//!
//! The decoder runs in `Fixed` mode on the station's tone (`--auto-tune`: `Single` mode, the
//! detector finds it). The measure is the character error rate of a clip against its text, pooled
//! over the clips of a cell with a bootstrap interval resampling clips (SPEC §11), and the same
//! without spaces. `--conds` replaces the noise conditions by a list (`50,55,65,none`): an
//! informational probe on the same clips, not the suite.

use crate::cmd_bench::{decode_scenario_chars, git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::chars_to_string;
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, edit_ref_errors, normalize_for_scoring, CerAccum};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Mode};
use cw_sim::clean::{
    clean_cell, clean_clip, clean_snrs, snr_label, CleanCell, CLEAN_CLIPS, CLEAN_RISE_MS,
    CLEAN_SEED, CLEAN_WPMS, NO_NOISE_SNR_DB,
};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// The plan's per-cell limit for the next model, percent of reference tokens.
const CELL_LIMIT_PCT: f64 = 1.0;

/// Counters of one clip: (errors, reference length, errors without spaces, length without spaces).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CleanMeasure {
    pub(crate) errors: u64,
    pub(crate) ref_len: u64,
    pub(crate) err_nospace: u64,
    pub(crate) ref_nospace: u64,
}

/// Scores one clip from the reference and the decoded text.
pub(crate) fn measure_clean(reference: &str, decoded: &str) -> CleanMeasure {
    let (mut a, mut b) = (CerAccum::default(), CerAccum::default());
    a.add(reference, decoded);
    b.add_no_space(reference, decoded);
    CleanMeasure {
        errors: a.errors,
        ref_len: a.ref_len,
        err_nospace: b.errors,
        ref_nospace: b.ref_len,
    }
}

/// Parses `--conds`: noise conditions, numbers in dB or `none`. `None` = the suite's.
pub(crate) fn parse_snrs(conds: &Option<String>) -> Result<Vec<f64>> {
    let Some(s) = conds else {
        return Ok(clean_snrs());
    };
    let mut v = Vec::new();
    for t in s.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if t == "none" {
            v.push(NO_NOISE_SNR_DB);
        } else {
            let x: f64 = t
                .parse()
                .with_context(|| format!("bad noise condition '{t}' (a number in dB or 'none')"))?;
            if !x.is_finite() || x >= NO_NOISE_SNR_DB {
                bail!("noise condition '{t}' out of range (use 'none' for no noise)");
            }
            v.push(x);
        }
    }
    if v.is_empty() {
        bail!("--conds is empty");
    }
    Ok(v)
}

/// Seconds of the transmission (from the first key-down) left out of the "skip" measure.
const SKIP_S: f64 = 1.0;

/// Counted errors, counted reference tokens and whether the labels matched the tokens
/// (`false`: the whole clip is counted).
type Skip = (u64, u64, bool);

/// Measure, audio seconds, decode seconds, reference text, decoded text and the measure after
/// skipping the first second of the transmission.
type ClipResult = (CleanMeasure, f64, f64, String, String, Skip);

/// Errors and reference tokens left after dropping the reference tokens that start less than
/// [`SKIP_S`] after the first key-down (T21.2, reading A of acceptance (a)).
/// Same alignment as the first-window measure of `stress-v1` (`edit_ref_errors`; a space takes
/// the time of the next character, after the last one the time of the last); an insertion belongs
/// to the following reference token, so one right after the last dropped character is counted.
/// When the labels do not match the tokens the whole clip is counted and the flag is `false`.
fn skip_first_second(char_starts: &[f64], reference: &str, decoded: &str) -> Skip {
    let r = normalize_for_scoring(reference);
    let h = normalize_for_scoring(decoded);
    let errs = edit_ref_errors(&r, &h);
    let non_space = r.iter().filter(|&&t| t != SPACE).count();
    if char_starts.is_empty() || char_starts.len() != non_space || r.is_empty() {
        let e: u64 = errs.iter().map(|&x| u64::from(x)).sum();
        return (e, r.len() as u64, false);
    }
    let cut = char_starts[0] + SKIP_S;
    let (mut e, mut n, mut ci) = (0u64, 0u64, 0usize);
    for (i, &t) in r.iter().enumerate() {
        let tm = char_starts
            .get(ci)
            .or_else(|| char_starts.last())
            .copied()
            .unwrap_or(0.0);
        if tm >= cut {
            e += u64::from(errs[i]);
            n += 1;
        }
        if t != SPACE {
            ci += 1;
        }
    }
    (e, n, true)
}

fn run_clip(cell: &CleanCell, clip: u32, auto: bool, decoder: &DecoderKind) -> Result<ClipResult> {
    let (sc, audio, labels) = clean_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let mode = if auto {
        Mode::Single {
            target_hz: freq,
            capture_hz: 100.0,
        }
    } else {
        Mode::Fixed { freq_hz: freq }
    };
    let (chars, dt) = decode_scenario_chars(&audio, mode, decoder, None)?;
    let text = chars_to_string(&chars);
    let starts: Vec<f64> = labels.chars.iter().map(|c| c.t_start).collect();
    let skip = skip_first_second(&starts, &sc.primary.text, &text);
    Ok((
        measure_clean(&sc.primary.text, &text),
        labels.duration_s,
        dt,
        sc.primary.text.clone(),
        text,
        skip,
    ))
}

fn group_json(rs: &[&ClipResult], salt: u64) -> serde_json::Value {
    let mut sum = CleanMeasure::default();
    for r in rs {
        sum.errors += r.0.errors;
        sum.ref_len += r.0.ref_len;
        sum.err_nospace += r.0.err_nospace;
        sum.ref_nospace += r.0.ref_nospace;
    }
    let ci = |num: Vec<u64>, den: Vec<u64>, k: u64| {
        let mut rng = Rng::from_seed(mix(CLEAN_SEED ^ 0xB007)).fork(salt * 10 + k);
        bootstrap_ratio_ci(&num, &den, REPS, &mut rng)
    };
    let c = ci(
        rs.iter().map(|r| r.0.errors).collect(),
        rs.iter().map(|r| r.0.ref_len).collect(),
        0,
    );
    let n = ci(
        rs.iter().map(|r| r.0.err_nospace).collect(),
        rs.iter().map(|r| r.0.ref_nospace).collect(),
        1,
    );
    let clips_with_errors = rs.iter().filter(|r| r.0.errors > 0).count();
    let skip_err: u64 = rs.iter().map(|r| r.5 .0).sum();
    let skip_tok: u64 = rs.iter().map(|r| r.5 .1).sum();
    let skip_unmatched = rs.iter().filter(|r| !r.5 .2).count();
    json!({
        "errors_skip1s": skip_err, "ref_tokens_skip1s": skip_tok,
        "cer_skip1s": skip_err as f64 / skip_tok.max(1) as f64,
        "clips_labels_unmatched": skip_unmatched,
        "clips": rs.len(), "errors": sum.errors, "ref_tokens": sum.ref_len,
        "cer": sum.errors as f64 / sum.ref_len.max(1) as f64, "cer_ci": [c.0, c.1],
        "errors_no_space": sum.err_nospace, "ref_tokens_no_space": sum.ref_nospace,
        "cer_no_space": sum.err_nospace as f64 / sum.ref_nospace.max(1) as f64,
        "cer_no_space_ci": [n.0, n.1],
        "clips_with_errors": clips_with_errors,
    })
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune {
        bail!("--context and --tune do not apply to clean-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to clean-v1 (mode defaults)");
    }
    let snrs = parse_snrs(&a.conds)?;
    let probe = a.conds.is_some();
    if clips < CLEAN_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {CLEAN_CLIPS} (use --clips {CLEAN_CLIPS})"
        );
    }
    let mut cells = Vec::new();
    for &wpm in &CLEAN_WPMS {
        for &snr in &snrs {
            for &rise in &CLEAN_RISE_MS {
                cells.push(clean_cell(wpm, snr, rise));
            }
        }
    }
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, a.auto_tune, kind)
    })?;
    if let Some(p) = &a.dump_clips {
        // reference and decoded text of every clip (does not change any number)
        let rows: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .map(|(&(ci, k), r)| {
                json!({ "cell": cells[ci].name, "clip": a.clip_start + k, "errors": r.0.errors,
                        "reference": r.3, "decoded": r.4 })
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&rows)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let of_cells = |pred: &dyn Fn(&CleanCell) -> bool| -> Vec<&ClipResult> {
        cells
            .iter()
            .enumerate()
            .filter(|(_, c)| pred(c))
            .flat_map(|(ci, _)| results[ci * clips as usize..(ci + 1) * clips as usize].iter())
            .collect()
    };
    let mut out_cells = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let rs: Vec<&ClipResult> = results[ci * clips as usize..(ci + 1) * clips as usize]
            .iter()
            .collect();
        let mut j = group_json(&rs, c.id);
        j["id"] = json!(c.id);
        j["name"] = json!(c.name);
        j["wpm"] = json!(c.wpm);
        j["snr_db"] = json!((!c.no_noise()).then_some(c.snr_db));
        j["no_noise"] = json!(c.no_noise());
        j["rise_ms"] = json!(c.rise_ms);
        j["over_limit"] = json!(100.0 * j["cer"].as_f64().unwrap_or(0.0) > CELL_LIMIT_PCT);
        out_cells.push(j);
    }
    let mut by_snr = Vec::new();
    for (si, &snr) in snrs.iter().enumerate() {
        let rs = of_cells(&|c| (c.snr_db - snr).abs() < 1e-9);
        let mut j = group_json(&rs, 1_000_000 + si as u64);
        j["snr_db"] = json!((snr < NO_NOISE_SNR_DB).then_some(snr));
        j["label"] = json!(snr_label(snr));
        by_snr.push(j);
    }
    let all: Vec<&ClipResult> = results.iter().collect();
    let total = group_json(&all, 2_000_000);
    let audio_total: f64 = results.iter().map(|r| r.1).sum();
    let decode_total: f64 = results.iter().map(|r| r.2).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": CLEAN_SEED,
        "mode": if a.auto_tune { "single" } else { "fixed" },
        "probe": probe, "noise_conditions": snrs.iter().map(|&s| snr_label(s)).collect::<Vec<_>>(),
        "cell_limit_pct": CELL_LIMIT_PCT, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total, "by_snr": by_snr, "cells": out_cells,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if a.no_comfort_noise {
        result["comfort_noise"] = json!(false);
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    // table: rows = speed and rise time, columns = noise condition; CER % [95% CI over clips]
    let cell_text = |j: &serde_json::Value| {
        format!(
            "{} [{}–{}]",
            pct(j["cer"].as_f64().unwrap_or(f64::NAN)),
            pct(j["cer_ci"][0].as_f64().unwrap_or(f64::NAN)),
            pct(j["cer_ci"][1].as_f64().unwrap_or(f64::NAN))
        )
    };
    let mut head = String::from("| speed, rise |");
    let mut sep = String::from("|---|");
    for &s in &snrs {
        head += &if s >= NO_NOISE_SNR_DB {
            " no noise |".to_string()
        } else {
            format!(" {} dB |", snr_label(s))
        };
        sep += "---:|";
    }
    println!(
        "\nCER %, mode {}, [95% CI over clips]\n{head}\n{sep}",
        result["mode"]
    );
    for &wpm in &CLEAN_WPMS {
        for &rise in &CLEAN_RISE_MS {
            let mut row = format!("| {wpm:.0} WPM, {rise:.0} ms |");
            for &s in &snrs {
                let name = clean_cell(wpm, s, rise).name;
                let j = out_cells.iter().find(|c| c["name"] == name);
                row += &format!(" {} |", j.map_or("-".to_string(), cell_text));
            }
            println!("{row}");
        }
    }
    let mut row = String::from("| all cells |");
    for j in &by_snr {
        row += &format!(" {} |", cell_text(j));
    }
    println!("{row}");
    let over = out_cells.iter().filter(|c| c["over_limit"] == true).count();
    println!(
        "Cells above {CELL_LIMIT_PCT:.1}%: {over} of {}. Speed: {realtime:.0}x real time",
        out_cells.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_drops_tokens_in_the_first_second() {
        // "AB CD": A at 0.0, B at 0.5, C at 1.2, D at 1.6 s; the space takes the time of C
        let t = [0.0, 0.5, 1.2, 1.6];
        // all right: only C, D (and the space, time 1.2) are counted: 3 tokens
        assert_eq!(skip_first_second(&t, "AB CD", "AB CD"), (0, 3, true));
        // an error in A is dropped
        assert_eq!(skip_first_second(&t, "AB CD", "XB CD"), (0, 3, true));
        // an error in D is counted
        assert_eq!(skip_first_second(&t, "AB CD", "AB CX"), (1, 3, true));
        // labels that do not match the tokens: the whole clip is counted
        assert_eq!(skip_first_second(&t[..3], "AB CD", "XB CD"), (1, 5, false));
    }

    #[test]
    fn a_perfect_decode_has_no_errors() {
        let m = measure_clean("CQ TEST DE SP9ABC", "CQ TEST DE SP9ABC");
        assert_eq!((m.errors, m.err_nospace), (0, 0));
        assert!(m.ref_len > m.ref_nospace && m.ref_nospace > 0);
    }

    #[test]
    fn a_lost_space_counts_only_with_spaces() {
        let m = measure_clean("AB CD", "ABCD");
        assert_eq!((m.errors, m.err_nospace), (1, 0));
        let m = measure_clean("AB CD", "AB CX");
        assert_eq!((m.errors, m.err_nospace), (1, 1));
    }

    #[test]
    fn conditions_parse() {
        assert_eq!(parse_snrs(&None).unwrap(), clean_snrs());
        let v = parse_snrs(&Some("50, 55,none".into())).unwrap();
        assert_eq!(v, vec![50.0, 55.0, NO_NOISE_SNR_DB]);
        assert!(parse_snrs(&Some("loud".into())).is_err());
        assert!(parse_snrs(&Some("".into())).is_err());
        assert!(parse_snrs(&Some("2000".into())).is_err());
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let c = clean_cell(28.0, 30.0, 5.0);
        let a = run_clip(&c, 0, false, &DecoderKind::Classic).expect("clip");
        let b = run_clip(&c, 0, false, &DecoderKind::Classic).expect("clip");
        assert_eq!(a.0, b.0);
        assert!(a.0.ref_len > 20 && a.1 > 12.0, "{:?} {}", a.0, a.1);
        // +30 dB machine keying: the classic decoder reads it almost perfectly
        assert!(a.0.errors * 10 < a.0.ref_len, "{:?}", a.0);
    }
}
