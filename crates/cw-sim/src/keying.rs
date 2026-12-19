//! Keying: tokens -> key-down times with an operator "fist" model (T1.1).

use cw_core::morse;
use cw_core::rng::Rng;
use cw_core::token::SPACE;
use serde::{Deserialize, Serialize};

/// Kind of keying device (informational).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FistKind {
    /// Computer-generated keying.
    Machine,
    /// Iambic paddle.
    Paddle,
    /// Semi-automatic key.
    Bug,
    /// Straight key.
    Straight,
}

/// Persistent habits of a hand-keying operator (T11.2): what stays the same through a whole
/// transmission, unlike the independent per-element jitter of the plain model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    /// First-order autocorrelation (0 to 0.99) of the relative deviations of consecutive marks,
    /// and separately of consecutive gaps (an AR(1) process with the same marginal std-dev as the
    /// plain jitter). `0` behaves like independent jitter; a high value means slow wandering.
    pub corr: f64,
    /// Constant scale of every dit (a habit: dits a little short or long); `1.0` is nominal.
    pub dit_scale: f64,
}

/// One long break inside a transmission (`train-v4`, SPEC §15.3): the operator stops keying at a
/// word boundary and resumes later. The text (and so the label) is unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    /// Index of the word gap that is lengthened (0 = the gap after the first word).
    pub word: usize,
    /// Seconds added to that word gap.
    pub seconds: f64,
}

/// Fused letters (`train-v8`, SPEC §15.10): an operator who sends two letters of a word with
/// almost no gap between them (`UR` heard as `C`). The text (and so the label) is unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fuse {
    /// Probability that the gap at one character boundary inside a word is a fused one.
    pub p: f64,
    /// Range in dits (min, max) of a fused gap, drawn uniformly instead of `Fist::char_gap`.
    pub gap: (f64, f64),
    /// Seed of the own random stream of the fuse decisions (`key_text` takes nothing from the
    /// `rng` argument for them).
    pub seed: u64,
}

/// Operator keying style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fist {
    /// Informational only; behaviour comes from the numbers below.
    pub kind: FistKind,
    /// Nominal speed.
    pub wpm: f64,
    /// Dah length in dits (nominal 3.0).
    pub dah_ratio: f64,
    /// Gap inside a character in dits (nominal 1.0).
    pub intra_gap: f64,
    /// Gap between characters in dits (nominal 3.0).
    pub char_gap: f64,
    /// Gap between words in dits (nominal 7.0).
    pub word_gap: f64,
    /// Relative std-dev of mark lengths.
    pub jitter_mark: f64,
    /// Relative std-dev of gap lengths.
    pub jitter_gap: f64,
    /// Std-dev of the log-speed random walk per character.
    pub wpm_drift: f64,
    /// Persistent habits (T11.2); `None` for the original model, whose draws and JSON are
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habit: Option<Habit>,
    /// A long break at one word gap; `None` for every preset before `train-v4` (draws and JSON
    /// unchanged). Takes no random draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<Pause>,
    /// Fused letters (`train-v8`); `None` for every earlier preset (draws and JSON unchanged).
    /// Takes no draws from the `rng` of [`key_text`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuse: Option<Fuse>,
    /// Stretched letter gaps (`train-v10-draft` counter-examples, T47.15, SPEC §15.15): a long gap
    /// *inside* a word, in dits like a word gap, so the space between words cannot be told from the
    /// gap length alone. Same shape as [`Fuse`]; `None` for every earlier preset (draws and JSON
    /// unchanged). Takes no draws from the `rng` of [`key_text`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch: Option<Fuse>,
}

impl Fist {
    /// Nominal ratios, zero jitter, zero drift.
    pub fn machine(wpm: f64) -> Fist {
        Fist {
            kind: FistKind::Machine,
            wpm,
            dah_ratio: 3.0,
            intra_gap: 1.0,
            char_gap: 3.0,
            word_gap: 7.0,
            jitter_mark: 0.0,
            jitter_gap: 0.0,
            wpm_drift: 0.0,
            habit: None,
            pause: None,
            fuse: None,
            stretch: None,
        }
    }
}

/// One key-down interval in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Key-down time.
    pub t_on: f64,
    /// Key-up time.
    pub t_off: f64,
}

/// Time span of one keyed character.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharSpan {
    /// Token id.
    pub token: u8,
    /// Start of the first mark.
    pub t_start: f64,
    /// End of the last mark.
    pub t_end: f64,
}

/// Result of keying a text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keying {
    /// Key-down intervals.
    pub marks: Vec<Mark>,
    /// Character spans.
    pub chars: Vec<CharSpan>,
    /// End time of the last mark.
    pub duration_s: f64,
}

/// Convert tokens to key-down times. The order of random draws is part of the spec.
///
/// Without `fist.habit` every relative deviation is an independent draw (the original model).
/// With it the deviations of marks (and, separately, of gaps) follow an AR(1) process with the
/// same marginal std-dev, and every dit is scaled by `dit_scale`; the number and order of random
/// draws is the same. `fist.fuse` shortens some character gaps inside words from its own random
/// stream, so the draws from `rng` are the same with and without it.
pub fn key_text(tokens: &[u8], fist: &Fist, rng: &mut Rng) -> Keying {
    let mut k = Keying::default();
    let mut t = 0.0f64;
    let mut speed = fist.wpm;
    let mut pending: Option<f64> = None;
    let rho = fist.habit.as_ref().map(|h| h.corr.clamp(0.0, 0.99));
    let dit_scale = fist.habit.as_ref().map_or(1.0, |h| h.dit_scale);
    let (mut z_mark, mut z_gap) = (0.0f64, 0.0f64);
    let mut word_gaps = 0usize;
    let mut after_space = false;
    // own stream: the fuse decisions never touch `rng`
    let mut fuse_rng = fist.fuse.as_ref().map(|f| Rng::from_seed(f.seed));
    // and the stretch decisions have their own stream too
    let mut stretch_rng = fist.stretch.as_ref().map(|f| Rng::from_seed(f.seed));
    let jit = |sigma: f64, state: &mut f64, rng: &mut Rng| {
        let n = rng.normal();
        match rho {
            None => (1.0 + sigma * n).max(0.3),
            Some(r) => {
                *state = r * *state + (1.0 - r * r).sqrt() * n;
                (1.0 + sigma * *state).max(0.3)
            }
        }
    };
    for &token in tokens {
        if token == SPACE {
            if pending.is_some() {
                pending = Some(fist.word_gap);
                after_space = true;
            }
            continue;
        }
        let Some(pattern) = morse::pattern(token) else {
            continue;
        };
        let d = cw_core::morse::dit_seconds(speed);
        if let Some(mut g) = pending {
            if !after_space {
                if let (Some(fu), Some(fr)) = (fist.fuse.as_ref(), fuse_rng.as_mut()) {
                    if fr.bool(fu.p) {
                        g = fr.range(fu.gap.0, fu.gap.1);
                    }
                }
                if let (Some(st), Some(sr)) = (fist.stretch.as_ref(), stretch_rng.as_mut()) {
                    if sr.bool(st.p) {
                        g = sr.range(st.gap.0, st.gap.1);
                    }
                }
            }
            t += g * d * jit(fist.jitter_gap, &mut z_gap, rng);
            if after_space {
                if let Some(p) = fist.pause.as_ref().filter(|p| p.word == word_gaps) {
                    t += p.seconds.max(0.0);
                }
                word_gaps += 1;
            }
        }
        after_space = false;
        let t_start = t;
        for (i, element) in pattern.chars().enumerate() {
            if i > 0 {
                t += fist.intra_gap * d * jit(fist.jitter_gap, &mut z_gap, rng);
            }
            let ratio = if element == '-' {
                fist.dah_ratio
            } else {
                dit_scale
            };
            let len = ratio * d * jit(fist.jitter_mark, &mut z_mark, rng);
            k.marks.push(Mark {
                t_on: t,
                t_off: t + len,
            });
            t += len;
        }
        k.chars.push(CharSpan {
            token,
            t_start,
            t_end: t,
        });
        pending = Some(fist.char_gap);
        speed =
            (speed * (fist.wpm_drift * rng.normal()).exp()).clamp(0.7 * fist.wpm, 1.4 * fist.wpm);
    }
    k.duration_s = t;
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn key(text: &str, fist: &Fist, seed: u64) -> Keying {
        key_text(&encode(text).unwrap(), fist, &mut Rng::from_seed(seed))
    }

    fn jittery() -> Fist {
        Fist {
            jitter_mark: 0.2,
            jitter_gap: 0.2,
            wpm_drift: 0.05,
            ..Fist::machine(20.0)
        }
    }

    #[test]
    fn pause_lengthens_one_word_gap_and_changes_nothing_else() {
        let plain = jittery();
        let paused = Fist {
            pause: Some(Pause {
                word: 1,
                seconds: 7.5,
            }),
            ..jittery()
        };
        let a = key("CQ TEST DE SP9ABC", &plain, 5);
        let b = key("CQ TEST DE SP9ABC", &paused, 5);
        assert_eq!(a.chars.len(), b.chars.len());
        // characters of the first two words (C Q T E S T) keep their times, the rest move by 7.5 s
        for (i, (x, y)) in a.chars.iter().zip(&b.chars).enumerate() {
            let shift = if i < 6 { 0.0 } else { 7.5 };
            assert!((y.t_start - x.t_start - shift).abs() < 1e-9, "char {i}");
            assert!((y.t_end - x.t_end - shift).abs() < 1e-9, "char {i}");
        }
        assert!((b.duration_s - a.duration_s - 7.5).abs() < 1e-9);
        // a word index past the last gap does nothing
        let none = Fist {
            pause: Some(Pause {
                word: 3,
                seconds: 7.5,
            }),
            ..jittery()
        };
        assert_eq!(key("CQ TEST DE SP9ABC", &none, 5), a);
    }

    #[test]
    fn fuse_is_not_serialised_when_absent_and_old_json_loads() {
        let f = Fist::machine(20.0);
        let j = serde_json::to_string(&f).unwrap();
        assert!(!j.contains("fuse"));
        assert_eq!(serde_json::from_str::<Fist>(&j).unwrap(), f);
        let g = Fist {
            fuse: Some(Fuse {
                p: 0.5,
                gap: (1.0, 2.0),
                seed: 3,
            }),
            ..f
        };
        let j = serde_json::to_string(&g).unwrap();
        assert!(j.contains("fuse"));
        assert_eq!(serde_json::from_str::<Fist>(&j).unwrap(), g);
    }

    #[test]
    fn stretch_lengthens_only_gaps_inside_words_and_leaves_the_rng_alone() {
        let plain = Fist::machine(20.0);
        let stretched = Fist {
            stretch: Some(Fuse {
                p: 1.0,
                gap: (6.0, 9.0),
                seed: 11,
            }),
            ..Fist::machine(20.0)
        };
        assert!(!serde_json::to_string(&plain).unwrap().contains("stretch"));
        let j = serde_json::to_string(&stretched).unwrap();
        assert_eq!(serde_json::from_str::<Fist>(&j).unwrap(), stretched);
        let tokens = encode("UR UR").unwrap();
        let (mut ra, mut rb) = (Rng::from_seed(4), Rng::from_seed(4));
        let a = key_text(&tokens, &plain, &mut ra);
        let b = key_text(&tokens, &stretched, &mut rb);
        assert_eq!(ra.next_u64(), rb.next_u64());
        let d = 0.06;
        let gap = |k: &Keying, i: usize| k.chars[i + 1].t_start - k.chars[i].t_end;
        let g = gap(&b, 0) / d;
        assert!((6.0 - 1e-9..=9.0 + 1e-9).contains(&g), "{g}");
        // the word gap is untouched
        assert!((gap(&b, 1) - 7.0 * d).abs() < 1e-9);
        assert!((gap(&a, 0) - 3.0 * d).abs() < 1e-9);
        // p = 0 changes nothing
        let none = Fist {
            stretch: Some(Fuse {
                p: 0.0,
                gap: (6.0, 9.0),
                seed: 11,
            }),
            ..Fist::machine(20.0)
        };
        assert_eq!(key_text(&tokens, &none, &mut Rng::from_seed(4)), a);
    }

    #[test]
    fn fuse_shortens_only_gaps_inside_words_and_leaves_the_rng_alone() {
        let plain = Fist::machine(20.0);
        let fused = Fist {
            fuse: Some(Fuse {
                p: 1.0,
                gap: (1.0, 2.0),
                seed: 7,
            }),
            ..Fist::machine(20.0)
        };
        let tokens = encode("UR UR").unwrap();
        let (mut ra, mut rb) = (Rng::from_seed(4), Rng::from_seed(4));
        let a = key_text(&tokens, &plain, &mut ra);
        let b = key_text(&tokens, &fused, &mut rb);
        assert_eq!(ra.next_u64(), rb.next_u64());
        let d = 0.06;
        let gap = |k: &Keying, i: usize| k.chars[i + 1].t_start - k.chars[i].t_end;
        assert!((gap(&a, 0) - 3.0 * d).abs() < 1e-9);
        let g = gap(&b, 0) / d;
        assert!((1.0 - 1e-9..=2.0 + 1e-9).contains(&g), "{g}");
        // the word gap is untouched
        assert!((gap(&a, 1) - 7.0 * d).abs() < 1e-9);
        assert!((gap(&b, 1) - 7.0 * d).abs() < 1e-9);
        // p = 0 changes nothing
        let none = Fist {
            fuse: Some(Fuse {
                p: 0.0,
                gap: (1.0, 2.0),
                seed: 7,
            }),
            ..Fist::machine(20.0)
        };
        assert_eq!(key_text(&tokens, &none, &mut Rng::from_seed(4)), a);
    }

    #[test]
    fn paris() {
        let k = key("PARIS PARIS", &Fist::machine(20.0), 1);
        assert!((k.chars[5].t_start - 3.0).abs() < 1e-9);
        assert!((k.duration_s - 5.58).abs() < 1e-9);
    }

    #[test]
    fn simple_chars() {
        let k = key("E", &Fist::machine(12.0), 1);
        assert_eq!(k.marks.len(), 1);
        assert!((k.marks[0].t_off - 0.1).abs() < 1e-12 && k.marks[0].t_on.abs() < 1e-12);
        let k = key("A", &Fist::machine(20.0), 1);
        assert!((k.marks[0].t_off - 0.06).abs() < 1e-12);
        assert!((k.marks[1].t_on - 0.12).abs() < 1e-12);
        assert!((k.marks[1].t_off - 0.30).abs() < 1e-12);
    }

    #[test]
    fn counts() {
        let k = key("CQ DE SP9ABC", &Fist::machine(20.0), 1);
        assert_eq!(k.chars.len(), 10);
        let n: usize = encode("CQ DE SP9ABC")
            .unwrap()
            .iter()
            .filter_map(|&t| morse::pattern(t))
            .map(str::len)
            .sum();
        assert_eq!(k.marks.len(), n);
    }

    #[test]
    fn jitter_marks_ordered_and_long_enough() {
        let f = jittery();
        for seed in 0..50 {
            let k = key("CQ CQ DE SP9ABC SP9ABC K", &f, seed);
            let min_len = 0.3 * 1.2 / (1.4 * f.wpm);
            for (i, m) in k.marks.iter().enumerate() {
                assert!(m.t_off - m.t_on >= min_len - 1e-12, "seed {seed}");
                if let Some(n) = k.marks.get(i + 1) {
                    assert!(m.t_off <= n.t_on, "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn jitter_floor_at_current_speed() {
        let f = Fist {
            jitter_mark: 0.8,
            jitter_gap: 0.8,
            ..Fist::machine(20.0)
        };
        let d = 0.06;
        for (tok, ratio) in [(6u8, 1.0), (21u8, 3.0)] {
            let k = key_text(&vec![tok; 500], &f, &mut Rng::from_seed(9));
            let min = k
                .marks
                .iter()
                .map(|m| m.t_off - m.t_on)
                .fold(f64::MAX, f64::min);
            assert!(min >= 0.3 * ratio * d - 1e-12);
            assert!(min < 0.31 * ratio * d, "floor never reached: {min}");
            for w in k.marks.windows(2) {
                assert!(w[1].t_on - w[0].t_off >= 0.3 * 3.0 * d - 1e-12);
            }
        }
    }

    #[test]
    fn determinism() {
        let f = jittery();
        assert_eq!(key("CQ TEST", &f, 5), key("CQ TEST", &f, 5));
        assert_ne!(key("CQ TEST", &f, 5), key("CQ TEST", &f, 6));
    }

    #[test]
    fn dah_ratio() {
        let f = Fist {
            dah_ratio: 4.0,
            ..Fist::machine(20.0)
        };
        let k = key("T", &f, 1);
        assert!((k.marks[0].t_off - 0.24).abs() < 1e-12);
    }

    #[test]
    fn empty() {
        assert_eq!(key("", &Fist::machine(20.0), 1), Keying::default());
        let k = key_text(
            &[SPACE, SPACE],
            &Fist::machine(20.0),
            &mut Rng::from_seed(1),
        );
        assert_eq!(k, Keying::default());
    }

    #[test]
    fn mark_jitter_statistics() {
        let f = Fist {
            jitter_mark: 0.1,
            ..Fist::machine(20.0)
        };
        let tokens = vec![6u8; 2000];
        let k = key_text(&tokens, &f, &mut Rng::from_seed(2));
        let l: Vec<f64> = k.marks.iter().map(|m| m.t_off - m.t_on).collect();
        let mean = l.iter().sum::<f64>() / l.len() as f64;
        let sd = (l.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / l.len() as f64).sqrt();
        assert!((sd / mean - 0.1).abs() < 0.02);
    }
    fn habit_fist(corr: f64, dit_scale: f64) -> Fist {
        Fist {
            jitter_mark: 0.15,
            jitter_gap: 0.15,
            habit: Some(Habit { corr, dit_scale }),
            ..Fist::machine(20.0)
        }
    }

    /// Relative deviations `len / nominal - 1` of dahs of a long keyed stream of `T` tokens.
    fn dah_deviations(f: &Fist, n: usize, seed: u64) -> Vec<f64> {
        let k = key_text(&vec![21u8; n], f, &mut Rng::from_seed(seed));
        let nominal = f.dah_ratio * 1.2 / f.wpm;
        k.marks
            .iter()
            .map(|m| (m.t_off - m.t_on) / nominal - 1.0)
            .collect()
    }

    #[test]
    fn habit_none_is_the_original_model() {
        // the same draws and the same numbers as the model without the field
        let f = jittery();
        assert!(f.habit.is_none());
        let g = Fist {
            habit: Some(Habit {
                corr: 0.0,
                dit_scale: 1.0,
            }),
            ..jittery()
        };
        // zero correlation and unit dit scale reproduce the independent model exactly
        assert_eq!(
            key("CQ TEST DE SP9ABC", &f, 3),
            key("CQ TEST DE SP9ABC", &g, 3)
        );
    }

    #[test]
    fn habit_is_not_serialised_when_absent() {
        let j = serde_json::to_string(&Fist::machine(20.0)).unwrap();
        assert!(!j.contains("habit"));
        let h = serde_json::to_string(&habit_fist(0.5, 1.0)).unwrap();
        assert!(h.contains("habit"));
        let back: Fist = serde_json::from_str(&h).unwrap();
        assert_eq!(back, habit_fist(0.5, 1.0));
        // an old scenario JSON (no `habit`) still loads
        let old: Fist = serde_json::from_str(&j).unwrap();
        assert!(old.habit.is_none());
    }

    #[test]
    fn habit_keeps_the_marginal_spread_and_sets_the_correlation() {
        for corr in [0.0, 0.5, 0.9] {
            let f = habit_fist(corr, 1.0);
            let dev = dah_deviations(&f, 6000, 11);
            let mean = dev.iter().sum::<f64>() / dev.len() as f64;
            let var = dev.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / dev.len() as f64;
            // marginal std-dev of the relative deviation stays at `jitter_mark` (within 10%)
            assert!(
                (var.sqrt() / 0.15 - 1.0).abs() < 0.10,
                "corr {corr}: sd {}",
                var.sqrt()
            );
            let cov: f64 = dev
                .windows(2)
                .map(|w| (w[0] - mean) * (w[1] - mean))
                .sum::<f64>()
                / (dev.len() - 1) as f64;
            let rho = cov / var;
            assert!((rho - corr).abs() < 0.06, "corr {corr}: measured {rho}");
        }
    }

    #[test]
    fn independent_jitter_has_no_correlation() {
        let f = Fist {
            jitter_mark: 0.15,
            ..Fist::machine(20.0)
        };
        let dev = dah_deviations(&f, 6000, 12);
        let mean = dev.iter().sum::<f64>() / dev.len() as f64;
        let var = dev.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / dev.len() as f64;
        let cov: f64 = dev
            .windows(2)
            .map(|w| (w[0] - mean) * (w[1] - mean))
            .sum::<f64>()
            / (dev.len() - 1) as f64;
        assert!((cov / var).abs() < 0.06);
    }

    #[test]
    fn dit_scale_changes_dits_only() {
        let f = Fist {
            habit: Some(Habit {
                corr: 0.0,
                dit_scale: 0.8,
            }),
            ..Fist::machine(20.0)
        };
        let k = key("A", &f, 1); // dit then dah, no jitter
        let d = 1.2 / 20.0;
        assert!((k.marks[0].t_off - k.marks[0].t_on - 0.8 * d).abs() < 1e-12);
        assert!((k.marks[1].t_off - k.marks[1].t_on - 3.0 * d).abs() < 1e-12);
        // the gap inside the character is not scaled
        assert!((k.marks[1].t_on - k.marks[0].t_off - d).abs() < 1e-12);
    }

    #[test]
    fn habit_is_deterministic_and_keeps_the_floor() {
        let f = habit_fist(0.9, 0.85);
        assert_eq!(key("CQ TEST", &f, 5), key("CQ TEST", &f, 5));
        assert_ne!(key("CQ TEST", &f, 5), key("CQ TEST", &f, 6));
        for seed in 0..30 {
            let k = key("CQ CQ DE SP9ABC SP9ABC K", &f, seed);
            for (i, m) in k.marks.iter().enumerate() {
                assert!(m.t_off > m.t_on, "seed {seed}");
                if let Some(n) = k.marks.get(i + 1) {
                    assert!(m.t_off <= n.t_on, "seed {seed}");
                }
            }
        }
    }
}
