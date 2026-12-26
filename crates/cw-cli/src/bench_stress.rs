//! `cw-cli bench --suite stress-v1` (T11.1): the stress suite with confidence intervals.

use crate::cmd_bench::{
    decode_scenario_chars, git_commit, parallel, pct, run_silence, BenchArgs, COVERAGES,
};
use anyhow::{anyhow, bail, Context, Result};
use cw_core::decoder::chars_to_string;
use cw_core::rng::{mix, Rng};
use cw_core::score::{
    bootstrap_ratio_ci, callsign_candidates, callsign_hits, callsign_precision, edit_ref_errors,
    normalize_for_scoring, precision_at_coverage, CerAccum,
};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Mode};
use cw_sim::render::render;
use cw_sim::scenario::Labels;
use cw_sim::stress::{
    stress_cells, stress_scenario, StressCell, StressGroup, StressTune, STRESS_CLIPS, STRESS_SEED,
};
use serde_json::json;
use std::time::Instant;

const SILENCE_CLIPS: u32 = 10;
/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// Per-clip measurements.
#[derive(Clone, Default)]
struct ClipResult {
    errors: u64,
    ref_len: u64,
    ns_errors: u64,
    ns_ref_len: u64,
    found: u64,
    total: u64,
    prec_ok: u64,
    prec_total: u64,
    audio_s: f64,
    decode_s: f64,
    /// (errors, reference tokens) per minute of the clip (streams only).
    bins: Vec<(u64, u64)>,
    /// (errors, reference tokens) in the first `FIRST_WINDOW_S` s of the transmission (T14.3).
    first: (u64, u64),
    /// (offset in Hz from the primary, level in dB relative to it) of each QRM station.
    qrm: Vec<(f64, f64)>,
    /// (confidence, correct) of the callsign-shaped words (T11.6).
    candidates: Vec<(f32, bool)>,
    /// Runner-up readings of the characters (T15.14).
    alt: crate::alt_stats::AltCounts,
    /// Reference and decoded text of the clip (`--dump-clips`; no number is derived from them).
    texts: (String, String),
}

/// Errors and reference tokens per minute, from an alignment of the reference to the hypothesis.
/// A space takes the time of the next character. Empty when the labels do not match the tokens.
fn error_bins(labels: &Labels, reference: &[u8], hypothesis: &[u8]) -> Vec<(u64, u64)> {
    let times: Vec<f64> = labels.chars.iter().map(|c| c.t_start).collect();
    let non_space = reference.iter().filter(|&&t| t != SPACE).count();
    if times.is_empty() || times.len() != non_space || reference.is_empty() {
        return Vec::new();
    }
    let errs = edit_ref_errors(reference, hypothesis);
    let nbins = (labels.duration_s / 60.0).ceil().max(1.0) as usize;
    let mut bins = vec![(0u64, 0u64); nbins];
    let mut ci = 0usize;
    for (i, &t) in reference.iter().enumerate() {
        let tm = times
            .get(ci)
            .copied()
            .or_else(|| times.last().copied())
            .unwrap_or(0.0);
        let b = ((tm / 60.0).floor().max(0.0) as usize).min(nbins - 1);
        bins[b].0 += u64::from(errs[i]);
        bins[b].1 += 1;
        if t != SPACE {
            ci += 1;
        }
    }
    bins
}

/// Length of the window after the first character in which `errors_first_5s` are counted.
const FIRST_WINDOW_S: f64 = 5.0;

/// Errors and reference tokens in the first `FIRST_WINDOW_S` s of the transmission, from the same
/// alignment as `error_bins`; a space takes the time of the next character. (0, 0) when the
/// labels do not match the tokens.
fn first_window(labels: &Labels, reference: &[u8], hypothesis: &[u8]) -> (u64, u64) {
    let times: Vec<f64> = labels.chars.iter().map(|c| c.t_start).collect();
    let non_space = reference.iter().filter(|&&t| t != SPACE).count();
    if times.is_empty() || times.len() != non_space || reference.is_empty() {
        return (0, 0);
    }
    let cut = times[0] + FIRST_WINDOW_S;
    let errs = edit_ref_errors(reference, hypothesis);
    let (mut e, mut n, mut ci) = (0u64, 0u64, 0usize);
    for (i, &t) in reference.iter().enumerate() {
        let tm = times.get(ci).copied().or_else(|| times.last().copied());
        if tm.is_some_and(|tm| tm < cut) {
            e += u64::from(errs[i]);
            n += 1;
        }
        if t != SPACE {
            ci += 1;
        }
    }
    (e, n)
}

fn run_clip(
    cell: &StressCell,
    clip: u32,
    force_auto: bool,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
) -> Result<ClipResult> {
    let sc = stress_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    let auto = force_auto || cell.tune == StressTune::Auto;
    let mode = if auto {
        // the operator's target is the tuning he set, i.e. station frequency plus tuning error
        // (zero in every cell except `detune`, so older results are unchanged)
        Mode::Single {
            target_hz: sc.primary.tx.freq_hz + sc.tune_err_hz,
            capture_hz: 100.0,
        }
    } else {
        Mode::Fixed {
            freq_hz: sc.primary.tx.freq_hz + sc.tune_err_hz,
        }
    };
    let (chars, dt) = decode_scenario_chars(&audio, mode, decoder, afc_capture)?;
    let text = chars_to_string(&chars);
    let mut acc = CerAccum::default();
    acc.add(&labels.text, &text);
    let mut ns = CerAccum::default();
    ns.add_no_space(&labels.text, &text);
    let (found, total) = callsign_hits(&sc.callsigns, &text);
    let (prec_ok, prec_total) = callsign_precision(&labels.text, &text);
    let bins = if cell.group == StressGroup::Stream {
        error_bins(
            &labels,
            &normalize_for_scoring(&labels.text),
            &normalize_for_scoring(&text),
        )
    } else {
        Vec::new()
    };
    let first = first_window(
        &labels,
        &normalize_for_scoring(&labels.text),
        &normalize_for_scoring(&text),
    );
    let qrm = sc
        .qrm
        .iter()
        .map(|q| (q.station.tx.freq_hz - sc.primary.tx.freq_hz, q.rel_db))
        .collect();
    Ok(ClipResult {
        errors: acc.errors,
        ref_len: acc.ref_len,
        ns_errors: ns.errors,
        ns_ref_len: ns.ref_len,
        found: found as u64,
        total: total as u64,
        prec_ok: prec_ok as u64,
        prec_total: prec_total as u64,
        audio_s: labels.duration_s,
        decode_s: dt,
        bins,
        first,
        qrm,
        candidates: callsign_candidates(&labels.text, &chars),
        alt: crate::alt_stats::alt_counts(&chars, &labels.tokens),
        texts: (labels.text.clone(), text),
    })
}

fn parse_groups(conds: &Option<String>) -> Result<Vec<StressGroup>> {
    let Some(s) = conds else {
        return Ok(StressGroup::ALL.to_vec());
    };
    let mut v = Vec::new();
    for name in s.split(',') {
        let g = StressGroup::ALL
            .iter()
            .find(|g| g.name() == name.trim())
            .ok_or_else(|| {
                anyhow!("unknown group '{name}' (known: speed, gap, detune, text, qrm, stream)")
            })?;
        if !v.contains(g) {
            v.push(*g);
        }
    }
    Ok(v)
}

fn sum(v: &[ClipResult], f: impl Fn(&ClipResult) -> u64) -> u64 {
    v.iter().map(f).sum()
}

fn ratio(n: u64, d: u64) -> f64 {
    n as f64 / d.max(1) as f64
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
        bail!("--context and --tune do not apply to stress-v1");
    }
    let groups = parse_groups(&a.conds)?;
    if clips < STRESS_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; intervals are reliable from {STRESS_CLIPS} (use --clips {STRESS_CLIPS})"
        );
    }
    let cells: Vec<StressCell> = stress_cells()
        .into_iter()
        .filter(|c| groups.contains(&c.group))
        .collect();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(
            &cells[ci],
            a.clip_start + k,
            a.auto_tune,
            kind,
            a.capture_override(),
        )
    })?;
    if let Some(p) = &a.dump_clips {
        // reference and decoded text of every clip (does not change any number)
        let rows: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .filter(|((ci, _), _)| {
                a.dump_cell
                    .as_deref()
                    .is_none_or(|n| cells[*ci].name.contains(n))
            })
            .map(|(&(ci, k), r)| {
                json!({ "cell": cells[ci].name, "clip": a.clip_start + k, "errors": r.errors,
                        "reference": r.texts.0, "decoded": r.texts.1 })
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&rows)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let silence = parallel(SILENCE_CLIPS as usize, threads, |i| {
        run_silence(i as u32, kind)
    })?;

    let mut out_cells = Vec::new();
    let mut out_clips = Vec::new();
    let mut tables: Vec<(StressGroup, Vec<String>)> = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let col = |f: fn(&ClipResult) -> u64| -> Vec<u64> { r.iter().map(f).collect() };
        let interval = |k: u64, num: &[u64], den: &[u64]| {
            let mut rng = Rng::from_seed(mix(STRESS_SEED ^ 0xB007)).fork(c.id * 10 + k);
            bootstrap_ratio_ci(num, den, REPS, &mut rng)
        };
        let (errors, ref_len) = (sum(r, |x| x.errors), sum(r, |x| x.ref_len));
        let (ns_errors, ns_ref) = (sum(r, |x| x.ns_errors), sum(r, |x| x.ns_ref_len));
        let (found, total) = (sum(r, |x| x.found), sum(r, |x| x.total));
        let (prec_ok, prec_total) = (sum(r, |x| x.prec_ok), sum(r, |x| x.prec_total));
        let cer_ci = interval(0, &col(|x| x.errors), &col(|x| x.ref_len));
        let ns_ci = interval(1, &col(|x| x.ns_errors), &col(|x| x.ns_ref_len));
        let call_ci = interval(2, &col(|x| x.found), &col(|x| x.total));
        let with_errors = r.iter().filter(|x| x.errors > 0).count();
        let cands: Vec<(f32, bool)> = r
            .iter()
            .flat_map(|x| x.candidates.iter().copied())
            .collect();
        let at_coverage: Vec<_> = COVERAGES
            .iter()
            .map(|&cov| {
                let (ok, taken) = precision_at_coverage(&cands, cov);
                json!({"coverage": cov, "correct": ok, "taken": taken,
                       "precision": (taken > 0).then_some(ok as f64 / taken as f64)})
            })
            .collect();
        let mut by_minute = Vec::new();
        if c.group == StressGroup::Stream {
            let n = r.iter().map(|x| x.bins.len()).max().unwrap_or(0);
            for m in 0..n {
                let e: u64 = r.iter().filter_map(|x| x.bins.get(m)).map(|b| b.0).sum();
                let d: u64 = r.iter().filter_map(|x| x.bins.get(m)).map(|b| b.1).sum();
                by_minute.push(json!({
                    "minute": m, "errors": e, "ref_tokens": d, "cer": ratio(e, d),
                }));
            }
        }
        let mode = if a.auto_tune || c.tune == StressTune::Auto {
            "auto"
        } else {
            "fixed"
        };
        out_cells.push(json!({
            "id": c.id, "group": c.group.name(), "name": c.name, "mode": mode,
            "snr_db": c.snr_db, "wpm": c.wpm, "char_gap": c.char_gap, "word_gap": c.word_gap,
            "tune_err_hz": c.tune_err_hz, "gate": c.gate,
            "cer": ratio(errors, ref_len), "cer_ci": [cer_ci.0, cer_ci.1],
            "cer_nospace": ratio(ns_errors, ns_ref), "cer_nospace_ci": [ns_ci.0, ns_ci.1],
            "call_acc": ratio(found, total), "call_acc_ci": [call_ci.0, call_ci.1],
            "calls_found": found, "calls_total": total,
            "call_precision_raw": ratio(prec_ok, prec_total),
            "call_precision_ok": prec_ok, "call_precision_total": prec_total,
            "call_precision_at_coverage": at_coverage,
            "errors": errors, "ref_tokens": ref_len, "clips_with_errors": with_errors,
            "errors_first_5s": sum(r, |x| x.first.0), "ref_tokens_first_5s": sum(r, |x| x.first.1),
            "cer_by_minute": by_minute,
        }));
        for (k, x) in r.iter().enumerate() {
            out_clips.push(json!({
                "cell": c.name, "clip": k, "errors": x.errors, "ref_tokens": x.ref_len,
                "errors_first_5s": x.first.0, "ref_tokens_first_5s": x.first.1,
                "ns_errors": x.ns_errors, "ns_ref_tokens": x.ns_ref_len,
                "calls_found": x.found, "calls_total": x.total,
                "qrm_offset_hz_and_rel_db": x.qrm,
            }));
        }
        let row = format!(
            "| {} | {} | {:+.0} | {:.0} | {} [{}–{}] | {} [{}–{}] | {} | {} | {}/{} |",
            c.name,
            mode,
            c.snr_db,
            c.wpm,
            pct(ratio(errors, ref_len)),
            pct(cer_ci.0),
            pct(cer_ci.1),
            pct(ratio(ns_errors, ns_ref)),
            pct(ns_ci.0),
            pct(ns_ci.1),
            if total == 0 {
                "–".to_string()
            } else {
                pct(ratio(found, total))
            },
            if prec_total == 0 {
                "–".to_string()
            } else {
                pct(ratio(prec_ok, prec_total))
            },
            with_errors,
            clips,
        );
        match tables.last_mut() {
            Some((g, rows)) if *g == c.group => rows.push(row),
            _ => tables.push((c.group, vec![row])),
        }
    }
    let sil_audio: f64 = silence.iter().map(|r| r.audio_s).sum();
    let sil_chars: u64 = silence.iter().map(|r| r.false_chars).sum();
    let false_per_min = sil_chars as f64 / (sil_audio / 60.0).max(1e-9);
    let audio_total: f64 = results.iter().map(|r| r.audio_s).sum::<f64>() + sil_audio;
    let decode_total: f64 = results.iter().map(|r| r.decode_s).sum::<f64>()
        + silence.iter().map(|r| r.decode_s).sum::<f64>();
    let realtime = audio_total / decode_total.max(1e-9);

    let mut alt_total = crate::alt_stats::AltCounts::default();
    for r in &results {
        alt_total.add(&r.alt);
    }
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "auto_tune": a.auto_tune, "afc_capture": a.capture_override(), "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "cells": out_cells, "clips": out_clips,
        "false_chars_per_min": false_per_min, "realtime_factor": realtime,
        "wall_s": wall.elapsed().as_secs_f64(),
    });
    // only the neural decoder has runner-ups: the result of the others stays as it was
    if decoder_name.starts_with("neural") {
        result["alternatives"] = crate::alt_stats::alt_json(&alt_total, decoder_name);
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    for (g, rows) in tables {
        println!(
            "\n### {}\n\n| cell | mode | SNR dB | WPM | CER % [95% CI] | CER no-space % [95% CI] | call acc % | call precision % | clips with errors |\n|---|---|---:|---:|---|---|---:|---:|---:|",
            g.name()
        );
        for r in rows {
            println!("{r}");
        }
    }
    println!("\nFalse characters per minute (noise only): {false_per_min:.2}");
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_sim::stress::{stress_cells, stress_scenario};

    #[test]
    fn first_window_counts_the_first_five_seconds_of_the_transmission() {
        let cell = stress_cells()
            .into_iter()
            .find(|c| c.name.starts_with("detune+20"))
            .unwrap();
        let (_, labels) = render(&stress_scenario(&cell, 0));
        let ref_tokens = normalize_for_scoring(&labels.text);
        // a perfect hypothesis: no errors, but the window holds tokens
        let (e, n) = first_window(&labels, &ref_tokens, &ref_tokens);
        assert_eq!(e, 0);
        assert!(n > 0 && n as usize <= ref_tokens.len());
        // everything missing: every token of the window is an error
        let (e, n2) = first_window(&labels, &ref_tokens, &[]);
        assert_eq!((e, n2), (n, n));
        // the window ends 5 s after the first character
        let cut = labels.chars[0].t_start + FIRST_WINDOW_S;
        let in_window = labels.chars.iter().filter(|c| c.t_start < cut).count();
        assert!(n as usize >= in_window); // plus the spaces taking the time of their next char
                                          // labels that do not match the tokens: nothing counted
        assert_eq!(first_window(&labels, &ref_tokens[1..], &[]), (0, 0));
    }
}
