//! `cw-cli bench --suite fist-v1` (T21.21): fused letters and short dahs.
//!
//! The decoder runs in `Fixed` mode on the station's tone, as in `gap-v1`. Per clip: the share of
//! the six reference callsigns found exactly (`call_acc`: a whitespace-separated token of the
//! decoded text equals the callsign), the same share when the spaces of the decoded text are
//! ignored (`call_glued`: the callsign is a substring of the decoded text without spaces; it
//! separates "the call is wrong" from "the word gap is lost"), CER without spaces, and the share
//! of fused boundaries whose two letters were both decoded correctly. A letter is decoded
//! correctly when the minimal edit alignment of the reference and the decoded text, both without
//! spaces, matches it with an equal character ([`matched_ref`]); the same share is given for the
//! ordinary boundaries inside words as a control. The measures come from strings
//! (`measure_fist`), so they are deterministic and testable on hand-made text. Counts of
//! prosign tokens and `<ERR>` in the decoded text are kept for the V8 baseline (`prosign_report.py`).

use crate::bench_pileup::{decode_observed, Observed, PRIMARY_TOL_HZ};
use crate::cmd_bench::{git_commit, parallel, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, CerAccum};
use cw_engine::{DecoderKind, Mode};
use cw_sim::fist::{boundaries, fist_cells, fist_clip, Boundary, FistCell, FIST_CLIPS, FIST_SEED};
use cw_sim::keying::Fuse;
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FistMeasure {
    pub(crate) clips: u64,
    /// Reference callsigns, found as a token of the decoded text, found ignoring spaces.
    pub(crate) calls: u64,
    pub(crate) found: u64,
    pub(crate) glued: u64,
    /// Reference characters that are not spaces, and the edit distance without spaces.
    pub(crate) ref_chars: u64,
    pub(crate) err_nospace: u64,
    /// Fused boundaries inside words and those with both letters decoded correctly.
    pub(crate) fused: u64,
    pub(crate) fused_ok: u64,
    /// Ordinary boundaries inside words and those with both letters decoded correctly.
    pub(crate) plain: u64,
    pub(crate) plain_ok: u64,
    /// `<..>` tokens other than `<ERR>` and `<ERR>` tokens in the decoded text.
    pub(crate) prosigns: u64,
    pub(crate) errs: u64,
    /// Audio seconds.
    pub(crate) audio_s: f64,
}

impl FistMeasure {
    /// Adds the counters of another measure.
    pub(crate) fn add(&mut self, o: &FistMeasure) {
        self.clips += o.clips;
        self.calls += o.calls;
        self.found += o.found;
        self.glued += o.glued;
        self.ref_chars += o.ref_chars;
        self.err_nospace += o.err_nospace;
        self.fused += o.fused;
        self.fused_ok += o.fused_ok;
        self.plain += o.plain;
        self.plain_ok += o.plain_ok;
        self.prosigns += o.prosigns;
        self.errs += o.errs;
        self.audio_s += o.audio_s;
    }

    fn ratio(num: u64, den: u64) -> Option<f64> {
        (den > 0).then_some(num as f64 / den as f64)
    }

    /// Share of reference callsigns found exactly (`None` without calls).
    pub(crate) fn call_acc(&self) -> Option<f64> {
        Self::ratio(self.found, self.calls)
    }

    /// Share of fused boundaries with both letters correct (`None` without fused boundaries).
    pub(crate) fn fused_ok_rate(&self) -> Option<f64> {
        Self::ratio(self.fused_ok, self.fused)
    }

    /// The same for ordinary boundaries inside words.
    pub(crate) fn plain_ok_rate(&self) -> Option<f64> {
        Self::ratio(self.plain_ok, self.plain)
    }

    /// CER without spaces.
    pub(crate) fn cer_no_space(&self) -> f64 {
        self.err_nospace as f64 / self.ref_chars.max(1) as f64
    }

    /// JSON of the counters and the rates (rates without a denominator are `null`).
    pub(crate) fn to_json(&self) -> serde_json::Value {
        json!({
            "clips": self.clips,
            "calls": self.calls, "calls_found": self.found, "call_acc": self.call_acc(),
            "calls_glued": self.glued, "call_glued": Self::ratio(self.glued, self.calls),
            "ref_chars": self.ref_chars, "err_no_space": self.err_nospace,
            "cer_no_space": self.cer_no_space(),
            "fused_boundaries": self.fused, "fused_ok": self.fused_ok,
            "fused_ok_rate": self.fused_ok_rate(),
            "plain_boundaries": self.plain, "plain_ok": self.plain_ok,
            "plain_ok_rate": self.plain_ok_rate(),
            "prosign_tokens": self.prosigns, "err_tokens": self.errs,
            "audio_s": self.audio_s,
        })
    }
}

/// For every reference character, whether the minimal edit alignment with `dec` matches it with
/// an equal character. Ties are resolved towards the diagonal, then a deletion, so the result is
/// deterministic.
pub(crate) fn matched_ref(reference: &[char], dec: &[char]) -> Vec<bool> {
    let (n, m) = (reference.len(), dec.len());
    let w = m + 1;
    let mut d = vec![0u32; (n + 1) * w];
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j as u32;
    }
    for i in 1..=n {
        d[i * w] = i as u32;
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + u32::from(reference[i - 1] != dec[j - 1]);
            d[i * w + j] = sub.min(d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1);
        }
    }
    let mut ok = vec![false; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = d[i * w + j];
        let eq = reference[i - 1] == dec[j - 1];
        if here == d[(i - 1) * w + j - 1] + u32::from(!eq) {
            ok[i - 1] = eq;
            i -= 1;
            j -= 1;
        } else if here == d[(i - 1) * w + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    ok
}

/// Counts of `<..>` tokens in a decoded text: (other than `<ERR>`, `<ERR>`).
pub(crate) fn count_prosigns(text: &str) -> (u64, u64) {
    let (mut other, mut err) = (0, 0);
    let mut rest = text;
    while let Some(a) = rest.find('<') {
        let tail = &rest[a + 1..];
        let Some(b) = tail.find('>') else { break };
        if &tail[..b] == "ERR" {
            err += 1;
        } else {
            other += 1;
        }
        rest = &tail[b + 1..];
    }
    (other, err)
}

/// Score one clip from the reference text, its boundaries and the decoded text.
pub(crate) fn measure_fist(
    reference: &str,
    fuse: Option<&Fuse>,
    decoded: &str,
    audio_s: f64,
) -> FistMeasure {
    let tokens: Vec<&str> = decoded.split_whitespace().collect();
    let glued_text: String = decoded.chars().filter(|c| !c.is_whitespace()).collect();
    let calls: Vec<&str> = reference.split(' ').filter(|c| !c.is_empty()).collect();
    let mut ns = CerAccum::default();
    ns.add_no_space(reference, decoded);
    let ref_chars: Vec<char> = reference.chars().filter(|&c| c != ' ').collect();
    let dec_chars: Vec<char> = glued_text.chars().collect();
    let ok = matched_ref(&ref_chars, &dec_chars);
    let b = boundaries(reference, fuse);
    let mut m = FistMeasure {
        clips: 1,
        calls: calls.len() as u64,
        found: calls.iter().filter(|c| tokens.contains(c)).count() as u64,
        glued: calls.iter().filter(|c| glued_text.contains(**c)).count() as u64,
        ref_chars: ns.ref_len,
        err_nospace: ns.errors,
        audio_s,
        ..FistMeasure::default()
    };
    for i in 1..b.len().min(ok.len()) {
        let both = ok[i - 1] && ok[i];
        match b[i] {
            Boundary::Fused => {
                m.fused += 1;
                m.fused_ok += u64::from(both);
            }
            Boundary::Plain => {
                m.plain += 1;
                m.plain_ok += u64::from(both);
            }
            Boundary::WordStart => {}
        }
    }
    (m.prosigns, m.errs) = count_prosigns(decoded);
    m
}

/// (measure, reference, decoded text, audio seconds, decode seconds) of one clip.
fn run_clip(
    cell: &FistCell,
    clip: u32,
    decoder: &DecoderKind,
) -> Result<(FistMeasure, String, String, f64, f64)> {
    let (sc, audio, labels) = fist_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let (obs, dt) = decode_observed(&audio, Mode::Fixed { freq_hz: freq }, decoder, None)?;
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - freq).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars: Vec<DecodedChar> = prim.iter().map(|o| o.ch.clone()).collect();
    let text = chars_to_string(&chars);
    let m = measure_fist(
        &sc.primary.text,
        sc.primary.fist.fuse.as_ref(),
        &text,
        labels.duration_s,
    );
    Ok((m, sc.primary.text.clone(), text, labels.duration_s, dt))
}

fn bucket(v: &mut Vec<(String, FistMeasure)>, key: String) -> &mut FistMeasure {
    if let Some(p) = v.iter().position(|(k, _)| *k == key) {
        &mut v[p].1
    } else {
        v.push((key, FistMeasure::default()));
        let last = v.len() - 1;
        &mut v[last].1
    }
}

fn group(v: &[(String, FistMeasure)]) -> Vec<serde_json::Value> {
    v.iter()
        .map(|(k, m)| {
            let mut j = m.to_json();
            j["key"] = json!(k);
            j
        })
        .collect()
}

fn pct(v: Option<f64>) -> String {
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
        bail!("--context, --tune, --auto-tune and --conds do not apply to fist-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to fist-v1 (mode defaults)");
    }
    if clips < FIST_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {FIST_CLIPS} (use --clips {FIST_CLIPS})"
        );
    }
    let cells = fist_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind)
    })?;
    let mut out_cells = Vec::new();
    let mut total = FistMeasure::default();
    let mut by_defect: Vec<(String, FistMeasure)> = Vec::new();
    let mut by_fist: Vec<(String, FistMeasure)> = Vec::new();
    let mut by_defect_fist: Vec<(String, FistMeasure)> = Vec::new();
    let mut by_wpm: Vec<(String, FistMeasure)> = Vec::new();
    let mut by_snr: Vec<(String, FistMeasure)> = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let mut sum = FistMeasure::default();
        for x in r {
            sum.add(&x.0);
        }
        let num: Vec<u64> = r.iter().map(|x| x.0.found).collect();
        let den: Vec<u64> = r.iter().map(|x| x.0.calls).collect();
        let mut rng = Rng::from_seed(mix(FIST_SEED ^ 0xB007)).fork(c.id);
        let ci95 = bootstrap_ratio_ci(&num, &den, REPS, &mut rng);
        let mut cj = sum.to_json();
        cj["id"] = json!(c.id);
        cj["name"] = json!(c.name);
        cj["defect"] = json!(c.defect.name());
        cj["fist"] = json!(c.key.name());
        cj["wpm"] = json!(c.wpm);
        cj["snr_db"] = json!(c.snr_db);
        cj["call_acc_ci"] = json!([ci95.0, ci95.1]);
        out_cells.push(cj);
        total.add(&sum);
        let d = c.defect.name();
        bucket(&mut by_defect, d.clone()).add(&sum);
        bucket(&mut by_fist, c.key.name().to_string()).add(&sum);
        bucket(&mut by_defect_fist, format!("{d}|{}", c.key.name())).add(&sum);
        bucket(&mut by_wpm, format!("{:.0}", c.wpm)).add(&sum);
        bucket(&mut by_snr, format!("{:+.0}", c.snr_db)).add(&sum);
        rows.push(format!(
            "| {} | {} [{}–{}] | {} | {:.2} |",
            c.name,
            pct(sum.call_acc()),
            pct(Some(ci95.0)),
            pct(Some(ci95.1)),
            pct(sum.fused_ok_rate()),
            100.0 * sum.cer_no_space(),
        ));
    }
    let audio_total: f64 = results.iter().map(|r| r.3).sum();
    let decode_total: f64 = results.iter().map(|r| r.4).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": FIST_SEED, "mode": "fixed",
        "primary_tol_hz": PRIMARY_TOL_HZ, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total.to_json(),
        "by_defect": group(&by_defect), "by_fist": group(&by_fist),
        "by_defect_fist": group(&by_defect_fist),
        "by_wpm": group(&by_wpm), "by_snr": group(&by_snr),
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
                json!({ "cell": cells[ci].name, "clip": a.clip_start + k, "reference": r.1,
                        "decoded": r.2, "audio_s": r.3 })
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&dump)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| defect | fist | call acc % | calls ignoring spaces % | fused boundaries ok % | CER no spaces % |\n|---|---|---:|---:|---:|---:|"
    );
    for (k, m) in &by_defect_fist {
        let (d, f) = k.split_once('|').unwrap_or((k, ""));
        println!(
            "| {d} | {f} | {} | {} | {} | {:.2} |",
            pct(m.call_acc()),
            pct(FistMeasure::ratio(m.glued, m.calls)),
            pct(m.fused_ok_rate()),
            100.0 * m.cer_no_space()
        );
    }
    println!(
        "pooled: call acc {} %, CER no spaces {:.2} %, prosign tokens {}, <ERR> {}",
        pct(total.call_acc()),
        100.0 * total.cer_no_space(),
        total.prosigns,
        total.errs
    );
    println!(
        "\n| cell | call acc % [95% CI] | fused boundaries ok % | CER no spaces % |\n|---|---|---:|---:|"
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

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn alignment_marks_matched_reference_characters() {
        assert_eq!(matched_ref(&chars("ABC"), &chars("ABC")), [true; 3]);
        // a substitution and a lost letter
        assert_eq!(
            matched_ref(&chars("ABCD"), &chars("AXD")),
            [true, false, false, true]
        );
        // an inserted letter does not unmatch the reference
        assert_eq!(matched_ref(&chars("AB"), &chars("AXB")), [true, true]);
        assert_eq!(matched_ref(&chars("AB"), &[]), [false, false]);
    }

    #[test]
    fn prosigns_and_err_are_counted_apart() {
        assert_eq!(count_prosigns("CQ <KN> DL1ABC <ERR> <SK><ERR>"), (2, 2));
        assert_eq!(count_prosigns("CQ DL1ABC"), (0, 0));
        assert_eq!(count_prosigns("A < B"), (0, 0));
    }

    #[test]
    fn calls_are_found_as_tokens_and_ignoring_spaces() {
        let m = measure_fist("UR5BV RW9RN DL1ABC", None, "UR5BV RW9 RN DL1ABC", 10.0);
        assert_eq!((m.calls, m.found, m.glued), (3, 2, 3));
        assert_eq!(m.err_nospace, 0);
        assert!((m.call_acc().unwrap_or(-1.0) - 2.0 / 3.0).abs() < 1e-12);
        let w = measure_fist("UR5BV RW9RN", None, "C5BV RW9RN", 1.0);
        assert_eq!((w.found, w.glued), (1, 1));
        assert!(w.err_nospace >= 1);
    }

    #[test]
    fn fused_boundaries_need_both_letters_correct() {
        // every boundary fused (p = 1): UR5BV has four
        let fuse = Fuse {
            p: 1.0,
            gap: (1.0, 1.0),
            seed: 3,
        };
        let ok = measure_fist("UR5BV", Some(&fuse), "UR5BV", 1.0);
        assert_eq!((ok.fused, ok.fused_ok, ok.plain), (4, 4, 0));
        // `UR` read as `C`: boundaries U-R and R-5 fail, 5-B and B-V hold
        let bad = measure_fist("UR5BV", Some(&fuse), "C5BV", 1.0);
        assert_eq!((bad.fused, bad.fused_ok), (4, 2));
        assert!((bad.fused_ok_rate().unwrap_or(-1.0) - 0.5).abs() < 1e-12);
        // no fuse: the same boundaries are ordinary
        let plain = measure_fist("UR5BV", None, "C5BV", 1.0);
        assert_eq!((plain.fused, plain.plain, plain.plain_ok), (0, 4, 2));
        assert!(plain.fused_ok_rate().is_none());
    }

    #[test]
    fn prosign_counts_and_json_follow_the_counters() {
        let mut m = measure_fist("AB CD", None, "AB <KN> CD <ERR>", 30.0);
        assert_eq!((m.prosigns, m.errs), (1, 1));
        m.add(&measure_fist("AB CD", None, "AB CD", 30.0));
        let j = m.to_json();
        assert_eq!(j["clips"].as_u64(), Some(2));
        assert_eq!(j["prosign_tokens"].as_u64(), Some(1));
        assert!((j["audio_s"].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = fist_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "none-machine-20wpm+10")
            .expect("cell");
        let a = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        let b = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        assert_eq!((&a.0, &a.2), (&b.0, &b.2));
        assert_eq!(a.0.calls, 6);
        assert!(a.3 > 5.0);
    }
}
