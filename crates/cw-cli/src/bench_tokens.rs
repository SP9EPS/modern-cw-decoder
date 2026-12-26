//! `cw-cli bench --suite tokens-v1` (T21.3b): sensitivity per rare token.
//!
//! The decoder runs in `Fixed` mode on the station's tone. The reference and the decoded text
//! are aligned by a minimal edit alignment (`matched_tokens`); the sensitivity of a token is the
//! share of its occurrences in the reference that the alignment pairs with the same token. The
//! measures are computed from strings (`measure_tokens`), so they are deterministic and testable
//! on hand-made text. With `--context` the decoded text is the one the display shows in the end ([`crate::bench_shown`]).

use crate::bench_pileup::{decode_observed, Observed, PRIMARY_TOL_HZ};
use crate::bench_shown::Shown;
use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, normalize_for_scoring, CerAccum};
use cw_core::token::token_str;
use cw_engine::{DecoderKind, Mode};
use cw_sim::tokens::{
    tokens_cells, tokens_clip, TokensCell, TOKENS_CLIPS, TOKENS_IDS, TOKENS_PER_CLIP, TOKENS_SEED,
};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// Number of rare tokens.
const NT: usize = TOKENS_IDS.len();

/// Minimal edit alignment (Levenshtein, ties: match, substitution, deletion, insertion) of two
/// token strings; `result[i]` is true when reference token `i` is paired with an equal token.
pub(crate) fn matched_tokens(r: &[u8], h: &[u8]) -> Vec<bool> {
    let (n, m) = (r.len(), h.len());
    let w = m + 1;
    let mut d = vec![0u32; (n + 1) * w];
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j as u32;
    }
    for i in 1..=n {
        d[i * w] = i as u32;
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + u32::from(r[i - 1] != h[j - 1]);
            d[i * w + j] = sub.min(d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1);
        }
    }
    let mut matched = vec![false; n];
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let cur = d[i * w + j];
        if i > 0 && j > 0 && r[i - 1] == h[j - 1] && cur == d[(i - 1) * w + j - 1] {
            matched[i - 1] = true;
            i -= 1;
            j -= 1;
        } else if i > 0 && j > 0 && cur == d[(i - 1) * w + j - 1] + 1 {
            i -= 1;
            j -= 1;
        } else if i > 0 && cur == d[(i - 1) * w + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    matched
}

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TokensMeasure {
    pub(crate) clips: u64,
    /// Occurrences of every rare token in the reference, and how many were paired.
    pub(crate) occ: [u64; NT],
    pub(crate) hit: [u64; NT],
    /// Reference characters (without spaces) and the edit distance without spaces.
    pub(crate) ref_chars: u64,
    pub(crate) err_nospace: u64,
}

impl TokensMeasure {
    /// Adds the counters of another measure.
    pub(crate) fn add(&mut self, o: &TokensMeasure) {
        self.clips += o.clips;
        for k in 0..NT {
            self.occ[k] += o.occ[k];
            self.hit[k] += o.hit[k];
        }
        self.ref_chars += o.ref_chars;
        self.err_nospace += o.err_nospace;
    }

    /// JSON of the per-token counters and sensitivities (`null` without occurrences).
    pub(crate) fn tokens_json(&self) -> Vec<serde_json::Value> {
        (0..NT)
            .map(|k| {
                json!({
                    "token": token_str(TOKENS_IDS[k]), "id": TOKENS_IDS[k],
                    "occurrences": self.occ[k], "matched": self.hit[k],
                    "sensitivity": (self.occ[k] > 0).then(|| self.hit[k] as f64 / self.occ[k] as f64),
                })
            })
            .collect()
    }
}

/// Score one clip from the reference and the decoded text.
pub(crate) fn measure_tokens(reference: &str, decoded: &str) -> TokensMeasure {
    let r = normalize_for_scoring(reference);
    let h = normalize_for_scoring(decoded);
    let matched = matched_tokens(&r, &h);
    let mut m = TokensMeasure {
        clips: 1,
        ..TokensMeasure::default()
    };
    for (i, &t) in r.iter().enumerate() {
        if let Some(k) = TOKENS_IDS.iter().position(|&x| x == t) {
            m.occ[k] += 1;
            m.hit[k] += u64::from(matched[i]);
        }
    }
    let mut cer = CerAccum::default();
    cer.add_no_space(reference, decoded);
    m.ref_chars = cer.ref_len;
    m.err_nospace = cer.errors;
    m
}

/// (measure, reference, decoded text, audio seconds, decode seconds) of one clip.
type ClipResult = (TokensMeasure, String, String, f64, f64);

/// Runs one clip; the number is that of its second readings.
fn run_clip(
    cell: &TokensCell,
    clip: u32,
    decoder: &DecoderKind,
    shown: Option<&Shown>,
) -> Result<(ClipResult, u64)> {
    let (sc, audio, labels) = tokens_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let mode = Mode::Fixed { freq_hz: freq };
    let (obs, dt, second) = match shown {
        Some(s) => {
            let c = s.decode(&audio, mode, decoder)?;
            (c.obs, c.seconds, c.second)
        }
        None => {
            let (obs, dt) = decode_observed(&audio, mode, decoder, None)?;
            (obs, dt, 0)
        }
    };
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - freq).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars: Vec<DecodedChar> = prim.iter().map(|o| o.ch.clone()).collect();
    let text = chars_to_string(&chars);
    let m = measure_tokens(&sc.primary.text, &text);
    let clip = (m, sc.primary.text.clone(), text, labels.duration_s, dt);
    Ok((clip, second))
}

/// Per-token counters and bootstrap interval (resampling clips) of a group of clip results.
fn group_json(rs: &[&ClipResult], salt: u64) -> serde_json::Value {
    let mut sum = TokensMeasure::default();
    for r in rs {
        sum.add(&r.0);
    }
    let mut toks = sum.tokens_json();
    for (k, t) in toks.iter_mut().enumerate() {
        let num: Vec<u64> = rs.iter().map(|r| r.0.hit[k]).collect();
        let den: Vec<u64> = rs.iter().map(|r| r.0.occ[k]).collect();
        let mut rng = Rng::from_seed(mix(TOKENS_SEED ^ 0xB007)).fork(salt * 100 + k as u64);
        let ci = bootstrap_ratio_ci(&num, &den, REPS, &mut rng);
        t["ci"] = json!([ci.0, ci.1]);
    }
    json!({
        "clips": sum.clips, "tokens": toks,
        "cer_no_space": sum.err_nospace as f64 / sum.ref_chars.max(1) as f64,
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
    if a.tune || a.auto_tune || a.conds.is_some() {
        bail!("--tune, --auto-tune and --conds do not apply to tokens-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to tokens-v1 (mode defaults)");
    }
    if clips < TOKENS_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {TOKENS_CLIPS} (use --clips {TOKENS_CLIPS})"
        );
    }
    let cells = tokens_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let shown = Shown::new(a, kind)?;
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind, shown.as_ref())
    })?;
    let second: u64 = results.iter().map(|r| r.1).sum();
    let results: Vec<_> = results.into_iter().map(|r| r.0).collect();
    let cell_results = |ci: usize| -> Vec<&ClipResult> {
        results[ci * clips as usize..(ci + 1) * clips as usize]
            .iter()
            .collect()
    };
    let mut out_cells = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let mut j = group_json(&cell_results(ci), c.id);
        j["id"] = json!(c.id);
        j["name"] = json!(c.name);
        j["key"] = json!(c.key.name());
        j["wpm"] = json!(c.wpm);
        j["snr_db"] = json!(c.snr_db);
        out_cells.push(j);
    }
    // pooled over the cells of one SNR (the plan's thresholds are stated per SNR) and overall
    let mut by_snr = Vec::new();
    for (si, snr) in cw_sim::tokens::TOKENS_SNRS_DB.iter().enumerate() {
        let rs: Vec<_> = cells
            .iter()
            .enumerate()
            .filter(|(_, c)| (c.snr_db - snr).abs() < 1e-9)
            .flat_map(|(ci, _)| cell_results(ci))
            .collect();
        let mut j = group_json(&rs, 100 + si as u64);
        j["snr_db"] = json!(snr);
        by_snr.push(j);
    }
    let all: Vec<_> = results.iter().collect();
    let total = group_json(&all, 200);
    let audio_total: f64 = results.iter().map(|r| r.3).sum();
    let decode_total: f64 = results.iter().map(|r| r.4).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "occurrences_per_token_per_clip": TOKENS_PER_CLIP,
        "clip_start": a.clip_start, "seed": TOKENS_SEED, "mode": "fixed",
        "primary_tol_hz": PRIMARY_TOL_HZ, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total, "by_snr": by_snr, "cells": out_cells,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(s) = &shown {
        result["context"] = s.json(second);
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let dump: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .map(|(&(ci, k), r)| {
                json!({ "cell": cells[ci].name, "clip": a.clip_start + k, "reference": r.1, "decoded": r.2 })
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&dump)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    // table: one row per token, columns: the SNR pools, then the cells
    let cell_of = |j: &serde_json::Value, k: usize| -> String {
        let t = &j["tokens"][k];
        match t["sensitivity"].as_f64() {
            Some(s) => format!(
                "{} [{}–{}]",
                pct(s),
                pct(t["ci"][0].as_f64().unwrap_or(f64::NAN)),
                pct(t["ci"][1].as_f64().unwrap_or(f64::NAN))
            ),
            None => "-".to_string(),
        }
    };
    let mut head = String::from("| token |");
    let mut sep = String::from("|---|");
    for s in &by_snr {
        head += &format!(" all {:+} dB |", s["snr_db"].as_f64().unwrap_or(0.0));
        sep += "---:|";
    }
    for c in &cells {
        head += &format!(" {} |", c.name);
        sep += "---:|";
    }
    println!("\nSensitivity per token, % [95% CI over clips]\n{head}\n{sep}");
    for (k, &id) in TOKENS_IDS.iter().enumerate() {
        let mut row = format!("| {} |", token_str(id).unwrap_or("?"));
        for s in &by_snr {
            row += &format!(" {} |", cell_of(s, k));
        }
        for c in &out_cells {
            row += &format!(" {} |", cell_of(c, k));
        }
        println!("{row}");
    }
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(t: &str) -> usize {
        TOKENS_IDS
            .iter()
            .position(|&i| token_str(i) == Some(t))
            .expect("token")
    }

    #[test]
    fn a_perfect_decode_pairs_every_occurrence() {
        let t = "HE, IS <SK> OK<ERR> OKAY";
        let m = measure_tokens(t, t);
        assert_eq!(m.occ.iter().sum::<u64>(), 3);
        assert_eq!(m.hit, m.occ);
        assert_eq!(
            (m.occ[idx(",")], m.occ[idx("<SK>")], m.occ[idx("<ERR>")]),
            (1, 1, 1)
        );
        assert_eq!(m.err_nospace, 0);
    }

    #[test]
    fn a_misread_or_lost_token_is_not_paired() {
        // `,` read as `.`, `<AS>` lost, `<KN>` kept
        let m = measure_tokens("HE, IS <AS> OK <KN>", "HE. IS OK <KN>");
        assert_eq!((m.occ[idx(",")], m.hit[idx(",")]), (1, 0));
        assert_eq!((m.occ[idx("<AS>")], m.hit[idx("<AS>")]), (1, 0));
        assert_eq!((m.occ[idx("<KN>")], m.hit[idx("<KN>")]), (1, 1));
        assert_eq!(m.occ[idx(".")], 0);
    }

    #[test]
    fn a_token_read_at_the_wrong_place_is_not_paired_when_the_alignment_pairs_others() {
        // the decoder wrote `?` where `=` is and `=` nowhere
        let m = measure_tokens("A = B", "A ? B");
        assert_eq!((m.occ[idx("=")], m.hit[idx("=")]), (1, 0));
        assert_eq!(m.hit[idx("?")], 0);
    }

    #[test]
    fn the_alignment_pairs_equal_tokens_and_ties_prefer_matches() {
        let r = normalize_for_scoring("AB");
        let h = normalize_for_scoring("AAB");
        let m = matched_tokens(&r, &h);
        assert_eq!(m, vec![true, true]);
        assert!(matched_tokens(&[], &h).is_empty());
    }

    #[test]
    fn the_json_sensitivity_follows_the_counters() {
        let mut m = measure_tokens("A, B,", "A, B");
        m.add(&measure_tokens("C, D,", "C, D,"));
        let j = m.tokens_json();
        let k = idx(",");
        assert_eq!(j[k]["occurrences"], 4);
        assert!((j[k]["sensitivity"].as_f64().unwrap_or(-1.0) - 0.75).abs() < 1e-12);
        assert!(j[idx("/")]["sensitivity"].is_null());
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = tokens_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "machine-28wpm+10")
            .expect("cell");
        let (a, again) = run_clip(c, 0, &DecoderKind::Classic, None).expect("clip");
        let (b, _) = run_clip(c, 0, &DecoderKind::Classic, None).expect("clip");
        assert_eq!(again, 0);
        assert_eq!((&a.0, &a.2), (&b.0, &b.2));
        assert_eq!(a.0.occ.iter().sum::<u64>(), (NT * TOKENS_PER_CLIP) as u64);
        assert!(a.3 > 30.0);
    }
}
