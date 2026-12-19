//! `cw-cli bench --suite gap-v1` (T21.18): are the word gaps of 3.5 to 7 dits kept?
//!
//! The decoder runs in `Fixed` mode on the station's tone. The decoded text is aligned with the
//! reference by the minimal edit alignment of `glue-v1` (`align_gaps`), which gives, per
//! reference word gap, whether a space was decoded at the right place, and the spaces inserted
//! inside a reference word. Per cell and pooled: CER (spaces counted), CER without spaces, the
//! share of reference word gaps lost, and false gaps per 100 characters (characters that are not
//! spaces, as in `glue-v1`). The measures are computed from strings (`measure_gap`), so they are
//! deterministic and testable on hand-made text.

use crate::bench_glue::align_gaps;
use crate::bench_pileup::{decode_observed, Observed, PRIMARY_TOL_HZ};
use crate::cmd_bench::{git_commit, parallel, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, CerAccum};
use cw_engine::{DecoderKind, Mode};
use cw_sim::gap::{gap_cells, gap_clip, GapCell, GAP_CLIPS, GAP_SEED};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GapMeasure {
    pub(crate) clips: u64,
    /// Reference word gaps and how many were found (a space decoded at the right place).
    pub(crate) gaps: u64,
    pub(crate) found: u64,
    /// Spaces inserted inside a reference word.
    pub(crate) false_gaps: u64,
    /// Reference characters that are not spaces.
    pub(crate) ref_chars: u64,
    /// Edit distance without spaces.
    pub(crate) err_nospace: u64,
    /// Edit distance with spaces and the reference length with spaces.
    pub(crate) err_all: u64,
    pub(crate) ref_all: u64,
}

impl GapMeasure {
    /// Adds the counters of another measure.
    pub(crate) fn add(&mut self, o: &GapMeasure) {
        self.clips += o.clips;
        self.gaps += o.gaps;
        self.found += o.found;
        self.false_gaps += o.false_gaps;
        self.ref_chars += o.ref_chars;
        self.err_nospace += o.err_nospace;
        self.err_all += o.err_all;
        self.ref_all += o.ref_all;
    }

    /// Reference word gaps that were lost.
    pub(crate) fn lost(&self) -> u64 {
        self.gaps - self.found
    }

    /// Share of reference word gaps lost (`None` without gaps).
    pub(crate) fn lost_rate(&self) -> Option<f64> {
        (self.gaps > 0).then(|| self.lost() as f64 / self.gaps as f64)
    }

    /// False gaps per 100 reference characters.
    pub(crate) fn false_per_100(&self) -> f64 {
        100.0 * self.false_gaps as f64 / self.ref_chars.max(1) as f64
    }

    /// CER without spaces.
    pub(crate) fn cer_no_space(&self) -> f64 {
        self.err_nospace as f64 / self.ref_chars.max(1) as f64
    }

    /// CER with spaces.
    pub(crate) fn cer(&self) -> f64 {
        self.err_all as f64 / self.ref_all.max(1) as f64
    }

    /// JSON of the counters and the four rates (`lost_gap_rate` is `null` without gaps).
    pub(crate) fn to_json(&self) -> serde_json::Value {
        json!({
            "clips": self.clips,
            "gaps": self.gaps, "gaps_found": self.found, "gaps_lost": self.lost(),
            "lost_gap_rate": self.lost_rate(),
            "false_gaps": self.false_gaps, "ref_chars": self.ref_chars,
            "false_gaps_per_100_chars": self.false_per_100(),
            "err_no_space": self.err_nospace, "cer_no_space": self.cer_no_space(),
            "err_all": self.err_all, "ref_all": self.ref_all, "cer": self.cer(),
        })
    }
}

/// Score one clip from the reference text and the decoded text.
pub(crate) fn measure_gap(reference: &str, decoded: &str) -> GapMeasure {
    let al = align_gaps(reference, decoded);
    let mut cer = CerAccum::default();
    cer.add(reference, decoded);
    let mut ns = CerAccum::default();
    ns.add_no_space(reference, decoded);
    GapMeasure {
        clips: 1,
        gaps: al.gaps.len() as u64,
        found: al.gaps.iter().filter(|g| g.found).count() as u64,
        false_gaps: al.false_gaps,
        ref_chars: ns.ref_len,
        err_nospace: ns.errors,
        err_all: cer.errors,
        ref_all: cer.ref_len,
    }
}

/// (measure, reference, decoded text, audio seconds, decode seconds) of one clip.
fn run_clip(
    cell: &GapCell,
    clip: u32,
    decoder: &DecoderKind,
) -> Result<(GapMeasure, String, String, f64, f64)> {
    let (sc, audio, labels) = gap_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let (obs, dt) = decode_observed(&audio, Mode::Fixed { freq_hz: freq }, decoder, None)?;
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - freq).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars: Vec<DecodedChar> = prim.iter().map(|o| o.ch.clone()).collect();
    let text = chars_to_string(&chars);
    let m = measure_gap(&sc.primary.text, &text);
    Ok((m, sc.primary.text.clone(), text, labels.duration_s, dt))
}

fn bucket(v: &mut Vec<(String, GapMeasure)>, key: String) -> &mut GapMeasure {
    if let Some(p) = v.iter().position(|(k, _)| *k == key) {
        &mut v[p].1
    } else {
        v.push((key, GapMeasure::default()));
        let last = v.len() - 1;
        &mut v[last].1
    }
}

fn group(v: &[(String, GapMeasure)]) -> Vec<serde_json::Value> {
    v.iter()
        .map(|(k, m)| {
            let mut j = m.to_json();
            j["key"] = json!(k);
            j
        })
        .collect()
}

fn pct2(v: Option<f64>) -> String {
    v.map_or("-".to_string(), |x| format!("{:.1}", 100.0 * x))
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune || a.auto_tune || a.conds.is_some() {
        bail!("--context, --tune, --auto-tune and --conds do not apply to gap-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to gap-v1 (mode defaults)");
    }
    if clips < GAP_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {GAP_CLIPS} (use --clips {GAP_CLIPS})"
        );
    }
    let cells = gap_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind)
    })?;
    let mut out_cells = Vec::new();
    let mut total = GapMeasure::default();
    let mut by_gap: Vec<(String, GapMeasure)> = Vec::new();
    let mut by_gap_key: Vec<(String, GapMeasure)> = Vec::new();
    let mut by_wpm: Vec<(String, GapMeasure)> = Vec::new();
    let mut by_snr: Vec<(String, GapMeasure)> = Vec::new();
    let mut by_key: Vec<(String, GapMeasure)> = Vec::new();
    let mut by_gap_wpm_key: Vec<(String, GapMeasure)> = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let mut sum = GapMeasure::default();
        for x in r {
            sum.add(&x.0);
        }
        let num: Vec<u64> = r.iter().map(|x| x.0.lost()).collect();
        let den: Vec<u64> = r.iter().map(|x| x.0.gaps).collect();
        let mut rng = Rng::from_seed(mix(GAP_SEED ^ 0xB007)).fork(c.id);
        let ci95 = bootstrap_ratio_ci(&num, &den, REPS, &mut rng);
        let mut cj = sum.to_json();
        cj["id"] = json!(c.id);
        cj["name"] = json!(c.name);
        cj["word_gap"] = json!(c.word_gap);
        cj["wpm"] = json!(c.wpm);
        cj["snr_db"] = json!(c.snr_db);
        cj["keying"] = json!(c.key.name());
        cj["lost_gap_rate_ci"] = json!([ci95.0, ci95.1]);
        out_cells.push(cj);
        total.add(&sum);
        let g = format!("{:.1}", c.word_gap);
        bucket(&mut by_gap, g.clone()).add(&sum);
        bucket(&mut by_gap_key, format!("{g}|{}", c.key.name())).add(&sum);
        bucket(
            &mut by_gap_wpm_key,
            format!("{g}|{:.0}|{}", c.wpm, c.key.name()),
        )
        .add(&sum);
        bucket(&mut by_wpm, format!("{:.0}", c.wpm)).add(&sum);
        bucket(&mut by_snr, format!("{:+.0}", c.snr_db)).add(&sum);
        bucket(&mut by_key, c.key.name().to_string()).add(&sum);
        rows.push(format!(
            "| {} | {} [{}–{}] | {:.2} | {:.2} | {:.2} |",
            c.name,
            pct2(sum.lost_rate()),
            pct2(Some(ci95.0)),
            pct2(Some(ci95.1)),
            sum.false_per_100(),
            100.0 * sum.cer(),
            100.0 * sum.cer_no_space(),
        ));
    }
    let audio_total: f64 = results.iter().map(|r| r.3).sum();
    let decode_total: f64 = results.iter().map(|r| r.4).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": GAP_SEED, "mode": "fixed",
        "primary_tol_hz": PRIMARY_TOL_HZ, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total.to_json(),
        "by_word_gap": group(&by_gap), "by_word_gap_keying": group(&by_gap_key),
        "by_wpm": group(&by_wpm), "by_snr": group(&by_snr), "by_keying": group(&by_key),
        "by_word_gap_wpm_keying": group(&by_gap_wpm_key),
        "cells": out_cells,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let dump: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .filter(|(&(ci, _), _)| {
                a.dump_cell
                    .as_ref()
                    .is_none_or(|f| cells[ci].name.contains(f.as_str()))
            })
            .map(|(&(ci, k), r)| {
                json!({ "cell": cells[ci].name, "clip": a.clip_start + k, "reference": r.1, "decoded": r.2 })
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&dump)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| word gap | keying | lost gaps % | false gaps / 100 chars | CER % | CER no spaces % |\n|---|---|---:|---:|---:|---:|"
    );
    for (k, m) in &by_gap_key {
        let (g, key) = k.split_once('|').unwrap_or((k, ""));
        println!(
            "| {g} | {key} | {} | {:.2} | {:.2} | {:.2} |",
            pct2(m.lost_rate()),
            m.false_per_100(),
            100.0 * m.cer(),
            100.0 * m.cer_no_space()
        );
    }
    println!(
        "pooled: lost gaps {} %, false gaps / 100 chars {:.2}, CER {:.2} %, CER no spaces {:.2} %",
        pct2(total.lost_rate()),
        total.false_per_100(),
        100.0 * total.cer(),
        100.0 * total.cer_no_space()
    );
    println!(
        "\n| cell | lost gaps % [95% CI] | false gaps / 100 chars | CER % | CER no spaces % |\n|---|---|---:|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_gaps_are_counted_and_cer_without_spaces_ignores_them() {
        let m = measure_gap("CQ TEST DL1ABC", "CQTEST DL1ABC");
        assert_eq!((m.gaps, m.found, m.lost()), (2, 1, 1));
        assert_eq!((m.false_gaps, m.err_nospace), (0, 0));
        assert_eq!(m.ref_chars, 12);
        assert_eq!((m.err_all, m.ref_all), (1, 14));
        assert!((m.lost_rate().unwrap_or(-1.0) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_space_inside_a_word_is_a_false_gap_not_a_lost_one() {
        let m = measure_gap("CQ DL1ABC", "CQ DL1 ABC");
        assert_eq!((m.gaps, m.found, m.false_gaps), (1, 1, 1));
        assert!((m.false_per_100() - 100.0 / 8.0).abs() < 1e-9);
        assert_eq!(m.err_nospace, 0);
    }

    #[test]
    fn a_perfect_decode_has_no_errors_and_json_follows_the_counters() {
        let mut m = measure_gap("AB CD EF", "AB CD EF");
        assert_eq!((m.lost(), m.false_gaps, m.err_all), (0, 0, 0));
        m.add(&measure_gap("AB CD EF", "ABCD EF"));
        let j = m.to_json();
        assert!((j["lost_gap_rate"].as_f64().unwrap_or(-1.0) - 0.25).abs() < 1e-12);
        assert_eq!(j["clips"].as_u64(), Some(2));
        assert!(measure_gap("ABC", "ABC").lost_rate().is_none());
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = gap_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "gap7.0-22wpm+10-machine")
            .expect("cell");
        let a = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        let b = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        assert_eq!((&a.0, &a.2), (&b.0, &b.2));
        assert_eq!(a.0.gaps, 9);
        assert!(a.3 > 5.0);
    }
}
