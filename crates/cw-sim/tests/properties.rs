#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Property tests for cw-sim (Q2): seeds 0..N, failures report the seed.

use cw_core::morse::pattern;
use cw_core::rng::Rng;
use cw_core::token::encode_lossy;
use cw_sim::dist::{sample_fist, sample_scenario, ScenarioDist};
use cw_sim::keying::{key_text, FistKind};
use cw_sim::render::{key_mask, render};
use cw_sim::textgen::gen_text_for_duration;

const N: u64 = 300;

#[test]
fn keying_is_ordered_and_complete() {
    let kinds = [
        FistKind::Machine,
        FistKind::Paddle,
        FistKind::Bug,
        FistKind::Straight,
    ];
    for seed in 0..N {
        let mut rng = Rng::from_seed(seed);
        let wpm = rng.range(10.0, 50.0);
        let fist = sample_fist(kinds[(seed % 4) as usize], wpm, &mut rng);
        let w = [1.0; 8];
        let text = gen_text_for_duration(&w, wpm, 2.0, 8.0, &mut rng).text;
        let tokens = encode_lossy(&text);
        let k = key_text(&tokens, &fist, &mut rng.fork(1));
        for pair in k.marks.windows(2) {
            assert!(
                pair[0].t_on < pair[0].t_off && pair[0].t_off <= pair[1].t_on,
                "seed {seed}"
            );
        }
        for pair in k.chars.windows(2) {
            assert!(pair[0].t_end <= pair[1].t_start, "seed {seed}");
        }
        let n_marks: usize = tokens
            .iter()
            .filter_map(|&t| pattern(t))
            .map(str::len)
            .sum();
        assert_eq!(k.marks.len(), n_marks, "seed {seed}");
        assert!(
            k.duration_s.is_finite() && k.duration_s > 0.0,
            "seed {seed}"
        );
    }
}

#[test]
fn render_is_sane_and_labels_fit() {
    let dist = ScenarioDist::train_v1();
    for seed in 0..N {
        let sc = sample_scenario(&dist, seed);
        let (x, l) = render(&sc);
        assert!(
            x.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
            "seed {seed}"
        );
        assert_eq!(
            x.len(),
            (l.duration_s * 8000.0).ceil() as usize,
            "seed {seed}"
        );
        for m in &l.marks {
            assert!(
                m.t_on >= 0.0 && m.t_off <= l.duration_s + 1e-9,
                "seed {seed}"
            );
        }
        for c in &l.chars {
            assert!(
                c.t_start >= 0.0 && c.t_end <= l.duration_s + 1e-9,
                "seed {seed}"
            );
        }
        // key mask: ones * 4 ms matches the total key-down time within 4 ms per mark
        let n_frames = (l.duration_s * 250.0).ceil() as usize + 5;
        let mask = key_mask(&l, n_frames);
        let ones = mask.iter().filter(|&&v| v == 1).count() as f64 * 0.004;
        let total: f64 = l.marks.iter().map(|m| m.t_off - m.t_on).sum();
        let tol = 0.004 * l.marks.len() as f64 + 1e-9;
        assert!(
            (ones - total).abs() <= tol,
            "seed {seed}: {ones} vs {total}"
        );
    }
}
