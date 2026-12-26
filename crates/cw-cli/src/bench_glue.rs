//! `cw-cli bench --suite glue-v1` (T14.19): are the word gaps around one-character words kept?
//!
//! The decoder runs in `Fixed` mode on the station's tone. The text of the channel is aligned
//! with the reference by a minimal edit alignment (`align_gaps`), which gives, per reference word
//! gap, whether a space was decoded at the right place, and the spaces the decoder inserted inside
//! a reference word. The measures are computed from strings (`measure_glue`), so they are
//! deterministic and testable on hand-made text.

use crate::bench_pileup::{decode_observed, Observed, PRIMARY_TOL_HZ};
use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, callsign_hits, normalize_for_scoring, CerAccum};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Mode};
use cw_sim::glue::{glue_cells, glue_clip, GlueCell, GLUE_CLIPS, GLUE_SEED};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;

/// What happened to the reference word gaps and to the words, from one alignment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GapAlignment {
    /// For every reference space: `Some(info)`; `found` is true when the alignment pairs it with
    /// a decoded space.
    pub(crate) gaps: Vec<RefGap>,
    /// Decoded spaces that are not paired with a reference space (inserted inside a word).
    pub(crate) false_gaps: u64,
}

/// One reference word gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RefGap {
    /// A space was decoded at this place.
    pub(crate) found: bool,
    /// Length (tokens) of the shorter of the two words around the gap is 1.
    pub(crate) one_char: bool,
    /// That one-character word is a digit (only meaningful when `one_char`).
    pub(crate) digit: bool,
}

/// Minimal edit alignment (Levenshtein, ties: match, substitution, deletion, insertion) of the
/// normalised `reference` and `hypothesis`, reduced to the word gaps.
pub(crate) fn align_gaps(reference: &str, hypothesis: &str) -> GapAlignment {
    let r = normalize_for_scoring(reference);
    let h = normalize_for_scoring(hypothesis);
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
    // paired[i] = true when reference token i is matched to an equal decoded token
    let mut matched = vec![false; n];
    let mut false_gaps = 0u64;
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let cur = d[i * w + j];
        if i > 0 && j > 0 && r[i - 1] == h[j - 1] && cur == d[(i - 1) * w + j - 1] {
            matched[i - 1] = true;
            i -= 1;
            j -= 1;
        } else if i > 0 && j > 0 && cur == d[(i - 1) * w + j - 1] + 1 {
            // substitution: a decoded space against a letter is an inserted space
            if h[j - 1] == SPACE {
                false_gaps += 1;
            }
            i -= 1;
            j -= 1;
        } else if i > 0 && cur == d[(i - 1) * w + j] + 1 {
            i -= 1;
        } else {
            if h[j - 1] == SPACE {
                false_gaps += 1;
            }
            j -= 1;
        }
    }
    // word lengths around every reference space
    let mut gaps = Vec::new();
    for (p, &t) in r.iter().enumerate() {
        if t != SPACE {
            continue;
        }
        let left = r[..p].iter().rev().take_while(|&&x| x != SPACE).count();
        let right = r[p + 1..].iter().take_while(|&&x| x != SPACE).count();
        let (one_char, digit) = if left == 1 {
            (true, is_digit_token(r[p - 1]))
        } else if right == 1 {
            (true, is_digit_token(r[p + 1]))
        } else {
            (false, false)
        };
        gaps.push(RefGap {
            found: matched[p],
            one_char,
            digit,
        });
    }
    GapAlignment { gaps, false_gaps }
}

fn is_digit_token(t: u8) -> bool {
    cw_core::token::token_str(t).is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
}

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GlueMeasure {
    pub(crate) clips: u64,
    /// Reference word gaps and how many were found.
    pub(crate) gaps: u64,
    pub(crate) found: u64,
    /// The same for gaps adjacent to a one-character word.
    pub(crate) gaps1: u64,
    pub(crate) found1: u64,
    /// ... of which the one-character word is a digit / a letter or sign.
    pub(crate) gaps1_digit: u64,
    pub(crate) found1_digit: u64,
    pub(crate) gaps1_other: u64,
    pub(crate) found1_other: u64,
    /// Spaces inserted inside a reference word.
    pub(crate) false_gaps: u64,
    /// Reference characters that are not spaces.
    pub(crate) ref_chars: u64,
    /// Edit distance without spaces.
    pub(crate) err_nospace: u64,
    /// Clips whose callsigns all came out as exact separate words.
    pub(crate) call_word_clips: u64,
}

impl GlueMeasure {
    /// Adds the counters of another measure.
    pub(crate) fn add(&mut self, o: &GlueMeasure) {
        self.clips += o.clips;
        self.gaps += o.gaps;
        self.found += o.found;
        self.gaps1 += o.gaps1;
        self.found1 += o.found1;
        self.gaps1_digit += o.gaps1_digit;
        self.found1_digit += o.found1_digit;
        self.gaps1_other += o.gaps1_other;
        self.found1_other += o.found1_other;
        self.false_gaps += o.false_gaps;
        self.ref_chars += o.ref_chars;
        self.err_nospace += o.err_nospace;
        self.call_word_clips += o.call_word_clips;
    }

    /// JSON of the counters and the four rates (recall `null` when there are no such gaps).
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let rec = |f: u64, g: u64| (g > 0).then_some(f as f64 / g as f64);
        json!({
            "clips": self.clips,
            "gaps": self.gaps, "gaps_found": self.found,
            "gap_recall": rec(self.found, self.gaps),
            "gaps_one_char": self.gaps1, "gaps_one_char_found": self.found1,
            "gap_recall_one_char": rec(self.found1, self.gaps1),
            "gaps_one_char_digit": self.gaps1_digit, "gaps_one_char_digit_found": self.found1_digit,
            "gap_recall_one_char_digit": rec(self.found1_digit, self.gaps1_digit),
            "gaps_one_char_letter": self.gaps1_other, "gaps_one_char_letter_found": self.found1_other,
            "gap_recall_one_char_letter": rec(self.found1_other, self.gaps1_other),
            "gaps_other": self.gaps - self.gaps1, "gaps_other_found": self.found - self.found1,
            "gap_recall_other": rec(self.found - self.found1, self.gaps - self.gaps1),
            "false_gaps": self.false_gaps, "ref_chars": self.ref_chars,
            "false_gaps_per_100_chars": 100.0 * self.false_gaps as f64 / self.ref_chars.max(1) as f64,
            "cer_no_space": self.err_nospace as f64 / self.ref_chars.max(1) as f64,
            "call_word_clips": self.call_word_clips,
            "call_word_rate": self.call_word_clips as f64 / self.clips.max(1) as f64,
        })
    }
}

/// Score one clip from the reference text, the decoded text and the callsigns of the reference.
pub(crate) fn measure_glue(reference: &str, decoded: &str, callsigns: &[String]) -> GlueMeasure {
    let al = align_gaps(reference, decoded);
    let mut m = GlueMeasure {
        clips: 1,
        false_gaps: al.false_gaps,
        ..GlueMeasure::default()
    };
    for g in &al.gaps {
        m.gaps += 1;
        m.found += u64::from(g.found);
        if g.one_char {
            m.gaps1 += 1;
            m.found1 += u64::from(g.found);
            if g.digit {
                m.gaps1_digit += 1;
                m.found1_digit += u64::from(g.found);
            } else {
                m.gaps1_other += 1;
                m.found1_other += u64::from(g.found);
            }
        }
    }
    let mut cer = CerAccum::default();
    cer.add_no_space(reference, decoded);
    m.ref_chars = cer.ref_len;
    m.err_nospace = cer.errors;
    let (f, t) = callsign_hits(callsigns, decoded);
    m.call_word_clips = u64::from(t > 0 && f == t);
    m
}

/// (measure, reference, decoded text, audio seconds, decode seconds) of one clip.
fn run_clip(
    cell: &GlueCell,
    clip: u32,
    decoder: &DecoderKind,
) -> Result<(GlueMeasure, String, String, f64, f64)> {
    let (sc, audio, labels) = glue_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let (obs, dt) = decode_observed(&audio, Mode::Fixed { freq_hz: freq }, decoder, None)?;
    let mut prim: Vec<&Observed> = obs
        .iter()
        .filter(|o| (o.freq_hz - freq).abs() <= PRIMARY_TOL_HZ)
        .collect();
    prim.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let chars: Vec<DecodedChar> = prim.iter().map(|o| o.ch.clone()).collect();
    let text = chars_to_string(&chars);
    let m = measure_glue(&sc.primary.text, &text, &sc.callsigns);
    Ok((m, sc.primary.text.clone(), text, labels.duration_s, dt))
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune || a.auto_tune || a.conds.is_some() || a.dump_clips.is_some() {
        bail!("--context, --tune, --auto-tune, --conds and --dump-clips do not apply to glue-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to glue-v1 (mode defaults)");
    }
    if clips < GLUE_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {GLUE_CLIPS} (use --clips {GLUE_CLIPS})"
        );
    }
    let cells = glue_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind)
    })?;
    let mut out_cells = Vec::new();
    let mut out_clips = Vec::new();
    let mut total = GlueMeasure::default();
    let mut by_template: Vec<(String, GlueMeasure)> = Vec::new();
    let mut by_wpm: Vec<(String, GlueMeasure)> = Vec::new();
    let mut by_snr: Vec<(String, GlueMeasure)> = Vec::new();
    fn bucket(v: &mut Vec<(String, GlueMeasure)>, key: String) -> &mut GlueMeasure {
        if let Some(p) = v.iter().position(|(k, _)| *k == key) {
            &mut v[p].1
        } else {
            v.push((key, GlueMeasure::default()));
            let last = v.len() - 1;
            &mut v[last].1
        }
    }
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let mut sum = GlueMeasure::default();
        for x in r {
            sum.add(&x.0);
        }
        let num: Vec<u64> = r.iter().map(|x| x.0.found).collect();
        let den: Vec<u64> = r.iter().map(|x| x.0.gaps).collect();
        let mut rng = Rng::from_seed(mix(GLUE_SEED ^ 0xB007)).fork(c.id);
        let ci95 = bootstrap_ratio_ci(&num, &den, REPS, &mut rng);
        let mut cj = sum.to_json();
        cj["id"] = json!(c.id);
        cj["name"] = json!(c.name);
        cj["template"] = json!(c.template.name());
        cj["wpm"] = json!(c.wpm);
        cj["snr_db"] = json!(c.snr_db);
        cj["gap_recall_ci"] = json!([ci95.0, ci95.1]);
        out_cells.push(cj);
        for (k, x) in r.iter().enumerate() {
            out_clips.push(json!({
                "cell": c.name, "clip": a.clip_start + k as u32,
                "reference": x.1, "decoded": x.2,
                "gaps": x.0.gaps, "gaps_found": x.0.found, "false_gaps": x.0.false_gaps,
                "call_word": x.0.call_word_clips,
            }));
        }
        total.add(&sum);
        bucket(&mut by_template, c.template.name().to_string()).add(&sum);
        bucket(&mut by_wpm, format!("{:.0}", c.wpm)).add(&sum);
        bucket(&mut by_snr, format!("{:+.0}", c.snr_db)).add(&sum);
        let rec = |f: u64, g: u64| {
            if g > 0 {
                pct(f as f64 / g as f64)
            } else {
                "-".to_string()
            }
        };
        rows.push(format!(
            "| {} | {} [{}–{}] | {} | {} | {:.2} | {:.1} | {} |",
            c.name,
            rec(sum.found, sum.gaps),
            pct(ci95.0),
            pct(ci95.1),
            rec(sum.found1, sum.gaps1),
            rec(sum.found - sum.found1, sum.gaps - sum.gaps1),
            100.0 * sum.false_gaps as f64 / sum.ref_chars.max(1) as f64,
            100.0 * sum.err_nospace as f64 / sum.ref_chars.max(1) as f64,
            pct(sum.call_word_clips as f64 / sum.clips.max(1) as f64),
        ));
    }
    let group = |v: &[(String, GlueMeasure)]| -> Vec<serde_json::Value> {
        v.iter()
            .map(|(k, m)| {
                let mut j = m.to_json();
                j["key"] = json!(k);
                j
            })
            .collect()
    };
    let audio_total: f64 = results.iter().map(|r| r.3).sum();
    let decode_total: f64 = results.iter().map(|r| r.4).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": GLUE_SEED, "mode": "fixed",
        "primary_tol_hz": PRIMARY_TOL_HZ, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total.to_json(),
        "by_template": group(&by_template), "by_wpm": group(&by_wpm), "by_snr": group(&by_snr),
        "cells": out_cells, "clips": out_clips,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| cell | gap recall % [95% CI] | recall next to a 1-char word % | recall other gaps % | false gaps / 100 chars | CER no spaces % | callsign a separate word % |\n|---|---|---:|---:|---:|---:|---:|"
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

    fn calls(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_lost_gap_after_a_one_char_word_is_counted_and_the_call_is_glued() {
        let m = measure_glue("UP 2 ZL7DX", "UP 2ZL7DX", &calls(&["ZL7DX"]));
        assert_eq!((m.gaps, m.found), (2, 1));
        assert_eq!((m.gaps1, m.found1), (2, 1));
        assert_eq!((m.gaps1_digit, m.found1_digit), (2, 1));
        assert_eq!((m.false_gaps, m.err_nospace, m.call_word_clips), (0, 0, 0));
        assert_eq!(m.ref_chars, 8);
    }

    #[test]
    fn a_perfect_decode_finds_every_gap() {
        let m = measure_glue("UP 2 ZL7DX", "UP 2 ZL7DX", &calls(&["ZL7DX"]));
        assert_eq!((m.gaps, m.found, m.found1), (2, 2, 2));
        assert_eq!((m.false_gaps, m.err_nospace, m.call_word_clips), (0, 0, 1));
    }

    #[test]
    fn gaps_not_next_to_a_one_char_word_are_other_gaps() {
        // CALL DE CALL2: lost gap, no one-char word anywhere
        let m = measure_glue(
            "SP9ABC DE DL1XYZ",
            "SP9ABC DEDL1XYZ",
            &calls(&["SP9ABC", "DL1XYZ"]),
        );
        assert_eq!((m.gaps, m.found, m.gaps1), (2, 1, 0));
        assert_eq!(m.call_word_clips, 0);
        // a letter one-char word is not a digit one
        let k = measure_glue("SP9ABC K", "SP9ABCK", &calls(&["SP9ABC"]));
        assert_eq!(
            (k.gaps1, k.found1, k.gaps1_other, k.gaps1_digit),
            (1, 0, 1, 0)
        );
    }

    #[test]
    fn a_space_inside_a_word_is_a_false_gap_and_a_misread_letter_is_not() {
        let m = measure_glue("SP9ABC K", "SP9 ABC K", &calls(&["SP9ABC"]));
        assert_eq!((m.false_gaps, m.found, m.gaps), (1, 1, 1));
        assert_eq!(m.err_nospace, 0);
        assert_eq!(m.call_word_clips, 0);
        // a substituted space (decoded letter in place of the gap) is a lost gap, not a false one
        let s = measure_glue("R DL1XYZ", "RTDL1XYZ", &calls(&["DL1XYZ"]));
        assert_eq!((s.gaps, s.found, s.false_gaps), (1, 0, 0));
        // a letter misread, gap kept
        let e = measure_glue("R DL1XYZ", "R DL1XYX", &calls(&["DL1XYZ"]));
        assert_eq!(
            (e.found, e.false_gaps, e.err_nospace, e.call_word_clips),
            (1, 0, 1, 0)
        );
    }

    #[test]
    fn json_rates_follow_the_counters() {
        let mut m = measure_glue("UP 2 ZL7DX", "UP 2ZL7DX", &calls(&["ZL7DX"]));
        m.add(&measure_glue(
            "UP 2 ZL7DX",
            "UP 2 ZL7DX",
            &calls(&["ZL7DX"]),
        ));
        let j = m.to_json();
        assert!((j["gap_recall"].as_f64().unwrap_or(-1.0) - 0.75).abs() < 1e-12);
        assert!((j["call_word_rate"].as_f64().unwrap_or(-1.0) - 0.5).abs() < 1e-12);
        assert!(j["gap_recall_other"].is_null());
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = glue_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "call-de-call-20wpm+20")
            .expect("cell");
        let a = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        let b = run_clip(c, 0, &DecoderKind::Classic).expect("clip");
        assert_eq!((&a.0, &a.2), (&b.0, &b.2));
        assert_eq!(a.0.gaps, 2);
        assert!(a.3 > 3.0);
    }
}
