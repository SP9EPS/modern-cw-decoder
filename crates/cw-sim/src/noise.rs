//! Noise, impulsive interference and steady carriers (T1.4).

use cw_core::rng::Rng;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const FS: f64 = 8000.0;

/// Noise std-dev for a carrier amplitude and SNR per SPEC §5.
pub fn awgn_sigma(amplitude: f64, snr_db: f64) -> f64 {
    let var = (amplitude * amplitude / 2.0) * 4000.0 / (2500.0 * 10f64.powf(snr_db / 10.0));
    var.sqrt()
}

/// Adds white Gaussian noise: `out[n] += sigma * normal()`.
pub fn add_awgn(out: &mut [f32], sigma: f64, rng: &mut Rng) {
    for x in out.iter_mut() {
        *x += (sigma * rng.normal()) as f32;
    }
}

/// Atmospheric noise (QRN) model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Qrn {
    /// Single-sample clicks. Levels in dB relative to the AWGN sigma.
    Impulses {
        /// Mean click rate.
        rate_hz: f64,
        /// Mean level relative to sigma.
        level_db: f64,
        /// Std-dev of the level in dB.
        level_sigma_db: f64,
    },
    /// Noise bursts with a half-sine envelope.
    Crashes {
        /// Mean burst rate.
        rate_hz: f64,
        /// Minimum burst duration.
        dur_ms_min: f64,
        /// Maximum burst duration.
        dur_ms_max: f64,
        /// Level relative to sigma.
        level_db: f64,
    },
}

/// Adds QRN to `out`; `sigma` is the AWGN std-dev the levels refer to.
pub fn add_qrn(out: &mut [f32], qrn: &Qrn, sigma: f64, rng: &mut Rng) {
    let duration = out.len() as f64 / FS;
    let rate = match qrn {
        Qrn::Impulses { rate_hz, .. } | Qrn::Crashes { rate_hz, .. } => *rate_hz,
    };
    if !(rate.is_finite() && rate > 0.0) {
        return; // invalid rate: no events (also avoids endless loops)
    }
    match qrn {
        Qrn::Impulses {
            rate_hz,
            level_db,
            level_sigma_db,
        } => {
            let mut t = 0.0;
            loop {
                t += rng.exp(*rate_hz);
                if t >= duration {
                    break;
                }
                let amp = sigma * 10f64.powf((level_db + level_sigma_db * rng.normal()) / 20.0);
                let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
                let i = (t * FS).floor() as usize;
                if let Some(x) = out.get_mut(i) {
                    *x += (sign * amp) as f32;
                }
            }
        }
        Qrn::Crashes {
            rate_hz,
            dur_ms_min,
            dur_ms_max,
            level_db,
        } => {
            let mut t = 0.0;
            let scale = sigma * 10f64.powf(level_db / 20.0);
            loop {
                t += rng.exp(*rate_hz);
                if t >= duration {
                    break;
                }
                let dur = rng.range(*dur_ms_min, *dur_ms_max) / 1000.0;
                if dur.is_nan() || dur <= 0.0 {
                    continue;
                }
                let first = (t * FS).ceil() as usize;
                for (n, x) in out.iter_mut().enumerate().skip(first) {
                    let u = (n as f64 / FS - t) / dur;
                    if u >= 1.0 {
                        break;
                    }
                    *x += (scale * (PI * u).sin() * rng.normal()) as f32;
                }
            }
        }
    }
}

/// A steady interfering tone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Carrier {
    /// Audio frequency.
    pub freq_hz: f64,
    /// Level relative to the reference amplitude, in dB.
    pub rel_db: f64,
}

/// Steady tone, amplitude = ref_amplitude * 10^(rel_db/20), random start phase.
pub fn add_carrier(out: &mut [f32], c: &Carrier, ref_amplitude: f64, rng: &mut Rng) {
    let amp = ref_amplitude * 10f64.powf(c.rel_db / 20.0);
    let phase = rng.range(0.0, 2.0 * PI);
    for (n, x) in out.iter_mut().enumerate() {
        *x += (amp * (2.0 * PI * c.freq_hz * n as f64 / FS + phase).cos()) as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_testkit::{peak_freq, rms};

    #[test]
    fn sigma_values() {
        assert!((awgn_sigma(0.1, 0.0).powi(2) - 0.008).abs() < 1e-12);
        assert!((awgn_sigma(0.1, 10.0).powi(2) - 0.0008).abs() < 1e-12);
    }

    #[test]
    fn awgn_stats_and_additive() {
        let mut x = vec![1.0f32; 80_000];
        add_awgn(&mut x, 0.3, &mut Rng::from_seed(1));
        let mean = x.iter().map(|&v| f64::from(v)).sum::<f64>() / 80_000.0;
        let var = x
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
            / 80_000.0;
        assert!((mean - 1.0).abs() < 0.01);
        assert!((var / 0.09 - 1.0).abs() < 0.03, "var={var}");
    }

    #[test]
    fn impulse_count_and_level() {
        let mut x = vec![0.0f32; 60 * 8000];
        let q = Qrn::Impulses {
            rate_hz: 10.0,
            level_db: 20.0,
            level_sigma_db: 0.0,
        };
        add_qrn(&mut x, &q, 0.1, &mut Rng::from_seed(2));
        let nz: Vec<f32> = x.iter().copied().filter(|v| *v != 0.0).collect();
        assert!((nz.len() as i64 - 600).abs() <= 80, "{}", nz.len());
        for v in nz {
            assert!((f64::from(v.abs()) / 1.0 - 1.0).abs() < 0.001);
        }
    }

    #[test]
    fn crashes_are_bursts() {
        let n = 60 * 8000;
        let mut x = vec![0.0f32; n];
        let q = Qrn::Crashes {
            rate_hz: 1.0,
            dur_ms_min: 20.0,
            dur_ms_max: 50.0,
            level_db: 10.0,
        };
        let mut rng = Rng::from_seed(3);
        let mut replay = rng.clone();
        add_qrn(&mut x, &q, 0.1, &mut rng);
        // replay the schedule to get the exact burst intervals
        let mut expected = vec![false; n];
        let mut t = 0.0;
        let mut bursts = 0;
        loop {
            t += replay.exp(1.0);
            if t >= n as f64 / FS {
                break;
            }
            let dur = replay.range(20.0, 50.0) / 1000.0;
            assert!((0.020..0.050).contains(&dur));
            bursts += 1;
            let first = (t * FS).ceil() as usize;
            for (i, e) in expected.iter_mut().enumerate().skip(first) {
                if (i as f64 / FS - t) / dur >= 1.0 {
                    break;
                }
                *e = true;
                replay.normal();
            }
        }
        assert!(bursts >= 30, "bursts: {bursts}");
        for (i, (v, e)) in x.iter().zip(&expected).enumerate() {
            // an untouched sample is exactly zero by construction
            if !e {
                assert_eq!(v.to_bits(), 0, "energy outside burst at {i}");
            }
        }
        let touched = x.iter().filter(|v| v.to_bits() != 0).count();
        let want = expected.iter().filter(|e| **e).count();
        // envelope zero crossings / zero normals may leave a few samples exactly zero
        assert!(touched + 5 >= want && touched <= want);
    }

    #[test]
    fn carrier() {
        let mut x = vec![0.0f32; 8000];
        let c = Carrier {
            freq_hz: 1000.0,
            rel_db: -6.0,
        };
        add_carrier(&mut x, &c, 1.0, &mut Rng::from_seed(4));
        assert!((peak_freq(&x) - 1000.0).abs() < 1.0);
        let amp = 10f64.powf(-6.0 / 20.0);
        assert!((rms(&x) / (amp / 2f64.sqrt()) - 1.0).abs() < 0.01);
    }

    #[test]
    fn determinism_and_additivity() {
        let qs = [
            Qrn::Impulses {
                rate_hz: 50.0,
                level_db: 10.0,
                level_sigma_db: 3.0,
            },
            Qrn::Crashes {
                rate_hz: 5.0,
                dur_ms_min: 10.0,
                dur_ms_max: 30.0,
                level_db: 0.0,
            },
        ];
        let car = Carrier {
            freq_hz: 700.0,
            rel_db: -3.0,
        };
        let apply = |base: f32, seed: u64, which: usize| {
            let mut x = vec![base; 8000];
            let mut r = Rng::from_seed(seed);
            match which {
                0 => add_awgn(&mut x, 0.1, &mut r),
                1 => add_qrn(&mut x, &qs[0], 1.0, &mut r),
                2 => add_qrn(&mut x, &qs[1], 1.0, &mut r),
                _ => add_carrier(&mut x, &car, 1.0, &mut r),
            }
            x
        };
        for which in 0..4 {
            let (a, a2, b) = (
                apply(0.0, 1, which),
                apply(0.0, 1, which),
                apply(0.0, 2, which),
            );
            assert_eq!(a, a2, "determinism {which}");
            assert_ne!(a, b, "seed matters {which}");
            let shifted = apply(5.0, 1, which);
            for (s, v) in shifted.iter().zip(&a) {
                assert!((s - 5.0 - v).abs() < 1e-5, "additive {which}");
            }
        }
    }

    #[test]
    fn invalid_parameters_do_not_hang() {
        let mut x = vec![0.0f32; 800];
        let mut r = Rng::from_seed(1);
        for rate in [-1.0, 0.0, f64::NAN] {
            let q = Qrn::Impulses {
                rate_hz: rate,
                level_db: 0.0,
                level_sigma_db: 0.0,
            };
            add_qrn(&mut x, &q, 1.0, &mut r);
        }
        let q = Qrn::Crashes {
            rate_hz: 50.0,
            dur_ms_min: -5.0,
            dur_ms_max: -1.0,
            level_db: 0.0,
        };
        add_qrn(&mut x, &q, 1.0, &mut r);
        assert!(x.iter().all(|v| v.to_bits() == 0));
    }
}
