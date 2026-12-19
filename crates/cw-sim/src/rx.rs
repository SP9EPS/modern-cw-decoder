//! Receiver model: IF filter, AGC, output level and clipping (T1.5).

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const TAPS: usize = 513;
const HALF: usize = 256;

/// Band-pass filter of the receiver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RxFilter {
    /// Centre frequency in Hz.
    pub center_hz: f64,
    /// Bandwidth in Hz.
    pub width_hz: f64,
}

/// Automatic gain control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agc {
    /// Attack time constant in ms.
    pub attack_ms: f64,
    /// Decay time constant in ms.
    pub decay_ms: f64,
    /// Target output amplitude.
    pub target: f64,
    /// Maximum gain in dB.
    pub max_gain_db: f64,
}

/// Receiver parameters; every stage is optional.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RxParams {
    /// Band-pass filter.
    pub filter: Option<RxFilter>,
    /// AGC.
    pub agc: Option<Agc>,
    /// Final RMS level of the whole clip in dBFS.
    pub out_rms_dbfs: Option<f64>,
}

impl RxParams {
    /// No filter and no AGC; the clip is brought to -20 dBFS RMS (the benchmark suites).
    pub fn normalized() -> Self {
        RxParams {
            filter: None,
            agc: None,
            out_rms_dbfs: Some(-20.0),
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn fir_taps(f: &RxFilter) -> Vec<f64> {
    let f1 = (f.center_hz - f.width_hz / 2.0).max(50.0) / 8000.0;
    let f2 = (f.center_hz + f.width_hz / 2.0).min(3900.0) / 8000.0;
    (0..TAPS)
        .map(|j| {
            let m = j as f64 - HALF as f64;
            let jj = j as f64;
            let w =
                0.42 - 0.5 * (2.0 * PI * jj / 512.0).cos() + 0.08 * (4.0 * PI * jj / 512.0).cos();
            (2.0 * f2 * sinc(2.0 * f2 * m) - 2.0 * f1 * sinc(2.0 * f1 * m)) * w
        })
        .collect()
}

/// One output of the FIR: `y[i] = sum_j h[j] * x[i + 256 - j]` over the valid range of `j`.
fn tap_sum(h: &[f64], x: &[f64], i: usize) -> f64 {
    let n = x.len();
    let j_min = (i + HALF + 1).saturating_sub(n);
    let j_max = (i + HALF).min(TAPS - 1);
    let mut acc = 0.0;
    for j in j_min..=j_max {
        acc += h[j] * x[i + HALF - j];
    }
    acc
}

/// Outputs computed together in the fast path (independent accumulators, so the compiler can
/// vectorise; every output still adds its taps in the same order as `tap_sum`: bit-identical).
const BLOCK: usize = 16;

fn apply_filter(buf: &mut [f32], f: &RxFilter) {
    let h = fir_taps(f);
    let x: Vec<f64> = buf.iter().map(|&v| f64::from(v)).collect();
    let n = x.len();
    // outputs HALF..=n-HALF-1 use all taps (j = 0..=TAPS-1)
    let (first, end) = if n > 2 * HALF {
        (HALF, n - HALF)
    } else {
        (0, 0)
    };
    for (i, out) in buf.iter_mut().enumerate().take(first) {
        *out = tap_sum(&h, &x, i) as f32;
    }
    let mut s = first;
    while s + BLOCK <= end {
        let mut acc = [0.0f64; BLOCK];
        for (j, &hj) in h.iter().enumerate() {
            let base = s + HALF - j;
            let xs = &x[base..base + BLOCK];
            for k in 0..BLOCK {
                acc[k] += hj * xs[k];
            }
        }
        for k in 0..BLOCK {
            buf[s + k] = acc[k] as f32;
        }
        s += BLOCK;
    }
    for (i, out) in buf.iter_mut().enumerate().skip(s) {
        *out = tap_sum(&h, &x, i) as f32;
    }
}

fn apply_agc(buf: &mut [f32], agc: &Agc) {
    let ka = 1.0 - (-1.0 / (agc.attack_ms * 8.0)).exp();
    let kd = (-1.0 / (agc.decay_ms * 8.0)).exp();
    let max_gain = 10f64.powf(agc.max_gain_db / 20.0);
    let mut env = 0.0f64;
    for x in buf.iter_mut() {
        let a = f64::from(x.abs());
        if a > env {
            env += (a - env) * ka;
        } else {
            env *= kd;
        }
        let gain = max_gain.min(agc.target / env.max(1e-9));
        *x = (f64::from(*x) * gain) as f32;
    }
}

/// Apply receiver processing in place; order: filter, AGC, level, clip.
pub fn apply_rx(buf: &mut [f32], rx: &RxParams) {
    if let Some(f) = &rx.filter {
        apply_filter(buf, f);
    }
    if let Some(a) = &rx.agc {
        apply_agc(buf, a);
    }
    if let Some(level) = rx.out_rms_dbfs {
        if !buf.is_empty() {
            let rms = (buf
                .iter()
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>()
                / buf.len() as f64)
                .sqrt();
            if rms > 0.0 {
                let g = 10f64.powf(level / 20.0) / rms;
                for x in buf.iter_mut() {
                    *x = (f64::from(*x) * g) as f32;
                }
            }
        }
    }
    for x in buf.iter_mut() {
        *x = x.clamp(-1.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_is_level_only() {
        let r = RxParams::normalized();
        assert!(r.filter.is_none() && r.agc.is_none());
        assert_eq!(r.out_rms_dbfs, Some(-20.0));
    }
    use cw_testkit::{noise, rms, tone};

    fn filt(c: f64, w: f64) -> RxParams {
        RxParams {
            filter: Some(RxFilter {
                center_hz: c,
                width_hz: w,
            }),
            ..Default::default()
        }
    }

    fn mid_rms_db(freq: f64, rx: &RxParams) -> f64 {
        let mut x = tone(freq, 0.5, 8000);
        let r_in = rms(&x[2000..6000]);
        apply_rx(&mut x, rx);
        20.0 * (rms(&x[2000..6000]) / r_in).log10()
    }

    /// The straightforward one-output-at-a-time filter (reference for the blocked version).
    fn filter_reference(buf: &mut [f32], f: &RxFilter) {
        let h = fir_taps(f);
        let x: Vec<f64> = buf.iter().map(|&v| f64::from(v)).collect();
        for (i, out) in buf.iter_mut().enumerate() {
            *out = tap_sum(&h, &x, i) as f32;
        }
    }

    #[test]
    fn blocked_filter_is_bit_identical_to_the_reference() {
        let f = RxFilter {
            center_hz: 640.0,
            width_hz: 380.0,
        };
        // lengths around the edge/interior/block boundaries, including very short clips
        for n in [
            0usize, 1, 5, 255, 256, 512, 513, 514, 528, 529, 530, 544, 545, 700, 1025, 8000, 8003,
        ] {
            let mut a = noise(1.0, n, 7 + n as u64);
            let mut b = a.clone();
            apply_filter(&mut a, &f);
            filter_reference(&mut b, &f);
            assert_eq!(a.len(), b.len());
            for (i, (p, q)) in a.iter().zip(&b).enumerate() {
                assert_eq!(p.to_bits(), q.to_bits(), "n={n} i={i}");
            }
        }
    }

    #[test]
    fn default_is_identity() {
        let mut x = tone(500.0, 0.9, 1000);
        let y = x.clone();
        apply_rx(&mut x, &RxParams::default());
        assert_eq!(x, y);
    }

    #[test]
    fn filter_response() {
        let rx = filt(600.0, 400.0);
        assert!(mid_rms_db(600.0, &rx).abs() <= 0.2);
        assert!(mid_rms_db(1000.0, &rx) <= -50.0);
        assert!(mid_rms_db(300.0, &rx) <= -50.0);
    }

    #[test]
    fn filter_has_no_delay() {
        let mut x = vec![0.0f32; 8000];
        x[4000] = 1.0;
        apply_rx(&mut x, &filt(600.0, 400.0));
        let (imax, _) = x
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap();
        assert_eq!(imax, 4000);
    }

    #[test]
    fn filter_noise_power() {
        let mut x = noise(1.0, 80_000, 1);
        let p_in = rms(&x[1000..79_000]).powi(2);
        apply_rx(&mut x, &filt(1000.0, 500.0));
        let ratio = rms(&x[1000..79_000]).powi(2) / p_in;
        assert!((ratio / (500.0 / 4000.0) - 1.0).abs() < 0.1, "{ratio}");
    }

    fn agc(attack: f64, decay: f64, target: f64, max_db: f64) -> RxParams {
        RxParams {
            agc: Some(Agc {
                attack_ms: attack,
                decay_ms: decay,
                target,
                max_gain_db: max_db,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn agc_levels() {
        let mut x = vec![0.5f32; 4000];
        apply_rx(&mut x, &agc(5.0, 100.0, 0.1, 60.0));
        assert!((f64::from(x[1600]) / 0.1 - 1.0).abs() < 0.05);
        let mut y = vec![0.001f32; 4000];
        apply_rx(&mut y, &agc(5.0, 100.0, 0.1, 20.0));
        assert!((f64::from(y[3000]) / 0.01 - 1.0).abs() < 0.05);
    }

    #[test]
    fn agc_attack_time_constant() {
        // step to 1.0 with attack 2 ms (16 samples): env(16) = 1 - 1/e, gain = target / env
        let mut x = vec![1.0f32; 64];
        apply_rx(&mut x, &agc(2.0, 1000.0, 0.5, 60.0));
        let want = 0.5 / (1.0 - (-1.0f64).exp());
        assert!(
            (f64::from(x[15]) / want - 1.0).abs() < 0.02,
            "{} vs {want}",
            x[15]
        );
    }

    #[test]
    fn agc_pumping() {
        let mut x = vec![0.1f32; 8000 * 3];
        let (b0, b1) = (8000, 8080); // 10 ms burst at t = 1 s
        for v in &mut x[b0..b1] {
            *v = 1.0;
        }
        let orig = x.clone();
        apply_rx(&mut x, &agc(1.0, 200.0, 0.1, 40.0));
        let gain = |i: usize| f64::from(x[i]) / f64::from(orig[i]);
        assert!((gain(b0 - 1) - 1.0).abs() < 0.05);
        assert!((gain(b1 + 1) - 0.1).abs() < 0.02, "{}", gain(b1 + 1));
        let back = (b1..x.len()).find(|&i| gain(i) >= 0.9).unwrap();
        let t_ms = (back - b1) as f64 / 8.0;
        assert!((t_ms / (2.2 * 200.0) - 1.0).abs() < 0.2, "{t_ms}");
    }

    #[test]
    fn output_level_and_clip() {
        let mut x = tone(500.0, 0.3, 8000);
        let rx = RxParams {
            out_rms_dbfs: Some(-20.0),
            ..Default::default()
        };
        apply_rx(&mut x, &rx);
        assert!((rms(&x) / 0.1 - 1.0).abs() < 0.01);
        let mut y = tone(500.0, 0.3, 8000);
        let rx = RxParams {
            out_rms_dbfs: Some(0.0),
            ..Default::default()
        };
        apply_rx(&mut y, &rx);
        assert!(y.iter().all(|v| v.abs() <= 1.0));
        assert!(y.iter().any(|v| (v.abs() - 1.0).abs() < 1e-6));
        let mut z = vec![0.0f32; 10];
        apply_rx(&mut z, &rx);
        assert!(z.iter().all(|v| v.to_bits() == 0));
    }
}
