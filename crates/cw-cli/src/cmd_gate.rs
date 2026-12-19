//! `cw-cli gate`: quality gate against a stored baseline (Q3).

use anyhow::{bail, Context, Result};
use clap::Args;
use cw_cli::cmd_bench::{cond_name, parallel, run_job, run_silence, Job};
use cw_core::score::CerAccum;
use cw_engine::DecoderKind;
use cw_sim::bench::{BENCH_CONDS, BENCH_SNRS};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const GATE_SNR_IDX: [usize; 4] = [2, 4, 6, 8]; // -6, 0, 6, 20 dB
const GATE_WPM_IDX: [usize; 2] = [1, 3]; // 20, 36 WPM
const GATE_CLIPS: u32 = 4;
const GATE_SILENCE: u32 = 3;
const CER_TOL: f64 = 0.02;
const CALL_TOL: f64 = 0.03;
const FALSE_TOL: f64 = 1.0;
const IMPROVED: f64 = 0.05;

/// Arguments of `gate`.
#[derive(Args)]
pub struct GateArgs {
    /// Baseline file to compare with (or to write with --update).
    #[arg(long)]
    baseline: PathBuf,
    /// Decoder to check.
    #[arg(long, default_value = "classic")]
    decoder: String,
    /// Model directory (neural decoder).
    #[arg(long)]
    model: Option<PathBuf>,
    /// Write a new baseline (only in a `gate: ...` commit).
    #[arg(long)]
    update: bool,
    /// Worker threads.
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct GateCell {
    cond: String,
    snr_db: f64,
    cer: f64,
    call_acc: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct GateFile {
    suite: String,
    decoder: String,
    cells: Vec<GateCell>,
    false_chars_per_min: f64,
}

fn measure(kind: &DecoderKind, decoder: &str, threads: usize) -> Result<GateFile> {
    let mut jobs = Vec::new();
    for &cond in &BENCH_CONDS {
        for &snr_idx in &GATE_SNR_IDX {
            for &wpm_idx in &GATE_WPM_IDX {
                for clip in 0..GATE_CLIPS {
                    jobs.push(Job {
                        cond,
                        snr_idx,
                        wpm_idx,
                        clip,
                    });
                }
            }
        }
    }
    let results = parallel(jobs.len(), threads, |i| {
        run_job(&jobs[i], false, kind, None)
    })?;
    let silence = parallel(GATE_SILENCE as usize, threads, |i| {
        run_silence(i as u32, kind)
    })?;
    let per = GATE_WPM_IDX.len() * GATE_CLIPS as usize;
    let mut cells = Vec::new();
    for (ci, &cond) in BENCH_CONDS.iter().enumerate() {
        for (si, &snr_idx) in GATE_SNR_IDX.iter().enumerate() {
            let base = (ci * GATE_SNR_IDX.len() + si) * per;
            let mut acc = CerAccum::default();
            let (mut f, mut t) = (0usize, 0usize);
            for r in &results[base..base + per] {
                acc.errors += r.errors;
                acc.ref_len += r.ref_len;
                f += r.found;
                t += r.total;
            }
            cells.push(GateCell {
                cond: cond_name(cond).to_string(),
                snr_db: BENCH_SNRS[snr_idx],
                cer: acc.cer(),
                call_acc: if t == 0 { 0.0 } else { f as f64 / t as f64 },
            });
        }
    }
    let sil_min: f64 = silence.iter().map(|r| r.audio_s).sum::<f64>() / 60.0;
    let sil_chars: u64 = silence.iter().map(|r| r.false_chars).sum();
    Ok(GateFile {
        suite: "gate-v1".to_string(),
        decoder: decoder.to_string(),
        cells,
        false_chars_per_min: sil_chars as f64 / sil_min.max(1e-9),
    })
}

/// Compare a measurement with the baseline; returns (errors, warnings, table lines).
fn compare(base: &GateFile, now: &GateFile) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut errors, mut warnings, mut table) = (Vec::new(), Vec::new(), Vec::new());
    table.push("| cond | SNR | CER base | CER now | call base | call now | status |".to_string());
    table.push("|---|---:|---:|---:|---:|---:|---|".to_string());
    for n in &now.cells {
        let key = format!("{} @ {:+.0} dB", n.cond, n.snr_db);
        let Some(b) = base
            .cells
            .iter()
            .find(|b| b.cond == n.cond && (b.snr_db - n.snr_db).abs() < 1e-9)
        else {
            errors.push(format!("baseline has no cell for {key}"));
            continue;
        };
        let mut status = "ok".to_string();
        if n.cer > b.cer + CER_TOL {
            status = "FAIL cer".to_string();
            errors.push(format!(
                "{key}: cer {:.4} > baseline {:.4} + {CER_TOL}",
                n.cer, b.cer
            ));
        }
        if n.call_acc < b.call_acc - CALL_TOL {
            status = "FAIL call_acc".to_string();
            errors.push(format!(
                "{key}: call_acc {:.4} < baseline {:.4} - {CALL_TOL}",
                n.call_acc, b.call_acc
            ));
        }
        if status == "ok" && (n.cer < b.cer - IMPROVED || n.call_acc > b.call_acc + IMPROVED) {
            status = "improved".to_string();
            warnings.push(format!(
                "{key}: improved by more than {IMPROVED} — baseline is outdated"
            ));
        }
        table.push(format!(
            "| {} | {:+.0} | {:.3} | {:.3} | {:.3} | {:.3} | {status} |",
            n.cond, n.snr_db, b.cer, n.cer, b.call_acc, n.call_acc
        ));
    }
    for b in &base.cells {
        if !now
            .cells
            .iter()
            .any(|n| n.cond == b.cond && (n.snr_db - b.snr_db).abs() < 1e-9)
        {
            errors.push(format!(
                "measurement has no cell for {} @ {:+.0} dB",
                b.cond, b.snr_db
            ));
        }
    }
    if now.false_chars_per_min > base.false_chars_per_min + FALSE_TOL {
        errors.push(format!(
            "false_chars_per_min {:.2} > baseline {:.2} + {FALSE_TOL}",
            now.false_chars_per_min, base.false_chars_per_min
        ));
    }
    (errors, warnings, table)
}

/// Arguments of `gate-compare`.
#[derive(Args)]
pub struct GateCompareArgs {
    /// Gate file of the decoder that must not be worse (e.g. the small model).
    better: PathBuf,
    /// Gate file of the reference decoder (e.g. the classic decoder).
    reference: PathBuf,
    /// Allowed CER excess in every cell.
    #[arg(long, default_value_t = CER_TOL)]
    tolerance: f64,
}

/// Cells where `better` is worse than `reference` by more than `tol` (CER), and cells present in
/// only one of the files.
fn compare_decoders(better: &GateFile, reference: &GateFile, tol: f64) -> Vec<String> {
    let mut problems = Vec::new();
    if better.cells.is_empty() || reference.cells.is_empty() {
        problems.push("a file has no cells: nothing was compared".to_string());
    }
    if better.suite != reference.suite {
        problems.push(format!(
            "different suites: {} vs {}",
            better.suite, reference.suite
        ));
    }
    let find = |f: &GateFile, c: &GateCell| {
        f.cells
            .iter()
            .find(|x| x.cond == c.cond && (x.snr_db - c.snr_db).abs() < 1e-9)
            .cloned()
    };
    for b in &better.cells {
        let key = format!("{} @ {:+.0} dB", b.cond, b.snr_db);
        match find(reference, b) {
            None => problems.push(format!("{key}: missing in {}", reference.decoder)),
            Some(r) if !(b.cer.is_finite() && r.cer.is_finite()) => {
                problems.push(format!("{key}: non-finite CER"));
            }
            Some(r) if b.cer > r.cer + tol => problems.push(format!(
                "{key}: {} cer {:.4} is worse than {} {:.4} (tolerance {tol})",
                better.decoder, b.cer, reference.decoder, r.cer
            )),
            Some(_) => {}
        }
    }
    for r in &reference.cells {
        if find(better, r).is_none() {
            problems.push(format!(
                "{} @ {:+.0} dB: missing in {}",
                r.cond, r.snr_db, better.decoder
            ));
        }
    }
    problems
}

/// Run `gate-compare`: exit code 1 when the first decoder is worse in any cell.
pub fn run_compare(a: &GateCompareArgs) -> Result<()> {
    let read = |p: &PathBuf| -> Result<GateFile> {
        let text = cw_core::limits::read_text_capped(p, cw_core::limits::MAX_TEXT_FILE_BYTES)
            .with_context(|| format!("reading {}", p.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing {}", p.display()))
    };
    let (better, reference) = (read(&a.better)?, read(&a.reference)?);
    if !(a.tolerance.is_finite() && a.tolerance >= 0.0) {
        bail!(
            "--tolerance must be a non-negative number, got {}",
            a.tolerance
        );
    }
    let problems = compare_decoders(&better, &reference, a.tolerance);
    if problems.is_empty() {
        println!(
            "gate-compare: {} is not worse than {} in any of {} cells",
            better.decoder,
            reference.decoder,
            better.cells.len()
        );
        Ok(())
    } else {
        for p in &problems {
            eprintln!("error: {p}");
        }
        bail!("gate-compare: FAIL ({} problems)", problems.len())
    }
}

/// Run the command.
pub fn run(a: &GateArgs) -> Result<()> {
    let resolved = cw_cli::engine_args::resolve_decoder(&a.decoder, a.model.as_deref())?;
    let (kind, name) = (resolved.kind.clone(), resolved.label());
    let threads = a
        .threads
        .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(1);
    // read the baseline first: a wrong decoder is found before the long measurement
    let base: Option<GateFile> = if a.update {
        None
    } else {
        let text =
            cw_core::limits::read_text_capped(&a.baseline, cw_core::limits::MAX_TEXT_FILE_BYTES)
                .with_context(|| format!("reading baseline {}", a.baseline.display()))?;
        let base: GateFile = serde_json::from_str(&text)
            .with_context(|| format!("parsing baseline {}", a.baseline.display()))?;
        if base.suite != "gate-v1" || base.decoder != name {
            bail!(
                "baseline is for suite '{}' / decoder '{}', measurement is 'gate-v1' / '{}'",
                base.suite,
                base.decoder,
                name
            );
        }
        Some(base)
    };
    let now = measure(&kind, &name, threads)?;
    if a.update {
        std::fs::write(&a.baseline, serde_json::to_string_pretty(&now)?)
            .with_context(|| format!("writing {}", a.baseline.display()))?;
        println!("baseline written to {}", a.baseline.display());
        return Ok(());
    }
    let base = base.context("baseline missing")?;
    let (errors, warnings, table) = compare(&base, &now);
    for l in &table {
        println!("{l}");
    }
    println!(
        "false chars/min: {:.2} (baseline {:.2})",
        now.false_chars_per_min, base.false_chars_per_min
    );
    for w in &warnings {
        println!("warning: {w}");
    }
    if errors.is_empty() {
        println!("gate: PASS");
        Ok(())
    } else {
        for e in &errors {
            eprintln!("error: {e}");
        }
        bail!("gate: FAIL ({} problems)", errors.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(cer: f64, call: f64, fc: f64) -> GateFile {
        GateFile {
            suite: "gate-v1".into(),
            decoder: "classic".into(),
            cells: vec![GateCell {
                cond: "awgn".into(),
                snr_db: 0.0,
                cer,
                call_acc: call,
            }],
            false_chars_per_min: fc,
        }
    }

    #[test]
    fn compare_decoders_ignores_nothing_it_is_told_about_in_the_task() {
        // the task names the CER only; call_acc and false chars/min are a QUESTIONS item
        let mut worse_calls = file(0.10, 0.10, 99.0);
        worse_calls.cells[0].call_acc = 0.0;
        assert!(compare_decoders(&worse_calls, &file(0.10, 0.9, 0.0), 0.02).is_empty());
    }

    #[test]
    fn decoder_comparison_allows_the_tolerance_and_names_the_cell() {
        let reference = file(0.10, 0.9, 0.0);
        assert!(compare_decoders(&file(0.11, 0.9, 0.0), &reference, 0.02).is_empty());
        assert!(compare_decoders(&file(0.02, 0.9, 0.0), &reference, 0.02).is_empty());
        let bad = compare_decoders(&file(0.15, 0.9, 0.0), &reference, 0.02);
        assert_eq!(bad.len(), 1);
        assert!(
            bad[0].contains("awgn @ +0 dB") && bad[0].contains("worse"),
            "{bad:?}"
        );
        // a cell on one side only, and a non-finite CER, are problems too
        let mut other = file(0.1, 0.9, 0.0);
        other.cells[0].snr_db = 6.0;
        assert_eq!(compare_decoders(&other, &reference, 0.02).len(), 2);
        assert_eq!(
            compare_decoders(&file(f64::NAN, 0.9, 0.0), &reference, 0.02).len(),
            1
        );
    }

    #[test]
    fn files_without_cells_do_not_pass_the_comparison() {
        let mut empty = file(0.1, 0.9, 0.0);
        empty.cells.clear();
        assert_eq!(compare_decoders(&empty, &empty, 0.02).len(), 1);
        assert!(!compare_decoders(&file(0.1, 0.9, 0.0), &empty, 0.02).is_empty());
    }

    #[test]
    fn rules_cer_call_and_false_chars() {
        let base = file(0.10, 0.90, 0.0);
        assert!(compare(&base, &file(0.12, 0.88, 1.0)).0.is_empty()); // inside tolerances
        assert_eq!(compare(&base, &file(0.13, 0.90, 0.0)).0.len(), 1); // cer
        assert_eq!(compare(&base, &file(0.10, 0.85, 0.0)).0.len(), 1); // call_acc
        assert_eq!(compare(&base, &file(0.10, 0.90, 1.5)).0.len(), 1); // false chars
        let (e, w, _) = compare(&base, &file(0.02, 0.90, 0.0));
        assert!(e.is_empty() && w.len() == 1); // improvement: warning only
    }
}
