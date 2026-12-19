//! `cw-cli bench --suite real:DIR`: the decoder on extracted real segments (T7.3).

use crate::cmd_bench::{decode_scenario_chars, git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::chars_to_string;
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, callsign_hits, CerAccum};
use cw_engine::wav::read_wav;
use cw_engine::{DecoderKind, Mode};
use cw_sim::scenario::Labels;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Bootstrap replicates (SPEC §11).
const REPS: u32 = 2000;
/// `level` bins of the report (T7.3): < 4, 4–6, 6–8, > 8, and segments without a level.
const BINS: [&str; 5] = ["< 4", "4–6", "6–8", "> 8", "brak"];

/// Bin of a segment's `level`.
pub(crate) fn level_bin(level: Option<f64>) -> usize {
    match level {
        None => 4,
        Some(l) if l < 4.0 => 0,
        Some(l) if l < 6.0 => 1,
        Some(l) if l < 8.0 => 2,
        Some(_) => 3,
    }
}

#[derive(Default, Clone)]
struct SegResult {
    errors: u64,
    ref_len: u64,
    ns_errors: u64,
    ns_ref_len: u64,
    found: u64,
    total: u64,
    bin: usize,
    /// Segment file name, reference and decoded text (`--dump-clips`).
    texts: Option<(String, String, String)>,
}

/// The segment files `seg-*.json` of `dir` with their WAVs, in name order.
fn segments(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "json")
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("seg-"))
        })
        .collect();
    v.sort();
    Ok(v)
}

fn run_segment(
    json_path: &Path,
    decoder: &DecoderKind,
    single: bool,
    dump: bool,
) -> Result<SegResult> {
    let text = cw_core::limits::read_text_capped(json_path, cw_core::limits::MAX_TEXT_FILE_BYTES)
        .with_context(|| format!("reading {}", json_path.display()))?;
    let labels: Labels =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", json_path.display()))?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let level = v["real"]["level"].as_f64();
    let wav = json_path.with_extension("wav");
    let (audio, rate) = read_wav(&wav).with_context(|| format!("reading {}", wav.display()))?;
    if rate != 8000 {
        bail!(
            "{}: {rate} Hz, expected 8000 (from ann-extract)",
            wav.display()
        );
    }
    // `--auto-tune`: the detector finds the signal near the annotated tone (Single mode)
    let freq_hz = labels.scenario.primary.tx.freq_hz;
    let mode = if single {
        Mode::Single {
            target_hz: freq_hz,
            capture_hz: 100.0,
        }
    } else {
        Mode::Fixed { freq_hz }
    };
    let (chars, _) = decode_scenario_chars(&audio, mode, decoder, None)?;
    let hyp = chars_to_string(&chars);
    let mut acc = CerAccum::default();
    acc.add(&labels.text, &hyp);
    let mut ns = CerAccum::default();
    ns.add_no_space(&labels.text, &hyp);
    let (found, total) = callsign_hits(&labels.scenario.callsigns, &hyp);
    Ok(SegResult {
        errors: acc.errors,
        ref_len: acc.ref_len,
        ns_errors: ns.errors,
        ns_ref_len: ns.ref_len,
        found: found as u64,
        total: total as u64,
        bin: level_bin(level),
        texts: dump.then(|| {
            let name = json_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (name, labels.text.clone(), hyp.clone())
        }),
    })
}

fn ratio(n: u64, d: u64) -> f64 {
    n as f64 / d.max(1) as f64
}

/// Runs the real-recording suite of `dir`.
pub(crate) fn run(
    a: &BenchArgs,
    dir: &Path,
    kind: &DecoderKind,
    decoder_name: &str,
    threads: usize,
) -> Result<()> {
    let files = segments(dir)?;
    if files.is_empty() {
        bail!(
            "no seg-*.json in {} (extracted segments are expected)",
            dir.display()
        );
    }
    let res = parallel(files.len(), threads, |i| {
        run_segment(&files[i], kind, a.auto_tune, a.dump_clips.is_some())
    })?;
    let mut rows = Vec::new();
    let mut by_level = Vec::new();
    let mut rng = Rng::from_seed(mix(0x7EA1_B007));
    for (b, name) in std::iter::once((usize::MAX, "all")).chain(BINS.iter().copied().enumerate()) {
        let r: Vec<&SegResult> = res
            .iter()
            .filter(|x| b == usize::MAX || x.bin == b)
            .collect();
        if r.is_empty() && b != usize::MAX {
            continue;
        }
        let sum = |f: fn(&SegResult) -> u64| -> u64 { r.iter().map(|x| f(x)).sum() };
        let col = |f: fn(&SegResult) -> u64| -> Vec<u64> { r.iter().map(|x| f(x)).collect() };
        let (e, n) = (sum(|x| x.errors), sum(|x| x.ref_len));
        let (ne, nn) = (sum(|x| x.ns_errors), sum(|x| x.ns_ref_len));
        let (f, t) = (sum(|x| x.found), sum(|x| x.total));
        let ci = bootstrap_ratio_ci(
            &col(|x| x.errors),
            &col(|x| x.ref_len),
            REPS,
            &mut rng.fork(b as u64),
        );
        let entry = json!({
            "level": name, "segments": r.len(), "cer": ratio(e, n), "cer_ci": [ci.0, ci.1],
            "cer_nospace": ratio(ne, nn), "errors": e, "ref_tokens": n,
            "calls_found": f, "calls_total": t, "call_acc": (t > 0).then(|| ratio(f, t)),
        });
        rows.push(format!(
            "| {name} | {} | {} [{}–{}] | {} | {} |",
            r.len(),
            pct(ratio(e, n)),
            pct(ci.0),
            pct(ci.1),
            pct(ratio(ne, nn)),
            if t == 0 {
                "–".to_string()
            } else {
                format!("{} ({f}/{t})", pct(ratio(f, t)))
            }
        ));
        by_level.push(entry);
        rng = rng.fork(1);
    }
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "mode": if a.auto_tune { "single" } else { "fixed" },
        "segments": res.len(),
        "git_commit": git_commit(), "bootstrap": { "reps": REPS, "level": 0.95, "unit": "segment" },
        "by_level": by_level,
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let rows: Vec<serde_json::Value> = res
            .iter()
            .filter_map(|r| r.texts.as_ref())
            .map(|(f, r, h)| json!({ "segment": f, "reference": r, "decoded": h }))
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&rows)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if a.no_comfort_noise {
        println!("(comfort noise off)");
    }
    println!(
        "\n{} ({} segments, {decoder_name})\n\n| level | segments | CER % [95% CI] | CER no-space % | callsign acc % |\n|---|---:|---|---:|---:|",
        a.suite,
        res.len()
    );
    for r in rows {
        println!("{r}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_bins() {
        assert_eq!(level_bin(Some(3.99)), 0);
        assert_eq!(level_bin(Some(4.0)), 1);
        assert_eq!(level_bin(Some(6.0)), 2);
        assert_eq!(level_bin(Some(7.99)), 2);
        assert_eq!(level_bin(Some(8.0)), 3);
        assert_eq!(level_bin(None), 4);
    }
}
