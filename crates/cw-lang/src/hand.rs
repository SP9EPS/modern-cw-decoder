//! The hand of the operator under a station of the Learn area (M49, T49.17): two classes, "even" (a keyer, a paddle) and "manual" (a bug,
//! a straight key), from how much the length of the dots of the key mask varies (`EngineEvent::KeyRun`, the same stretches as the bar of
//! dots and dashes). The text is not touched: the class tells how the station is keyed, never what it sends.
//!
//! The rule and the thresholds were written before the code (`docs/QUESTIONS.md`, entry "T49.17 Ręka operatora: decyzja właściciela
//! (propozycja a) i progi przed kodem"); the baseline is `docs/results/m49-e5-pomiary-bazowe.md` (the highest value of an even key 0,052,
//! the lowest of a manual one 0,098) and the measurement `docs/results/m49-e5-wyniki.md`. Both editions use this code: the program
//! directly, the page through the session.

use serde::Serialize;

/// The variation of the length of the dots (standard deviation / mean) from which a key counts as manual; below it the key is even.
pub const HAND_CV_SPLIT: f64 = 0.075;
/// The fewest dots in the window for a class; with fewer nothing is shown.
pub const MIN_DOTS: usize = 12;
/// The longest window, seconds (the same as the trace of speed).
pub const WINDOW_S: f64 = 120.0;

/// The class of the hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HandClass {
    /// The dots have (almost) the same length: a keyer, a paddle.
    Even,
    /// The dots vary: a bug, a straight key.
    Manual,
}

impl HandClass {
    /// The name of the class for the page (`"even"`, `"manual"`).
    pub fn name(self) -> &'static str {
        match self {
            HandClass::Even => "even",
            HandClass::Manual => "manual",
        }
    }
}

/// The class and the number it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Hand {
    /// The class.
    pub class: HandClass,
    /// The variation of the length of the dots (standard deviation / mean).
    pub dot_cv: f64,
    /// The dots it comes from.
    pub dots: usize,
}

/// The median of a sorted slice (the mean of the two middle values for an even count); `0` for an empty one.
fn median_sorted(v: &[f64]) -> f64 {
    let n = v.len();
    match n {
        0 => 0.0,
        _ if n % 2 == 1 => v[n / 2],
        _ => 0.5 * (v[n / 2 - 1] + v[n / 2]),
    }
}

/// The class of the hand from the key-down stretches `(start, end)` of one station (stream time, seconds): the dot is the median of the
/// shorter half of the lengths, the dots are the stretches shorter than two dots, `dot_cv` is their standard deviation (divided by n) over
/// their mean; `dot_cv` below [`HAND_CV_SPLIT`] is [`HandClass::Even`], else [`HandClass::Manual`]. `None` with fewer than [`MIN_DOTS`] dots.
pub fn classify(runs: &[(f64, f64)]) -> Option<Hand> {
    let mut marks: Vec<f64> = runs
        .iter()
        .map(|&(s, e)| e - s)
        .filter(|m| m.is_finite() && *m > 0.0)
        .collect();
    if marks.len() < MIN_DOTS {
        return None;
    }
    marks.sort_by(f64::total_cmp);
    let dot = median_sorted(&marks[..(marks.len() / 2).max(1)]);
    let dots: Vec<f64> = marks.iter().copied().filter(|m| *m < 2.0 * dot).collect();
    if dots.len() < MIN_DOTS {
        return None;
    }
    let n = dots.len() as f64;
    let mean = dots.iter().sum::<f64>() / n;
    let dot_cv = (dots.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt() / mean;
    let class = if dot_cv < HAND_CV_SPLIT {
        HandClass::Even
    } else {
        HandClass::Manual
    };
    Some(Hand {
        class,
        dot_cv,
        dots: dots.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` dots and as many dashes of a 20 WPM key (60 ms unit), each dot lengthened by `jitter(i)` seconds.
    fn runs(n: usize, jitter: impl Fn(usize) -> f64) -> Vec<(f64, f64)> {
        let mut t = 0.0;
        let mut v = Vec::new();
        for i in 0..n {
            let dot = 0.06 + jitter(i);
            v.push((t, t + dot));
            t += dot + 0.06;
            v.push((t, t + 0.18));
            t += 0.18 + 0.06;
        }
        v
    }

    #[test]
    fn a_keyer_is_even_and_a_wobbling_key_is_manual() {
        let even = classify(&runs(20, |i| if i % 2 == 0 { 0.001 } else { -0.001 })).unwrap();
        assert_eq!(even.class, HandClass::Even);
        assert!(even.dot_cv < 0.03, "{even:?}");
        assert_eq!(even.dots, 20);
        let manual = classify(&runs(20, |i| [0.015, -0.012, 0.02, -0.008][i % 4])).unwrap();
        assert_eq!(manual.class, HandClass::Manual);
        assert!(manual.dot_cv > HAND_CV_SPLIT, "{manual:?}");
    }

    #[test]
    fn the_split_is_where_the_baseline_put_it() {
        // a pattern with dot_cv just under and just over 0,075 (dots 60 ms +- 4,4 ms, then +- 4,6 ms; the cv of +-d is d / mean)
        let under = classify(&runs(20, |i| if i % 2 == 0 { 0.0044 } else { -0.0044 })).unwrap();
        let over = classify(&runs(20, |i| if i % 2 == 0 { 0.0046 } else { -0.0046 })).unwrap();
        assert_eq!(under.class, HandClass::Even, "{under:?}");
        assert_eq!(over.class, HandClass::Manual, "{over:?}");
    }

    #[test]
    fn too_few_dots_give_no_class_and_the_class_is_deterministic() {
        assert!(classify(&[]).is_none());
        assert!(classify(&runs(5, |_| 0.0)).is_none(), "5 dots are too few");
        assert!(classify(&runs(11, |_| 0.0)).is_none());
        let r = runs(12, |i| 0.002 * (i % 3) as f64);
        assert!(classify(&r).is_some());
        assert_eq!(classify(&r), classify(&r));
        // stretches that are not finite or have no length are dropped
        let mut bad = runs(11, |_| 0.0);
        bad.push((1.0, f64::NAN));
        bad.push((2.0, 2.0));
        assert!(classify(&bad).is_none());
    }

    #[test]
    fn the_class_has_a_name_for_the_page() {
        assert_eq!(HandClass::Even.name(), "even");
        assert_eq!(HandClass::Manual.name(), "manual");
        let h = classify(&runs(12, |_| 0.0)).unwrap();
        assert!(serde_json::to_string(&h).unwrap().contains("\"even\""));
    }
}
