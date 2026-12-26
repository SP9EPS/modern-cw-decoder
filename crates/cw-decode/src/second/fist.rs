//! The operator: how long the elements are at every speed (SPEC §35, "Operator i czasy").

use super::config::SecondConfig;
use super::level::Mark;
use super::signal::FB;
use std::f64::consts::PI;

/// Length of a dot at 1 WPM (s).
pub(super) const DOT_S: f64 = 1.2;

/// Lengths of the elements over that of a dot, and their relative deviations.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Fist {
    pub dot: f64,
    pub dash: f64,
    pub intra: f64,
    pub letter: f64,
    pub word: f64,
    pub s_dot: f64,
    pub s_dash: f64,
    pub s_intra: f64,
    pub s_letter: f64,
    pub s_word: f64,
    /// Share of elements of an unusual length.
    pub tail: f64,
}

/// Machine keying: its ratios are never adapted.
pub(super) const MACHINE: usize = 0;
/// Anybody: the class of the coarse pass.
pub(super) const ANYBODY: usize = 1;

/// The operator classes.
pub(super) fn classes() -> [Fist; 5] {
    let class = |[dash, intra, letter, word]: [f64; 4], [s, sg, sl, sw]: [f64; 4], tail| Fist {
        dot: 1.0,
        dash,
        intra,
        letter,
        word,
        s_dot: s,
        s_dash: s * 0.9,
        s_intra: sg,
        s_letter: sl,
        s_word: sw,
        tail,
    };
    [
        class([3.0, 1.0, 3.0, 7.0], [0.02, 0.02, 0.03, 0.08], 0.03),
        class([3.1, 1.05, 3.5, 8.5], [0.10, 0.13, 0.25, 0.30], 0.12),
        // a keyer with wide spacing
        class([3.0, 1.0, 4.0, 9.5], [0.03, 0.08, 0.12, 0.18], 0.05),
        // a bug or a straight key with ordinary and with wide spacing
        class([3.2, 1.1, 3.2, 8.0], [0.14, 0.18, 0.18, 0.25], 0.10),
        class([3.7, 1.0, 5.0, 11.5], [0.14, 0.16, 0.18, 0.25], 0.10),
    ]
}

impl Fist {
    /// The ratios and deviations of the elements of a path; those of the class count as some elements more.
    pub fn adapted(&self, e: &Elements) -> Fist {
        let fit = |x: &[f64], mean: f64, s: f64, own: f64| -> (f64, f64) {
            let n = x.len() as f64;
            let m = (x.iter().sum::<f64>() + own * mean) / (n + own);
            let v =
                (x.iter().map(|a| (a / m - 1.0).powi(2)).sum::<f64>() + own * s * s) / (n + own);
            (m, v.sqrt().clamp(0.02, 0.35))
        };
        let mut f = self.clone();
        // the speed takes up a common factor, so the dot stays the unit of the ratios
        (f.dot, f.s_dot) = fit(&e.dots, self.dot, self.s_dot, 10.0);
        (f.dash, f.s_dash) = fit(&e.dashes, self.dash, self.s_dash, 5.0);
        (f.intra, f.s_intra) = fit(&e.intra, self.intra, self.s_intra, 10.0);
        (f.letter, f.s_letter) = fit(&e.letter, self.letter, self.s_letter, 6.0);
        // who squeezes the letters squeezes the words, too
        let word = self.word * f.letter / self.letter;
        (f.word, f.s_word) = fit(&e.word, word, self.s_word, 6.0);
        f
    }
}

/// The elements of a decoded path.
#[derive(Clone, Debug)]
pub(super) struct Elements {
    /// The marks (samples), in the order of time.
    pub marks: Vec<Mark>,
    /// Lengths in dots of the local speed, the last one first.
    pub dots: Vec<f64>,
    pub dashes: Vec<f64>,
    pub intra: Vec<f64>,
    pub letter: Vec<f64>,
    pub word: Vec<f64>,
    /// The slowest and the fastest speed (WPM).
    pub slowest: f64,
    pub fastest: f64,
    /// The speed of most of the elements (WPM, 0 = not known): that of the search,
    pub usual: f64,
    /// and as exactly as the lengths tell it when they are those of a machine.
    pub speed: f64,
}

impl Default for Elements {
    fn default() -> Elements {
        Elements {
            marks: Vec::new(),
            dots: Vec::new(),
            dashes: Vec::new(),
            intra: Vec::new(),
            letter: Vec::new(),
            word: Vec::new(),
            slowest: f64::MAX,
            fastest: 0.0,
            usual: 0.0,
            speed: 0.0,
        }
    }
}

/// The possible lengths of an element (lattice steps, without gaps between them) and `ln P` of each.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Lengths {
    /// The shortest one.
    pub first: usize,
    /// `ln P`, the longest one first: in the order of the moments at which the element may have begun.
    pub ln_p: Vec<f32>,
}

impl Lengths {
    /// Two normal distributions around the mean `mu` (steps): the relative deviation `rel` with the error `quant` of the
    /// lattice, and the share `tail` with the relative deviation `wide`.
    fn new(mu: f64, rel: f64, tail: f64, wide: f64, quant: f64) -> Lengths {
        let s1 = ((rel * mu).powi(2) + quant * quant).sqrt();
        let s2 = (wide * mu).max(s1);
        let normal =
            |d: f64, s: f64| (-0.5 * ((d - mu) / s).powi(2)).exp() / (s * (2.0 * PI).sqrt());
        let a = (0.4 * mu).floor().max(1.0) as usize;
        let b = (2.2 * mu).ceil() as usize;
        let p: Vec<f64> = (a..=b)
            .map(|d| (1.0 - tail) * normal(d as f64, s1) + tail * normal(d as f64, s2))
            .collect();
        let sum: f64 = p.iter().sum();
        let least = 1e-3 * p.iter().copied().fold(0.0, f64::max);
        let below = p.iter().take_while(|p| **p <= least).count();
        let above = p[below..].iter().take_while(|p| **p > least).count();
        Lengths {
            first: a + below,
            ln_p: p[below..below + above]
                .iter()
                .rev()
                .map(|p| (p / sum).ln() as f32)
                .collect(),
        }
    }

    /// The longest one.
    pub fn longest(&self) -> usize {
        self.first + self.ln_p.len() - 1
    }
}

/// The lengths of all elements at one speed.
pub(super) struct Durations {
    pub dot: Lengths,
    pub dash: Lengths,
    pub intra: Lengths,
    pub letter: Lengths,
    pub word: Lengths,
}

/// The lengths at every speed on a lattice of `h` samples.
pub(super) fn durations(wpms: &[f64], f: &Fist, h: usize, cfg: &SecondConfig) -> Vec<Durations> {
    let quant = 0.35 * 2.0 / h as f64 + if h > 2 { 0.2 } else { 0.0 };
    let letter_tail = f.tail + cfg.gap_tail;
    wpms.iter()
        .map(|w| {
            let t = DOT_S / w * FB / h as f64;
            Durations {
                dot: Lengths::new(f.dot * t, f.s_dot, f.tail, 0.25, quant),
                dash: Lengths::new(f.dash * t, f.s_dash, f.tail, 0.25, quant),
                intra: Lengths::new(f.intra * t, f.s_intra, f.tail, 0.3, quant),
                letter: Lengths::new(f.letter * t, f.s_letter, letter_tail, cfg.gap_rel, quant),
                word: Lengths::new(f.word * t, f.s_word, 0.25, 0.4, quant),
            }
        })
        .collect()
}

/// The speeds that may follow that number `v` of `n` between two characters: at most three steps up or down.
#[inline]
pub(super) fn next_speeds(v: usize, n: usize) -> std::ops::Range<usize> {
    v.saturating_sub(3)..(v + 4).min(n)
}

/// Shortest break before the next transmission at every speed (steps of `h` samples).
pub(super) fn breaks(wpms: &[f64], h: usize, cfg: &SecondConfig) -> Vec<usize> {
    wpms.iter()
        .map(|w| (cfg.idle_dots * DOT_S / w * FB / h as f64) as usize)
        .collect()
}

/// Step of the lattice (samples) for speeds up to `fastest` (WPM): about `steps` steps for a dot, each of 4 to 12 ms.
pub(super) fn lattice(fastest: f64, steps: f64) -> usize {
    ((DOT_S / fastest * FB / steps) as usize).clamp(2, 6)
}

/// The speeds from `lo` to `hi` (WPM) with the relative step `step`; `at` is one of them unless it is 0.
pub(super) fn speeds_at(lo: f64, hi: f64, step: f64, at: f64) -> Vec<f64> {
    let lo = lo.max(8.0);
    if at <= lo {
        return speeds(lo, hi, step);
    }
    let below = ((at / lo).ln() / (1.0 + step).ln()).floor();
    speeds((at / (1.0 + step).powf(below)).min(60.0), hi, step)
}

/// The speeds from `lo` to `hi` (WPM) with the relative step `step`.
pub(super) fn speeds(lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let mut v = Vec::new();
    let mut w = lo.max(8.0);
    while w <= hi.min(60.0) {
        v.push(w);
        w *= 1.0 + step;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_gap_follows_the_letter_gap_of_the_operator() {
        let p = &classes()[2];
        let mut e = Elements {
            letter: vec![2.0; 6],
            ..Elements::default()
        };
        let f = p.adapted(&e);
        assert!((f.letter - 3.0).abs() < 1e-9 && (f.word - p.word * 0.75).abs() < 1e-9);
        // word gaps that were seen count as much as before
        e.word = vec![5.0; 6];
        assert!((p.adapted(&e).word - (p.word * 0.75 + 5.0) / 2.0).abs() < 1e-9);
        // nothing seen: the class itself, but no deviation below 2 %
        let f = classes()[MACHINE].adapted(&Elements::default());
        assert!((f.dash - 3.0).abs() < 1e-12 && (f.s_dash - 0.02).abs() < 1e-12);
    }

    #[test]
    fn the_lengths_are_likely_around_the_mean() {
        for f in classes() {
            for h in 2..=6 {
                for d in durations(&speeds(10.0, 50.0, 0.08), &f, h, &SecondConfig::default()) {
                    for x in [&d.dot, &d.dash, &d.intra, &d.letter, &d.word] {
                        let sum: f64 = x.ln_p.iter().map(|p| f64::from(*p).exp()).sum();
                        assert!((0.99..1.0 + 1e-5).contains(&sum), "{sum}");
                        assert!(x.first >= 1 && x.longest() == x.first + x.ln_p.len() - 1);
                        // one peak
                        let up = x.ln_p.windows(2).take_while(|p| p[1] >= p[0]).count();
                        assert!(x.ln_p[up..].windows(2).all(|p| p[1] <= p[0]));
                    }
                }
            }
        }
    }

    #[test]
    fn the_speeds_have_equal_ratios_within_the_limits() {
        let v = speeds(10.0, 50.0, 0.08);
        assert!((v[0] - 10.0).abs() < 1e-12 && v.len() == 21 && v[20] <= 50.0);
        assert!(v.windows(2).all(|w| (w[1] / w[0] - 1.08).abs() < 1e-9));
        let v = speeds(2.0, 100.0, 0.04);
        assert!(v[0] >= 8.0 && v[v.len() - 1] <= 60.0);
        // the speed that was found is one of them
        let v = speeds_at(18.0, 26.0, 0.05, 21.3);
        assert!(v.iter().any(|w| (w - 21.3).abs() < 1e-9) && v[0] >= 18.0 && v[0] < 18.9);
        let same = |x: &[f64], y: &[f64]| {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| (x - y).abs() < 1e-9)
        };
        assert!(same(
            &speeds_at(18.0, 26.0, 0.05, 0.0),
            &speeds(18.0, 26.0, 0.05)
        ));
        // there is always one
        assert!(same(&speeds_at(51.6, 69.6, 0.2, 61.9), &[60.0]));
        // three steps up or down
        let near = [0, 1, 5, 9].map(|v| next_speeds(v, 10));
        assert_eq!(near, [0..4, 0..5, 2..9, 6..10]);
        // five dots of 40 ms are 200 ms
        assert_eq!(breaks(&[30.0], 2, &SecondConfig::default()), [50]);
    }

    #[test]
    fn a_dot_has_about_the_same_number_of_steps_at_every_speed() {
        // dots of 60, 40 and 24 ms, and the limits
        let steps = [20.0, 30.0, 50.0, 10.0, 60.0].map(|w| lattice(w, 6.0));
        assert_eq!(steps, [5, 3, 2, 6, 2]);
    }
}
