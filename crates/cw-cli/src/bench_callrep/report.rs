//! The text report of the suite.

use super::*;

/// Reliability table of the best candidate's `p`, 10 bins, for the report.
pub(super) fn reliability_lines(res: &[ClipRes]) -> Vec<String> {
    let mut n = [0u64; 10];
    let mut ok = [0u64; 10];
    let mut sum_p = [0f64; 10];
    for p in res
        .iter()
        .filter_map(|r| r.post.as_ref())
        .filter(|p| p.top.is_some())
    {
        let b = ((f64::from(p.p) * 10.0) as usize).min(9);
        n[b] += 1;
        ok[b] += u64::from(p.correct);
        sum_p[b] += f64::from(p.p);
    }
    let mut v = vec!["| p bin | clips | mean p % | correct % |\n|---|---:|---:|---:|".to_string()];
    for b in 0..10 {
        if n[b] > 0 {
            v.push(format!(
                "| {:.1}-{:.1} | {} | {:.1} | {:.1} |",
                b as f64 / 10.0,
                (b + 1) as f64 / 10.0,
                n[b],
                100.0 * sum_p[b] / n[b] as f64,
                100.0 * ok[b] as f64 / n[b] as f64
            ));
        }
    }
    v
}

#[allow(clippy::too_many_arguments)]
pub(super) fn report(
    a: &BenchArgs,
    context: Option<&ContextConfig>,
    decoder_name: &str,
    cells: &[CallrepCell],
    res: &[ClipRes],
    scp_sha: &str,
    book_entries: usize,
    book: &CallrepBook,
    ceiling_clips: u32,
    wall_s: f64,
) -> Result<()> {
    let with_ctx = res.iter().any(|r| r.ctx_any.is_some());
    let reps = |r: &ClipRes| cells[r.cell].repeats;
    let snr = |r: &ClipRes| cells[r.cell].snr_db;
    let ceil_on = |r: &ClipRes| r.ceil_measured;
    let mut out = String::new();
    let mut line = |s: String| {
        println!("{s}");
        out.push_str(&s);
        out.push('\n');
    };
    // main table: SNR x repetitions, per group
    for (gi, g) in CallGroup::ALL.iter().enumerate() {
        line(format!(
            "\n### group {} (callsign as a whole word; k/n pooled over key, fading, arrangement)\n",
            g.name()
        ));
        line(
            "| SNR | reps | n | raw % | words right % | tracker covered % | tracker wrong cand. | clips with a wrong cand. | context % |\n|---|---|---:|---:|---:|---:|---:|---:|---:|"
                .to_string(),
        );
        for &s in &CALLREP_SNRS_DB {
            for &rp in &[1u32, 2, 3, 4] {
                let sel = || {
                    res.iter()
                        .filter(|r| r.group == gi && snr(r) == s && reps(r) == rp)
                };
                let n = sel().count() as u64;
                let (raw_k, _) = count(sel(), |r| Some(r.raw_any));
                let words: u64 = sel().map(|r| u64::from(r.words_ok)).sum();
                let (tr_k, _) = count(sel(), |r| Some(r.tr_covered));
                let wrong: u64 = sel().map(|r| r.tr_wrong).sum();
                let wrong_clips = sel().filter(|r| r.tr_wrong > 0).count();
                let (cx_k, cx_n) = count(sel(), |r| r.ctx_any);
                line(format!(
                    "| {:+.0} | {rp} | {n} | {} | {} | {} | {wrong} | {wrong_clips} clips | {} |",
                    s,
                    share_ci(raw_k, n),
                    share(words, n * u64::from(rp)),
                    if rp >= 2 { share(tr_k, n) } else { "-".into() },
                    if with_ctx {
                        share_ci(cx_k, cx_n)
                    } else {
                        "-".into()
                    },
                ));
            }
        }
    }
    // marginals: key, fading, arrangement
    line("\n### marginals (raw / context, % of clips with the callsign as a whole word), reps >= 2, all SNR\n".to_string());
    line("| group | key | fading | arrangement | n | raw % | context % |\n|---|---|---|---|---:|---:|---:|".to_string());
    for (gi, g) in CallGroup::ALL.iter().enumerate() {
        let sets: [(&str, &str, &str, Pred); 6] = [
            (
                "machine",
                "*",
                "*",
                Box::new(|r| cells[r.cell].key.name() == "machine"),
            ),
            (
                "paddle",
                "*",
                "*",
                Box::new(|r| cells[r.cell].key.name() == "paddle"),
            ),
            (
                "*",
                "none",
                "*",
                Box::new(|r| cells[r.cell].fading.name() == "none"),
            ),
            (
                "*",
                "rayleigh",
                "*",
                Box::new(|r| cells[r.cell].fading.name() == "rayleigh"),
            ),
            ("*", "*", "one transmission", Box::new(|r| !r.separate)),
            ("*", "*", "separate", Box::new(|r| r.separate)),
        ];
        for (k, f, ar, p) in &sets {
            let sel = || res.iter().filter(|r| r.group == gi && reps(r) >= 2 && p(r));
            let n = sel().count() as u64;
            let (rk, _) = count(sel(), |r| Some(r.raw_any));
            let (ck, cn) = count(sel(), |r| r.ctx_any);
            line(format!(
                "| {} | {k} | {f} | {ar} | {n} | {} | {} |",
                g.name(),
                share(rk, n),
                if with_ctx { share(ck, cn) } else { "-".into() }
            ));
        }
    }
    // trap measures: how often a callsign of the book one edit away appears instead
    line("\n### swaps: a whole word that is a book entry one edit from the sent callsign (% of clips, all reps, key, fading)\n".to_string());
    line("| SNR | group | n | raw swap % | context swap % |\n|---|---|---:|---:|---:|".to_string());
    for &s in &CALLREP_SNRS_DB {
        for (gi, g) in CallGroup::ALL.iter().enumerate() {
            let sel = || res.iter().filter(|r| r.group == gi && snr(r) == s);
            let n = sel().count() as u64;
            let (rk, _) = count(sel(), |r| Some(r.raw_swap));
            let (ck, cn) = count(sel(), |r| r.ctx_any.map(|_| r.ctx_swap));
            line(format!(
                "| {:+.0} | {} | {n} | {} | {} |",
                s,
                g.name(),
                share_ci(rk, n),
                if with_ctx {
                    share_ci(ck, cn)
                } else {
                    "-".into()
                }
            ));
        }
    }
    // precision of the callsign-shaped words of the raw text at coverage 50/80/100% (T11.6)
    line("\n### precision of the callsign-shaped words of the raw text at coverage 50 / 80 / 100 % (correct / taken)\n".to_string());
    line(
        "| SNR | group | words | 50 % | 80 % | 100 % |\n|---|---|---:|---:|---:|---:|".to_string(),
    );
    for &s in &CALLREP_SNRS_DB {
        for (gi, g) in CallGroup::ALL.iter().enumerate() {
            let cands: Vec<(f32, bool)> = res
                .iter()
                .filter(|r| r.group == gi && snr(r) == s)
                .flat_map(|r| r.cands.iter().copied())
                .collect();
            let cols: Vec<String> = COVERAGES
                .iter()
                .map(|&c| {
                    let (ok, taken) = precision_at_coverage(&cands, c);
                    share(ok as u64, taken as u64)
                })
                .collect();
            line(format!(
                "| {:+.0} | {} | {} | {} | {} | {} |",
                s,
                g.name(),
                cands.len(),
                cols[0],
                cols[1],
                cols[2]
            ));
        }
    }
    // ceiling
    let ceil_clips = res.iter().filter(|r| ceil_on(r)).count();
    line(format!(
        "\n### ceiling: share of clips with the callsign as a word of one of the N best hypotheses (acoustic beam search; {ceil_clips} clips)\n"
    ));
    let head: String = BEAMS
        .iter()
        .flat_map(|b| NS.iter().map(move |n| format!(" b{b} N={n} |")))
        .collect();
    let sep: String = BEAMS
        .iter()
        .flat_map(|_| NS.iter().map(|_| "---:|"))
        .collect();
    for (title, only_one) in [("all repetitions", false), ("one repetition", true)] {
        line(format!("\n{title}\n"));
        line(format!("| SNR | group | n |{head}\n|---|---|---:|{sep}"));
        for &s in &CALLREP_SNRS_DB {
            for (gi, g) in CallGroup::ALL.iter().enumerate() {
                let sel = || {
                    res.iter().filter(|r| {
                        ceil_on(r) && r.group == gi && snr(r) == s && (!only_one || reps(r) == 1)
                    })
                };
                let n = sel().count() as u64;
                let mut row = String::new();
                for bi in 0..BEAMS.len() {
                    for ni in 0..NS.len() {
                        let (k, _) = count(sel(), |r| Some(r.ceil[bi][ni]));
                        row.push_str(&format!(" {} |", share(k, n)));
                    }
                }
                line(format!("| {:+.0} | {} | {n} |{row}", s, g.name()));
            }
        }
    }
    let mism = res
        .iter()
        .filter(|r| ceil_on(r) && r.replica_mismatch)
        .count();
    line(format!(
        "\nreplica check: greedy tokens of the replica differ from the engine's characters in {mism} of {ceil_clips} clips"
    ));
    let mut gate_json = serde_json::Value::Null;
    if res.iter().any(|r| r.post.is_some()) {
        line("\n### CallPosterior (T21.7): the gate on these clips\n".to_string());
        let (lines, gj, _) = gate_report(res, cells);
        for l in lines {
            line(l);
        }
        gate_json = gj;
        // accuracy next to raw / tracker / context on the same clips
        line("\n### accuracy on the same clips: raw / tracker covered / context / posterior (% of clips; book group; trap and random below)\n".to_string());
        line("| group | SNR | reps | n | raw % | tracker covered % | context % | posterior % | posterior: callsign in the list % | no candidate % |\n|---|---|---|---:|---:|---:|---:|---:|---:|---:|".to_string());
        for (gi, g) in CallGroup::ALL.iter().enumerate() {
            for &s in &CALLREP_SNRS_DB {
                for rp in 1..=4u32 {
                    let sel = || {
                        res.iter().filter(|r| {
                            r.group == gi && snr(r) == s && reps(r) == rp && r.post.is_some()
                        })
                    };
                    let n = sel().count() as u64;
                    if n == 0 {
                        continue;
                    }
                    let (rk, _) = count(sel(), |r| Some(r.raw_any));
                    let (tk, _) = count(sel(), |r| Some(r.tr_covered));
                    let (ck, cn) = count(sel(), |r| r.ctx_any);
                    let (pk, _) = count(sel(), |r| r.post.as_ref().map(|p| p.correct));
                    let (lk, _) = count(sel(), |r| r.post.as_ref().map(|p| p.rank.is_some()));
                    let (nk, _) = count(sel(), |r| r.post.as_ref().map(|p| p.top.is_none()));
                    line(format!(
                        "| {} | {:+.0} | {rp} | {n} | {} | {} | {} | {} | {} | {} |",
                        g.name(),
                        s,
                        share(rk, n),
                        if rp >= 2 { share(tk, n) } else { "-".into() },
                        if with_ctx { share(ck, cn) } else { "-".into() },
                        share_ci(pk, n),
                        share(lk, n),
                        share(nk, n)
                    ));
                }
            }
        }
        line(
            "\n### reliability of p of the best candidate (after the calibration, if any)\n"
                .to_string(),
        );
        for l in reliability_lines(res) {
            line(l);
        }
        line("\n### swaps on the trap group, same clips: baseline definition (a book word one edit from the callsign in the text) and the T21.7 false swap\n".to_string());
        line("| SNR | n | raw swap % | context swap % | posterior false swap % |\n|---|---:|---:|---:|---:|".to_string());
        for &s in &CALLREP_SNRS_DB {
            let sel = || {
                res.iter()
                    .filter(|r| r.group == 2 && snr(r) == s && r.post.is_some())
            };
            let n = sel().count() as u64;
            if n == 0 {
                continue;
            }
            let (rk, _) = count(sel(), |r| Some(r.raw_swap));
            let (ck, cn) = count(sel(), |r| r.ctx_any.map(|_| r.ctx_swap));
            let (fk, _) = count(sel(), |r| Some(is_false_swap(r)));
            line(format!(
                "| {:+.0} | {n} | {} | {} | {} |",
                s,
                share_ci(rk, n),
                if with_ctx {
                    share_ci(ck, cn)
                } else {
                    "-".into()
                },
                share_ci(fk, n)
            ));
        }
        if let Some(path) = &a.callrep.post_fit_out {
            let pairs: Vec<(f32, bool)> = res
                .iter()
                .filter_map(|r| r.post.as_ref().filter(|p| p.top.is_some()))
                .map(|p| (p.p_raw, p.correct))
                .collect();
            let cal = Calibration::fit(&pairs);
            std::fs::write(path, serde_json::to_string_pretty(&cal)?)
                .with_context(|| format!("writing {}", path.display()))?;
            line(format!(
                "\ncalibration table of {} pairs written to {}",
                pairs.len(),
                path.display()
            ));
        }
    }
    let audio: f64 = res.iter().map(|r| r.audio_s).sum();
    let dec: f64 = res.iter().map(|r| r.decode_s).sum();
    line(format!(
        "clips {}, audio {:.0} s, decode {:.0} s (summed over threads), wall {:.0} s",
        res.len(),
        audio,
        dec,
        wall_s
    ));
    // `--rolling` (T48.4): the counts of the context runs, only when the option acted
    let rolling = res.iter().any(|r| r.rolling.is_some()).then(|| {
        res.iter()
            .filter_map(|r| r.rolling)
            .fold((0u64, 0u64), |s, c| (s.0 + c.0, s.1 + c.1))
    });
    if let Some((late, settled)) = rolling {
        line(format!("rolling: late {late}, settled {settled}"));
    }
    let clips_json: Vec<serde_json::Value> = res
        .iter()
        .map(|r| {
            let c = &cells[r.cell];
            let mut v = json!({
                "cell": c.name, "clip": r.clip, "group": CallGroup::ALL[r.group].name(),
                "separate": r.separate, "call": r.call, "raw_any": r.raw_any,
                "raw_swap": r.raw_swap, "context_swap": r.ctx_swap,
                "words_ok": r.words_ok, "tracker_covered": r.tr_covered,
                "tracker_wrong": r.tr_wrong, "tracker_any_wrong": r.tr_any_wrong,
                "context_any": r.ctx_any,
                "posterior": r.post.as_ref().map(|p| json!({
                    "top": p.top, "p": p.p, "p_raw": p.p_raw,
                    "state": p.state.map(|st| match st {
                        CandState::Heard => "heard",
                        CandState::Supported => "supported",
                        CandState::Suggested => "suggested",
                    }),
                    "in_book": p.in_book, "correct": p.correct, "rank": p.rank,
                    "groups": p.groups, "readings": p.readings, "listed": p.listed,
                    "heard_as": p.heard_as,
                    "false_swap": is_false_swap(r)})),
                "ceiling": ceil_on(r).then(|| json!({
                    "beam16": r.ceil[0], "beam64": r.ceil[1], "n": NS,
                    "transmissions": r.transmissions, "replica_mismatch": r.replica_mismatch})),
            });
            if let (Some((late, settled)), Some(o)) = (r.rolling, v.as_object_mut()) {
                o.insert("rolling_late".to_string(), json!(late));
                o.insert("rolling_settled".to_string(), json!(settled));
            }
            v
        })
        .collect();
    let cells_json: Vec<serde_json::Value> = cells
        .iter()
        .map(|c| {
            json!({"id": c.id, "name": c.name, "snr_db": c.snr_db, "repeats": c.repeats,
                   "key": c.key.name(), "fading": c.fading.name()})
        })
        .collect();
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": res.len() / cells.len().max(1),
        "clip_start": a.clip_start, "seed": CALLREP_SEED, "mode": "fixed",
        "ceiling_clips_per_cell": ceiling_clips, "beams": BEAMS, "n_best": NS,
        "book": {"file": a.scp, "sha256": scp_sha, "entries": book_entries,
                 "members": book.len(), "sendable": book.eligible().len()},
        "context": a.context, "lm": a.lm, "lm_weight": a.lm_weight, "call_bonus": a.call_bonus,
        "tracker_config": {"min_conf": a.tracker.tracker_min_conf, "max_freq_diff_hz": a.tracker.tracker_freq_hz,
                           "max_gap_s": a.tracker.tracker_gap_s},
        "primary_tol_hz": PRIMARY_TOL_HZ, "git_commit": git_commit(),
        "gate_filter": a.callrep.callrep_gate, "cell_filter": a.callrep.callrep_cells,
        "posterior": a.callrep.posterior.then(|| json!({
            "beta": a.callrep.post_beta, "gamma": a.callrep.post_gamma, "delta": a.callrep.post_delta,
            "margin_frames": a.callrep.post_margin, "calibration": a.callrep.post_calibration,
            "gate": gate_json})),
        "cells": cells_json, "clips": clips_json, "wall_s": wall_s,
        "tables_markdown": out,
    });
    if let (Some((late, settled)), Some(o)) = (rolling, result.as_object_mut()) {
        o.insert("rolling".to_string(), json!(true));
        o.insert("rolling_late".to_string(), json!(late));
        o.insert("rolling_settled".to_string(), json!(settled));
    }
    // the word scorer (T48.7): a `words` key only when it is on
    if let Some(o) = result.as_object_mut() {
        crate::engine_args::words_json(context, o);
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}
