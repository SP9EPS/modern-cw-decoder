#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The thresholds F1-F5 of Farnsworth in the Learn area (T49.20), written in `docs/QUESTIONS.md` before the code (2026-12-15) and not changed
//! after the first result. The audio is synthetic keyed CW (a 600 Hz tone with 5 ms edges over a low noise) of random text; the key stretches
//! given to the planner are the true ones. Every test prints its numbers; `docs/results/t4920-farnsworth.md` has them with the commit.

use cw_core::rng::Rng;
use cw_stretch::farnsworth::{plan, Farnsworth, Gap};
use std::f64::consts::PI;

const FS: f64 = 8000.0;
const MORSE: [&str; 26] = [
    ".-", "-...", "-.-.", "-..", ".", "..-.", "--.", "....", "..", ".---", "-.-", ".-..", "--",
    "-.", "---", ".--.", "--.-", ".-.", "...", "-", "..-", "...-", ".--", "-..-", "-.--", "--..",
];

/// Keyed audio of `chars` random letters at `wpm` and its key stretches (seconds).
fn keyed(wpm: f64, chars: usize, seed: u64) -> (Vec<f32>, Vec<(f64, f64)>) {
    let u = 1.2 / wpm;
    let mut rng = Rng::from_seed(seed);
    let mut runs = Vec::new();
    let mut t = 0.5;
    for c in 0..chars {
        let m = MORSE[(rng.next_u64() % 26) as usize];
        for (k, e) in m.chars().enumerate() {
            let d = if e == '.' { u } else { 3.0 * u };
            runs.push((t, t + d));
            t += d + if k + 1 < m.len() { u } else { 0.0 };
        }
        // after every 4th letter a word gap, else a character gap
        t += if c % 4 == 3 { 7.0 * u } else { 3.0 * u };
    }
    let n = ((t + 0.5) * FS) as usize;
    let mut x: Vec<f32> = (0..n).map(|_| (0.01 * rng.normal()) as f32).collect();
    let edge = 0.005;
    for &(a, b) in &runs {
        let (i0, i1) = ((a * FS) as usize, (b * FS) as usize);
        for (i, v) in x.iter_mut().enumerate().take(i1.min(n)).skip(i0) {
            let tt = i as f64 / FS;
            let env = ((tt - a) / edge)
                .clamp(0.0, 1.0)
                .min(((b - tt) / edge).clamp(0.0, 1.0));
            let env = 0.5 - 0.5 * (PI * env).cos();
            *v += (0.5 * env * (2.0 * PI * 600.0 * tt).sin()) as f32;
        }
    }
    (x, runs)
}

fn stream(x: &[f32], p: &[Gap], block: usize) -> Vec<f32> {
    let mut f = Farnsworth::new();
    f.set_plan(p.to_vec());
    let mut y = Vec::new();
    for (k, b) in x.chunks(block).enumerate() {
        f.push_at((k * block) as u64, b, &mut y);
    }
    y
}

/// The lengths (seconds) of the quiet stretches between tone bursts in `v`: an envelope of 1 ms steps against half the tone.
fn quiet_lengths(v: &[f32]) -> Vec<f64> {
    let step = 8;
    let mut out = Vec::new();
    let mut quiet_from: Option<usize> = None;
    let mut seen_tone = false;
    for (k, w) in v.chunks(step).enumerate() {
        let peak = w.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        if peak > 0.25 {
            if let (Some(q), true) = (quiet_from, seen_tone) {
                out.push((k - q) as f64 * step as f64 / FS);
            }
            quiet_from = None;
            seen_tone = true;
        } else if quiet_from.is_none() {
            quiet_from = Some(k);
        }
    }
    out
}

#[test]
fn f1_the_stretched_gaps_are_the_factor_times_longer_within_5_percent() {
    let mut worst: f64 = 0.0;
    for (wpm, seed) in [(15.0, 1u64), (20.0, 2), (30.0, 3)] {
        for f in [1.5, 2.0, 3.0] {
            let (x, runs) = keyed(wpm, 60, seed);
            let p = plan(&runs, f, f);
            assert!(p.len() > 30, "{wpm} {f}: {}", p.len());
            let y = stream(&x, &p, 400);
            let added: u64 = p.iter().map(|g| g.extra).sum();
            assert_eq!(y.len() as u64, x.len() as u64 + added);
            // the quiet stretches of the input and the output, burst by burst: an element gap (1 u) stays, the others grow
            let (qi, qo) = (quiet_lengths(&x), quiet_lengths(&y));
            assert_eq!(qi.len(), qo.len());
            let u = 1.2 / wpm;
            let mut checked = 0;
            for (a, b) in qi.iter().zip(&qo) {
                if *a < 2.0 * u {
                    assert!((b - a).abs() < 0.002, "an element gap changed: {a} -> {b}");
                } else {
                    let want = f * a;
                    let err = (b - want).abs() / want;
                    worst = worst.max(err);
                    assert!(err <= 0.05, "{wpm} WPM x{f}: {a} -> {b}, want {want}");
                    checked += 1;
                }
            }
            assert!(checked > 30);
        }
    }
    println!(
        "F1: the worst error of a stretched gap {:.2} % (limit 5 %)",
        worst * 100.0
    );
}

#[test]
fn f2_the_characters_are_bit_for_bit_and_the_blocks_make_no_difference() {
    let (x, runs) = keyed(20.0, 60, 4);
    let p = plan(&runs, 2.0, 3.0);
    let y = stream(&x, &p, 4096);
    let mut src = 0usize;
    let mut dst = 0usize;
    let mut exact = 0usize;
    for g in &p {
        let n = g.start as usize - src;
        assert_eq!(
            &y[dst..dst + n],
            &x[src..src + n],
            "before the gap at {}",
            g.start
        );
        exact += n;
        dst += n + (g.end - g.start + g.extra) as usize;
        src = g.end as usize;
    }
    assert_eq!(&y[dst..], &x[src..]);
    exact += x.len() - src;
    for b in [1usize, 7, 400] {
        assert_eq!(y, stream(&x, &p, b), "block {b}");
    }
    println!("F2: {exact} samples outside the gaps, all equal; the blocks 1, 7, 400 and 4096 give the same bits");
}

#[test]
fn f3_the_gap_edges_have_no_click() {
    let (x, runs) = keyed(20.0, 60, 5);
    let p = plan(&runs, 2.0, 2.0);
    let y = stream(&x, &p, 400);
    let jump = |v: &[f32], c: usize| {
        (c - 16..c + 16)
            .map(|i| (v[i] - v[i - 1]).abs())
            .fold(0.0f32, f32::max)
    };
    let mut worst: f32 = 0.0;
    let mut added = 0usize;
    for g in &p {
        let (a, b) = (jump(&x, g.start as usize), jump(&x, g.end as usize));
        let (ya, yb) = (
            jump(&y, g.start as usize + added),
            jump(&y, (g.end + g.extra) as usize + added),
        );
        worst = worst.max(ya / a.max(1e-6)).max(yb / b.max(1e-6));
        added += g.extra as usize;
    }
    println!("F3: the largest jump at an edge is {worst:.2} x the jump of the input (limit 2.0)");
    assert!(worst <= 2.0, "{worst}");
}

#[test]
fn f4_when_it_is_not_sure_the_sound_is_as_it_was() {
    let (x, runs) = keyed(20.0, 40, 6);
    // factor 1, no plan, too few stretches
    assert_eq!(stream(&x, &plan(&runs, 1.0, 1.0), 400), x);
    assert_eq!(stream(&x, &[], 400), x);
    assert!(plan(&runs[..8], 3.0, 3.0).is_empty());
    // starting inside the first gap: that gap is played as it is, the later ones still grow
    let p = plan(&runs, 2.0, 2.0);
    let g = p[0];
    let from = (g.start + 10) as usize;
    let mut f = Farnsworth::new();
    f.set_plan(p.clone());
    let mut y = Vec::new();
    f.push_at(from as u64, &x[from..], &mut y);
    let added: u64 = p[1..].iter().map(|g| g.extra).sum();
    assert_eq!(y.len() as u64, (x.len() - from) as u64 + added);
    assert_eq!(&y[..(g.end as usize - from)], &x[from..g.end as usize]);
}

#[test]
fn f5_the_map_to_the_source_is_monotone_and_exact_outside_the_gaps() {
    let (x, runs) = keyed(20.0, 40, 7);
    let p = plan(&runs, 2.0, 2.0);
    let mut f = Farnsworth::new();
    f.set_plan(p.clone());
    let mut y = Vec::new();
    for (k, b) in x.chunks(400).enumerate() {
        f.push_at((k * 400) as u64, b, &mut y);
    }
    let mut last = -1.0;
    let mut added = 0u64;
    let mut worst: f64 = 0.0;
    for g in &p {
        // a sample before the gap and one after it
        let (fo_a, fo_b) = (g.start - 5 + added, g.end + g.extra + 5 + added);
        worst = worst.max((f.to_source(fo_a as f64) - (g.start - 5) as f64).abs());
        worst = worst.max((f.to_source(fo_b as f64) - (g.end + 5) as f64).abs());
        // inside the added sound the source is at the middle of the gap
        let mid = (g.start + g.end) as f64 / 2.0;
        let inside = f.to_source(
            (g.start + added) as f64 + (g.end - g.start) as f64 / 2.0 + g.extra as f64 / 2.0,
        );
        worst = worst.max((inside - mid).abs());
        assert!(f.to_source(fo_a as f64) >= last);
        last = f.to_source(fo_b as f64);
        added += g.extra;
    }
    println!("F5: the largest error of the map {worst:.2} samples (limit 1)");
    assert!(worst <= 1.0, "{worst}");
}

/// The fixed vector shared with the page: `tools/web/test-stretch.mjs` makes the same signal and plan in JavaScript, runs the wasm build of the
/// same code and must get this hash of the bits of the output (FNV-1a over the 32-bit words).
#[test]
fn f6_the_vector_of_the_page() {
    let x: Vec<f32> = (0..20000usize)
        .map(|i| ((i * 7919 % 211) as f32 / 211.0 - 0.5) * 0.4)
        .collect();
    let p = vec![
        Gap {
            start: 2000,
            end: 2900,
            extra: 450,
        },
        Gap {
            start: 9000,
            end: 10600,
            extra: 1600,
        },
        Gap {
            start: 15000,
            end: 15400,
            extra: 800,
        },
    ];
    let y = stream(&x, &p, 400);
    let mut h: u32 = 0x811c_9dc5;
    for v in &y {
        for b in v.to_bits().to_le_bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
    }
    println!("F6: {} samples, FNV-1a {h:#010x}", y.len());
    assert_eq!(y.len(), 20000 + 450 + 1600 + 800);
    assert_eq!(h, HASH);
}
const HASH: u32 = 0x6c55_a222;
