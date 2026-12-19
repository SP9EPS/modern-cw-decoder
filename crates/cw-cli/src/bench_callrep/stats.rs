//! Shares, intervals, calibration and the gate of the suite.

use super::*;

/// Wilson 95% interval of `k` of `n`.
pub(crate) fn wilson(k: u64, n: u64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (kf, nf, z) = (k as f64, n as f64, 1.96f64);
    let p = kf / nf;
    let d = 1.0 + z * z / nf;
    let c = p + z * z / (2.0 * nf);
    let w = z * (p * (1.0 - p) / nf + z * z / (4.0 * nf * nf)).sqrt();
    ((c - w) / d, (c + w) / d)
}

/// `share` with the 95% Wilson interval, e.g. `48.0 [38-58]`.
pub(super) fn share_ci(k: u64, n: u64) -> String {
    if n == 0 {
        return "-".to_string();
    }
    let (lo, hi) = wilson(k, n);
    format!("{} [{:.0}-{:.0}]", share(k, n), 100.0 * lo, 100.0 * hi)
}

pub(super) fn share(k: u64, n: u64) -> String {
    if n == 0 {
        "-".to_string()
    } else {
        pct(k as f64 / n as f64)
    }
}

/// `(k, n)` over the clips for which `f` gives `Some(hit)`.
pub(super) fn count<'a>(
    it: impl Iterator<Item = &'a ClipRes>,
    f: impl Fn(&ClipRes) -> Option<bool>,
) -> (u64, u64) {
    let (mut k, mut n) = (0, 0);
    for r in it {
        if let Some(h) = f(r) {
            n += 1;
            k += u64::from(h);
        }
    }
    (k, n)
}

/// A `p` at or above this makes a suggested candidate a false swap (plan §3.4).
pub(crate) const FALSE_SWAP_P: f32 = 0.9;

/// A trap clip whose best candidate is a book callsign (so not the callsign) and is listed as
/// anything but a low-`p` suggestion: a false swap (definitions of T21.7).
pub(crate) fn is_false_swap(r: &ClipRes) -> bool {
    r.group == 2
        && r.post.as_ref().is_some_and(|p| {
            p.in_book
                && !p.correct
                && (p.state != Some(CandState::Suggested) || p.p >= FALSE_SWAP_P)
        })
}

/// Expected calibration error of `(p, correct)` pairs: 10 bins of equal width over [0, 1],
/// `Σ n_b/N |accuracy_b − mean p_b|`. No pairs give 0.
pub(crate) fn ece(pairs: &[(f32, bool)]) -> f64 {
    let mut n = [0u64; 10];
    let mut ok = [0u64; 10];
    let mut sum_p = [0f64; 10];
    for &(p, c) in pairs {
        let b = ((f64::from(p) * 10.0) as usize).min(9);
        n[b] += 1;
        ok[b] += u64::from(c);
        sum_p[b] += f64::from(p);
    }
    let total = pairs.len() as f64;
    if pairs.is_empty() {
        return 0.0;
    }
    (0..10)
        .filter(|&b| n[b] > 0)
        .map(|b| {
            let nb = n[b] as f64;
            nb / total * (ok[b] as f64 / nb - sum_p[b] / nb).abs()
        })
        .sum()
}

/// Paired difference of two classifiers on the same clips: `b` clips only the first gets right,
/// `c` only the second, of `n`. Returns `(d, se)` with `d = (b - c) / n` and the standard error
/// from the discordant clips, `var = (b + c - (b - c)^2 / n) / n^2`.
pub(crate) fn paired_diff(b: u64, c: u64, n: u64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 0.0);
    }
    let (bf, cf, nf) = (b as f64, c as f64, n as f64);
    let var = (bf + cf - (bf - cf).powi(2) / nf) / (nf * nf);
    ((bf - cf) / nf, var.max(0.0).sqrt())
}

/// The T21.7 gate on the clips of `res` (items 1-6; item 7 is checked outside): the markdown
/// lines, the JSON of the items, and how many of the items 1-5 pass.
pub(crate) fn gate_report(
    res: &[ClipRes],
    cells: &[CallrepCell],
) -> (Vec<String>, serde_json::Value, u32) {
    let mut lines: Vec<String> = Vec::new();
    let mut items: Vec<serde_json::Value> = Vec::new();
    let mut extra: Vec<serde_json::Value> = Vec::new();
    let snr = |r: &ClipRes| cells[r.cell].snr_db;
    let reps = |r: &ClipRes| cells[r.cell].repeats;
    let with_post: Vec<&ClipRes> = res.iter().filter(|r| r.post.is_some()).collect();
    let ok = |r: &ClipRes| r.post.as_ref().is_some_and(|p| p.correct);
    let mark = |b: bool| if b { "pass" } else { "FAIL" };
    let mut item_pass = [true; 6];
    let mut item_seen = [false; 6];
    let mut add = |lines: &mut Vec<String>,
                   id: usize,
                   name: String,
                   n: u64,
                   value: f64,
                   ci: (f64, f64),
                   thr: &str,
                   pass: bool| {
        item_seen[id] = true;
        item_pass[id] &= pass;
        lines.push(format!(
            "| {} | {name} | {n} | {:.1} [{:.1}-{:.1}] | {thr} | {} |",
            id + 1,
            100.0 * value,
            100.0 * ci.0,
            100.0 * ci.1,
            mark(pass)
        ));
        items.push(
            json!({"item": id + 1, "name": name, "n": n, "value_pct": 100.0 * value,
                          "ci_pct": [100.0 * ci.0, 100.0 * ci.1], "threshold": thr, "pass": pass}),
        );
    };
    lines.push(
        "| item | row | n | value % [95% CI] | threshold | verdict |
|---|---|---:|---:|---|---|"
            .to_string(),
    );
    // 1 and 2: accuracy of the book group
    for (id, s, rp, thr) in [(0usize, -9.0, 2u32, 0.63), (1, -12.0, 4, 0.20)] {
        let sel: Vec<&&ClipRes> = with_post
            .iter()
            .filter(|r| r.group == 0 && snr(r) == s && reps(r) == rp)
            .collect();
        let n = sel.len() as u64;
        let k = sel.iter().filter(|r| ok(r)).count() as u64;
        let (lo, hi) = wilson(k, n);
        let val = if n == 0 { 0.0 } else { k as f64 / n as f64 };
        add(
            &mut lines,
            id,
            format!("book, {s:+.0} dB, {rp} repetitions: accuracy"),
            n,
            val,
            (lo, hi),
            &format!(">= {:.0}", 100.0 * thr),
            n > 0 && val >= thr,
        );
    }
    // 1: the paired comparison with --context (refutes the idea)
    let sel: Vec<&&ClipRes> = with_post
        .iter()
        .filter(|r| r.group == 0 && snr(r) == -9.0 && reps(r) == 2 && r.ctx_any.is_some())
        .collect();
    let n = sel.len() as u64;
    let b = sel
        .iter()
        .filter(|r| ok(r) && r.ctx_any == Some(false))
        .count() as u64;
    let c = sel
        .iter()
        .filter(|r| !ok(r) && r.ctx_any == Some(true))
        .count() as u64;
    let (d, se) = paired_diff(b, c, n);
    let lower = d - 1.645 * se;
    let refuted = n > 0 && lower <= 0.03;
    lines.push(format!(
        "\nbook, -9 dB, 2 repetitions, posterior vs --context on the same {n} clips: posterior only {b}, context only {c}; \
         difference {:.1} pts, one-sided 95% lower bound {:.1} pts; idea {} (refuted when the bound is <= 3.0 pts)\n",
        100.0 * d,
        100.0 * lower,
        if n == 0 { "not measured" } else if refuted { "REFUTED" } else { "not refuted" },
    ));
    extra.push(
        json!({"item": 1, "name": "paired vs context, book -9 dB 2 reps", "n": n,
                      "posterior_only": b, "context_only": c, "diff_pts": 100.0 * d,
                      "lower95_one_sided_pts": 100.0 * lower, "refuted": refuted}),
    );
    // 3: random callsigns, posterior against raw, per SNR
    for &s in &CALLREP_SNRS_DB {
        let sel: Vec<&&ClipRes> = with_post
            .iter()
            .filter(|r| r.group == 1 && snr(r) == s)
            .collect();
        let n = sel.len() as u64;
        let lost = sel.iter().filter(|r| r.raw_any && !ok(r)).count() as u64;
        let won = sel.iter().filter(|r| !r.raw_any && ok(r)).count() as u64;
        let (d, se) = paired_diff(lost, won, n);
        add(
            &mut lines,
            2,
            format!("random, {s:+.0} dB, all repetitions: raw right and posterior wrong {lost}, posterior right and raw wrong {won}: (lost - won)/n"),
            n,
            d,
            (d - 1.96 * se, d + 1.96 * se),
            "<= 1",
            n > 0 && d <= 0.01,
        );
    }
    // 4: false swap on traps
    for &s in &[-9.0, -6.0, -3.0] {
        let sel: Vec<&&ClipRes> = with_post
            .iter()
            .filter(|r| r.group == 2 && snr(r) == s)
            .collect();
        let n = sel.len() as u64;
        let k = sel.iter().filter(|r| is_false_swap(r)).count() as u64;
        let (lo, hi) = wilson(k, n);
        let val = if n == 0 { 0.0 } else { k as f64 / n as f64 };
        add(
            &mut lines,
            3,
            format!("trap, {s:+.0} dB, all repetitions: false swap"),
            n,
            val,
            (lo, hi),
            "<= 2",
            n > 0 && val <= 0.02,
        );
    }
    // 5: precision at 80% coverage per group
    let rows: [(&str, f64, u32, u32, bool); 3] = [
        ("-6 dB, repetitions 3-4", -6.0, 3, 4, true),
        ("-3 dB, repetitions 1-4", -3.0, 1, 4, true),
        ("-9 dB, repetitions 1-4 (report only)", -9.0, 1, 4, false),
    ];
    for (label, s, lo_r, hi_r, required) in rows {
        for (gi, g) in CallGroup::ALL.iter().enumerate() {
            let pairs: Vec<(f32, bool)> = with_post
                .iter()
                .filter(|r| r.group == gi && snr(r) == s && (lo_r..=hi_r).contains(&reps(r)))
                .map(|r| (r.post.as_ref().map_or(0.0, |p| p.p), ok(r)))
                .collect();
            let (k, taken) = precision_at_coverage(&pairs, 0.8);
            let (lo, hi) = wilson(k as u64, taken as u64);
            let val = if taken == 0 {
                0.0
            } else {
                k as f64 / taken as f64
            };
            if required {
                add(
                    &mut lines,
                    4,
                    format!(
                        "{}, {label}: precision at 80% coverage ({} clips)",
                        g.name(),
                        pairs.len()
                    ),
                    taken as u64,
                    val,
                    (lo, hi),
                    ">= 95",
                    taken > 0 && val >= 0.95,
                );
            } else {
                lines.push(format!(
                    "| 5 | {}, {label}: precision at 80% coverage ({} clips) | {taken} | {:.1} [{:.1}-{:.1}] | report | - |",
                    g.name(), pairs.len(), 100.0 * val, 100.0 * lo, 100.0 * hi
                ));
            }
        }
    }
    // 6: ECE of p of the best candidate
    let pairs: Vec<(f32, bool)> = with_post
        .iter()
        .filter_map(|r| {
            r.post
                .as_ref()
                .filter(|p| p.top.is_some())
                .map(|p| (p.p, p.correct))
        })
        .collect();
    let e = ece(&pairs);
    add(
        &mut lines,
        5,
        "all measured clips with a candidate: ECE of p (10 bins)".to_string(),
        pairs.len() as u64,
        e,
        (e, e),
        "<= 5",
        !pairs.is_empty() && e <= 0.05,
    );
    let passed = (0..5).filter(|&i| item_seen[i] && item_pass[i]).count() as u32;
    let seen_ece = item_seen[5] && item_pass[5];
    items.extend(extra);
    lines.push(format!(
        "\nitems 1-5 passed: {passed} of 5 (item 1 by its accuracy row; item 6, ECE: {}; item 7 outside)",
        mark(seen_ece)
    ));
    (
        lines,
        json!({"items": items, "items_1_5_passed": passed, "refuted": refuted}),
        passed,
    )
}
