//! `cw-cli bench --suite mycall-v1` (T15.8) and `mycall-v2` (R-J.1): how often the "my callsign" alarm fires and how
//! often it lies.
//!
//! The decoder runs in `Fixed` mode on the station's frequency. The observed characters are
//! replayed (in time order) through an `OwnCallMatcher`; an alarm "happens" at the stream time at
//! which the engine emitted the character that caused it (or the tick that finished the word).
//! The measures are computed from the observed characters (`measure_mycall`), so they are
//! deterministic and testable on fake events.

use crate::bench_pileup::{decode_observed, quantile, Observed, PRIMARY_TOL_HZ};
use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, callsign_hits};
use cw_engine::{DecoderKind, Mode};
use cw_lang::calls::CallBook;
use cw_lang::owncall::{OwnCallConfig, OwnCallKind, OwnCallMatcher};
use cw_sim::mycall::{
    call_span, mycall2_cells, mycall_cells, mycall_clip, near_variants, MyCallCell, MyCallKind,
    MYCALL2_SEED, MYCALL_CLIPS, MYCALL_OWN, MYCALL_SEED,
};
use serde_json::json;
use std::path::Path;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// A clip is replayed this long past its end, so the matcher sees the idle word end.
const TAIL_S: f64 = 3.0;
/// The window gets a status event (and so a `tick`) this often; the replay does the same.
const TICK_S: f64 = 0.25;

/// Per-clip measurements.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MyCallMeasure {
    /// Alarms of each kind (after the cooldown).
    pub(crate) exact: u64,
    pub(crate) near: u64,
    pub(crate) partial: u64,
    /// Emission time of the first Exact alarm minus the end of the last mark of the callsign.
    pub(crate) exact_latency_s: Option<f64>,
    /// The callsign the clip is about is in the raw decoded text as a whole word (0 or 1).
    pub(crate) raw_word: u64,
    /// Clip duration, seconds.
    pub(crate) audio_s: f64,
}

/// Replays `obs` through a matcher for `own` and scores the alarms. `call_end` is the end of the
/// last mark of the first occurrence of the callsign in the clip, if it has one; `target` is the
/// callsign the clip is about (for the raw-decoder reference), `freq_hz` the station's tone.
pub(crate) fn measure_mycall(
    obs: &[Observed],
    own: &str,
    book: Option<&CallBook>,
    call_end: Option<f64>,
    target: Option<&str>,
    freq_hz: f64,
    audio_s: f64,
) -> Result<MyCallMeasure> {
    let mut m = OwnCallMatcher::new(OwnCallConfig::with_call(own), book)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut sorted: Vec<&Observed> = obs.iter().collect();
    sorted.sort_by(|a, b| a.ch.time_s.total_cmp(&b.ch.time_s));
    let mut out = MyCallMeasure {
        audio_s,
        ..MyCallMeasure::default()
    };
    let note = |hit: Option<cw_lang::owncall::OwnCallHit>, at_s: f64, out: &mut MyCallMeasure| {
        if let Some(h) = hit {
            match h.kind {
                OwnCallKind::Exact => {
                    out.exact += 1;
                    if out.exact_latency_s.is_none() {
                        out.exact_latency_s = call_end.map(|t| at_s - t);
                    }
                }
                OwnCallKind::Near => out.near += 1,
                OwnCallKind::Partial => out.partial += 1,
            }
        }
    };
    let mut next_tick = TICK_S;
    for o in &sorted {
        while next_tick <= o.emit_s {
            note(m.tick(next_tick), next_tick, &mut out);
            next_tick += TICK_S;
        }
        note(m.push(o.channel, &o.ch), o.emit_s, &mut out);
    }
    while next_tick <= audio_s + TAIL_S {
        note(m.tick(next_tick), next_tick, &mut out);
        next_tick += TICK_S;
    }
    let mut channels: Vec<u32> = sorted.iter().map(|o| o.channel).collect();
    channels.sort_unstable();
    channels.dedup();
    for c in channels {
        note(m.channel_closed(c), audio_s + TAIL_S, &mut out);
    }
    if let Some(t) = target {
        let chars: Vec<DecodedChar> = sorted
            .iter()
            .filter(|o| (o.freq_hz - freq_hz).abs() <= PRIMARY_TOL_HZ)
            .map(|o| o.ch.clone())
            .collect();
        let text = chars_to_string(&chars);
        out.raw_word = callsign_hits(&[t_string(t)], &text).0 as u64;
    }
    Ok(out)
}

fn t_string(t: &str) -> String {
    t.to_string()
}

/// The callsign book given to the matcher: the SCP without every one-letter variant of the own
/// callsign (the `near` cell must not be rejected as "another known callsign").
pub(crate) fn matcher_book(scp: &Path) -> Result<CallBook> {
    let full = CallBook::load(scp).with_context(|| format!("reading {}", scp.display()))?;
    let mut book = full;
    for v in near_variants(MYCALL_OWN) {
        book = book.without(&v);
    }
    Ok(book.without(MYCALL_OWN))
}

fn run_clip(
    cell: &MyCallCell,
    clip: u32,
    decoder: &DecoderKind,
    book: &CallBook,
) -> Result<(MyCallMeasure, f64)> {
    let (sc, audio, labels) = mycall_clip(cell, clip);
    let freq = sc.primary.tx.freq_hz;
    let (obs, dt) = decode_observed(&audio, Mode::Fixed { freq_hz: freq }, decoder, None)?;
    let target = sc.callsigns.first().map(String::as_str);
    let call_end = call_span(&labels, MYCALL_OWN).map(|s| s.1);
    let m = measure_mycall(
        &obs,
        MYCALL_OWN,
        Some(book),
        call_end,
        target,
        freq,
        labels.duration_s,
    )?;
    Ok((m, dt))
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
    if a.context || a.tune || a.auto_tune || a.conds.is_some() {
        bail!(
            "--context, --tune, --auto-tune and --conds do not apply to {}",
            a.suite
        );
    }
    if clips < MYCALL_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {MYCALL_CLIPS} (use --clips {MYCALL_CLIPS})"
        );
    }
    let scp = a
        .scp
        .clone()
        .unwrap_or_else(|| Path::new("databases/MASTER.SCP").to_path_buf());
    let book = matcher_book(&scp)?;
    let (cells, seed) = if a.suite == "mycall-v2" {
        (mycall2_cells(), MYCALL2_SEED)
    } else {
        (mycall_cells(), MYCALL_SEED)
    };
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind, &book)
    })?;
    let mut out_cells = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r: Vec<&MyCallMeasure> = results[ci * clips as usize..(ci + 1) * clips as usize]
            .iter()
            .map(|x| &x.0)
            .collect();
        let n = r.len() as u64;
        let clips_with =
            |f: fn(&MyCallMeasure) -> u64| -> u64 { r.iter().filter(|x| f(x) > 0).count() as u64 };
        let (ce, cn, cp) = (
            clips_with(|x| x.exact),
            clips_with(|x| x.near),
            clips_with(|x| x.partial),
        );
        let sum = |f: fn(&MyCallMeasure) -> u64| -> u64 { r.iter().map(|x| f(x)).sum() };
        let hours: f64 = r.iter().map(|x| x.audio_s).sum::<f64>() / 3600.0;
        let per_hour = |n: u64| n as f64 / hours.max(1e-9);
        let lat: Vec<f64> = r.iter().filter_map(|x| x.exact_latency_s).collect();
        let (p50, p90) = (quantile(&lat, 0.5), quantile(&lat, 0.9));
        let exact_flags: Vec<u64> = r.iter().map(|x| u64::from(x.exact > 0)).collect();
        let ones = vec![1u64; r.len()];
        let mut rng = Rng::from_seed(mix(seed ^ 0xB007)).fork(c.id);
        let ci95 = bootstrap_ratio_ci(&exact_flags, &ones, REPS, &mut rng);
        let raw = sum(|x| x.raw_word);
        out_cells.push(json!({
            "id": c.id, "name": c.name, "kind": c.kind.name(), "snr_db": c.snr_db,
            "hand": c.hand, "clips": n, "audio_hours": hours,
            "clips_exact": ce, "clips_near": cn, "clips_partial": cp,
            "exact_rate": ratio(ce, n), "exact_rate_ci": [ci95.0, ci95.1],
            "near_rate": ratio(cn, n), "partial_rate": ratio(cp, n),
            "alarms_exact": sum(|x| x.exact), "alarms_near": sum(|x| x.near),
            "alarms_partial": sum(|x| x.partial),
            "exact_per_hour": per_hour(sum(|x| x.exact)),
            "near_per_hour": per_hour(sum(|x| x.near)),
            "partial_per_hour": per_hour(sum(|x| x.partial)),
            "exact_latency_median_s": p50, "exact_latency_p90_s": p90,
            "raw_word": raw, "raw_word_rate": ratio(raw, n),
            "expects": if c.kind.expects_exact() { "exact" }
                else if c.kind.expects_partial() { "partial" }
                else if c.kind == MyCallKind::Near { "no-exact" } else { "nothing" },
        }));
        let fmt = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{x:.2}"));
        rows.push(format!(
            "| {} | {} | {} [{}–{}] | {} | {} | {} | {} | {:.2} | {:.2} | {:.2} |",
            c.name,
            n,
            pct(ratio(ce, n)),
            pct(ci95.0),
            pct(ci95.1),
            pct(ratio(cn, n)),
            pct(ratio(cp, n)),
            fmt(p50),
            fmt(p90),
            per_hour(sum(|x| x.exact)),
            per_hour(sum(|x| x.near)),
            per_hour(sum(|x| x.partial)),
        ));
    }
    let audio_total: f64 = results.iter().map(|r| r.0.audio_s).sum();
    let decode_total: f64 = results.iter().map(|r| r.1).sum();
    let result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "own_call": MYCALL_OWN, "seed": seed,
        "scp": scp.display().to_string(), "scp_size_for_matcher": book.len(),
        "min_conf": 0.6, "near_max": 2.0, "cooldown_s": 4.0,
        "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "cells": out_cells,
        "realtime_factor": audio_total / decode_total.max(1e-9),
        "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| cell | clips | Exact % [95% CI] | Near % | Partial % | Exact latency median s | p90 s | Exact/h | Near/h | Partial/h |\n|---|---:|---|---:|---:|---:|---:|---:|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!(
        "Speed: {:.0}x real time",
        audio_total / decode_total.max(1e-9)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{encode, SPACE};

    fn word(w: &str, t0: f64, conf: f32, freq_hz: f64) -> Vec<Observed> {
        let mut toks = encode(w.trim_end()).unwrap();
        if w.ends_with(' ') {
            toks.push(SPACE);
        }
        toks.into_iter()
            .enumerate()
            .map(|(i, token)| {
                let t = t0 + 0.3 * i as f64;
                Observed {
                    channel: 0,
                    freq_hz,
                    ch: DecodedChar::new(token, t, conf),
                    emit_s: t + 0.3,
                }
            })
            .collect()
    }

    fn measure(text: &str, conf: f32) -> MyCallMeasure {
        let obs = word(text, 10.0, conf, 600.0);
        measure_mycall(
            &obs,
            "SP9XYZ",
            None,
            Some(11.5),
            Some("SP9XYZ"),
            600.0,
            20.0,
        )
        .unwrap()
    }

    #[test]
    fn an_exact_call_gives_one_alarm_with_its_latency() {
        let m = measure("SP9XYZ 5NN ", 0.9);
        assert_eq!((m.exact, m.near, m.partial), (1, 0, 0));
        // the sixth character is at 10.0 + 5 * 0.3 = 11.5, emitted at 11.8; the call ends 11.5
        assert!((m.exact_latency_s.unwrap() - 0.3).abs() < 1e-9);
        assert_eq!(m.raw_word, 1);
    }

    #[test]
    fn a_near_call_and_a_partial_one_are_counted_apart() {
        let m = measure("SP9XYS 5NN ", 0.9);
        assert_eq!((m.exact, m.near, m.partial), (0, 1, 0));
        assert_eq!(m.raw_word, 0);
        let m = measure("SP9? ", 0.9);
        assert_eq!((m.exact, m.near, m.partial), (0, 0, 1));
    }

    #[test]
    fn plain_text_gives_no_alarm() {
        let m = measure("HELLO WORLD THIS IS TEXT ", 0.9);
        assert_eq!((m.exact, m.near, m.partial), (0, 0, 0));
        assert_eq!(m.exact_latency_s, None);
    }

    #[test]
    fn low_confidence_does_not_make_an_exact_alarm() {
        let m = measure("SP9XYZ ", 0.3);
        assert_eq!(m.exact, 0);
    }

    #[test]
    fn the_book_blocks_a_near_alarm_for_a_known_call() {
        let book = CallBook::from_calls(["SP9XYS".to_string()]);
        let obs = word("SP9XYS ", 10.0, 0.9, 600.0);
        let m = measure_mycall(&obs, "SP9XYZ", Some(&book), None, None, 600.0, 20.0).unwrap();
        assert_eq!(m.near, 0);
        let m = measure_mycall(&obs, "SP9XYZ", None, None, None, 600.0, 20.0).unwrap();
        assert_eq!(m.near, 1);
    }

    #[test]
    fn an_invalid_own_call_is_an_error() {
        assert!(measure_mycall(&[], "AB", None, None, None, 600.0, 1.0).is_err());
    }
}
