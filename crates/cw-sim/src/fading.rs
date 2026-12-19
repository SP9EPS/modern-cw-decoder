//! Complex channel gain over time (QSB), T1.3.

use cw_core::rng::Rng;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const STEP: usize = 80;
const STEP_S: f64 = 0.01;

/// Fading model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fading {
    /// No fading.
    None,
    /// Periodic real gain dip.
    Sine {
        /// Maximum attenuation in dB.
        depth_db: f64,
        /// Period in seconds.
        period_s: f64,
        /// Phase in radians.
        phase: f64,
    },
    /// Rayleigh fading (sum of 16 sinusoids).
    Rayleigh {
        /// Maximum Doppler shift in Hz.
        doppler_hz: f64,
    },
    /// Rician fading.
    Rician {
        /// K factor in dB.
        k_db: f64,
        /// Maximum Doppler shift in Hz.
        doppler_hz: f64,
    },
}

fn rayleigh_at(alpha: &[(f64, f64)], doppler_hz: f64, t: f64) -> (f64, f64) {
    let (mut re, mut im) = (0.0, 0.0);
    for &(a, th) in alpha {
        let (s, c) = (2.0 * PI * doppler_hz * a.cos() * t + th).sin_cos();
        re += c;
        im += s;
    }
    (re / 4.0, im / 4.0)
}

fn draw_paths(rng: &mut Rng) -> Vec<(f64, f64)> {
    (0..16)
        .map(|_| {
            let alpha = rng.range(0.0, 2.0 * PI);
            let theta = rng.range(0.0, 2.0 * PI);
            (alpha, theta)
        })
        .collect()
}

/// Complex gain (re, im) for samples 0..n at 8 kHz. Returns None for Fading::None.
///
/// The gain is evaluated every 80 samples and linearly interpolated.
pub fn fading_gain(fading: &Fading, n: usize, rng: &mut Rng) -> Option<Vec<(f32, f32)>> {
    let point: Box<dyn Fn(f64) -> (f64, f64)> = match fading {
        Fading::None => return None,
        Fading::Sine {
            depth_db,
            period_s,
            phase,
        } => {
            let (d, p, ph) = (*depth_db, *period_s, *phase);
            Box::new(move |t| {
                let g_db = -d * (0.5 - 0.5 * (2.0 * PI * t / p + ph).cos());
                (10f64.powf(g_db / 20.0), 0.0)
            })
        }
        Fading::Rayleigh { doppler_hz } => {
            let paths = draw_paths(rng);
            let f = *doppler_hz;
            Box::new(move |t| rayleigh_at(&paths, f, t))
        }
        Fading::Rician { k_db, doppler_hz } => {
            let paths = draw_paths(rng);
            let f = *doppler_hz;
            let k = 10f64.powf(*k_db / 10.0);
            let (a, b) = ((k / (k + 1.0)).sqrt(), (1.0 / (k + 1.0)).sqrt());
            Box::new(move |t| {
                let (re, im) = rayleigh_at(&paths, f, t);
                (a + b * re, b * im)
            })
        }
    };
    let last = n.div_ceil(STEP);
    let pts: Vec<(f64, f64)> = (0..=last).map(|k| point(k as f64 * STEP_S)).collect();
    let out = (0..n)
        .map(|i| {
            let k = i / STEP;
            let w = (i % STEP) as f64 / STEP as f64;
            let (a, b) = (pts[k], pts[k + 1]);
            (
                (a.0 + (b.0 - a.0) * w) as f32,
                (a.1 + (b.1 - a.1) * w) as f32,
            )
        })
        .collect();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mag2(g: &[(f32, f32)]) -> Vec<f64> {
        g.iter()
            .map(|&(r, i)| f64::from(r).powi(2) + f64::from(i).powi(2))
            .collect()
    }

    fn rayleigh(f: f64, n: usize, seed: u64) -> Vec<(f32, f32)> {
        fading_gain(
            &Fading::Rayleigh { doppler_hz: f },
            n,
            &mut Rng::from_seed(seed),
        )
        .unwrap()
    }

    #[test]
    fn none_is_none() {
        assert!(fading_gain(&Fading::None, 100, &mut Rng::from_seed(1)).is_none());
    }

    #[test]
    fn sine_depth() {
        let f = Fading::Sine {
            depth_db: 20.0,
            period_s: 2.0,
            phase: 0.0,
        };
        let g = fading_gain(&f, 16000, &mut Rng::from_seed(1)).unwrap();
        assert!((f64::from(g[0].0) - 1.0).abs() < 0.01);
        assert!((f64::from(g[8000].0) - 0.1).abs() < 0.001);
        assert!(g[8000].1.abs() < 1e-12);
    }

    #[test]
    fn rayleigh_statistics() {
        let g = rayleigh(1.0, 60 * 8000, 7);
        let p = mag2(&g);
        let mean = p.iter().sum::<f64>() / p.len() as f64;
        assert!((mean - 1.0).abs() < 0.25, "mean={mean}");
        let deep = p.iter().filter(|&&x| x < 0.1).count() as f64 / p.len() as f64;
        assert!(deep >= 0.05, "deep={deep}");
    }

    #[test]
    fn doppler_controls_speed() {
        let avg = |f: f64| {
            let g = rayleigh(f, 8000 * 20, 3);
            let s: f64 = (0..g.len() - 800)
                .map(|n| {
                    let (a, b) = (g[n], g[n + 800]);
                    f64::from(a.0 - b.0).hypot(f64::from(a.1 - b.1))
                })
                .sum();
            s / (g.len() - 800) as f64
        };
        assert!(avg(0.1) * 5.0 <= avg(2.0));
    }

    #[test]
    fn rician_less_variable() {
        let var_abs = |g: &[(f32, f32)]| {
            let m: Vec<f64> = mag2(g).iter().map(|x| x.sqrt()).collect();
            let mean = m.iter().sum::<f64>() / m.len() as f64;
            m.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / m.len() as f64
        };
        let r = rayleigh(1.0, 60 * 8000, 5);
        let k = fading_gain(
            &Fading::Rician {
                k_db: 10.0,
                doppler_hz: 1.0,
            },
            60 * 8000,
            &mut Rng::from_seed(5),
        )
        .unwrap();
        assert!(var_abs(&r) >= 3.0 * var_abs(&k));
    }

    #[test]
    fn rayleigh_matches_formula_and_interpolates() {
        let mut r = Rng::from_seed(11);
        let paths: Vec<(f64, f64)> = (0..16)
            .map(|_| (r.range(0.0, 2.0 * PI), r.range(0.0, 2.0 * PI)))
            .collect();
        let g = rayleigh(1.5, 400, 11);
        for k in 0..=4usize {
            let (re, im) = rayleigh_at(&paths, 1.5, k as f64 * 0.01);
            if k * 80 < g.len() {
                assert!((f64::from(g[k * 80].0) - re).abs() < 1e-6);
                assert!((f64::from(g[k * 80].1) - im).abs() < 1e-6);
            }
        }
        let mid = (g[0].0 + g[80].0) / 2.0;
        assert!((g[40].0 - mid).abs() < 1e-6);
    }

    #[test]
    fn lengths_and_rician_determinism() {
        let mut r = Rng::from_seed(1);
        let f = Fading::Rician {
            k_db: 3.0,
            doppler_hz: 1.0,
        };
        for n in [0usize, 1, 80, 81, 160] {
            assert_eq!(fading_gain(&f, n, &mut r).unwrap().len(), n);
        }
        let a = fading_gain(&f, 500, &mut Rng::from_seed(4));
        assert_eq!(a, fading_gain(&f, 500, &mut Rng::from_seed(4)));
        assert_ne!(a, fading_gain(&f, 500, &mut Rng::from_seed(5)));
    }

    #[test]
    fn deterministic() {
        assert_eq!(rayleigh(1.0, 4000, 2), rayleigh(1.0, 4000, 2));
        assert_ne!(rayleigh(1.0, 4000, 2), rayleigh(1.0, 4000, 3));
    }
}
