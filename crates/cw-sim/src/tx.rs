//! Transmitter synthesis: envelope, chirp and drift (T1.2).

use crate::keying::Keying;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const FS: f64 = 8000.0;

/// Transmitter parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TxParams {
    /// Audio pitch of the carrier.
    pub freq_hz: f64,
    /// Envelope rise time (0 = hard keying).
    pub rise_ms: f64,
    /// Envelope fall time (0 = hard keying).
    pub fall_ms: f64,
    /// Frequency offset at key-down, decaying exponentially.
    pub chirp_hz: f64,
    /// Chirp decay constant; must be > 0 when `chirp_hz != 0` (otherwise the chirp is ignored).
    pub chirp_tau_ms: f64,
    /// Linear frequency drift.
    pub drift_hz_per_s: f64,
    /// Initial phase in radians.
    pub phase0: f64,
}

impl TxParams {
    /// Clean transmitter: rise = fall = 5 ms, no chirp or drift.
    pub fn clean(freq_hz: f64) -> TxParams {
        TxParams {
            freq_hz,
            rise_ms: 5.0,
            fall_ms: 5.0,
            chirp_hz: 0.0,
            chirp_tau_ms: 0.0,
            drift_hz_per_s: 0.0,
            phase0: 0.0,
        }
    }
}

fn up(u: f64) -> f64 {
    if u <= 0.0 {
        0.0
    } else if u >= 1.0 {
        1.0
    } else {
        0.5 - 0.5 * (PI * u).cos()
    }
}

/// Ramp `up` of width `w` seconds; a hard step at 0 when `w == 0`.
fn ramp(dt: f64, w: f64) -> f64 {
    if w <= 0.0 {
        f64::from(dt >= 0.0)
    } else {
        up(dt / w)
    }
}

/// Envelope 0..1 for each of `n` samples. `start_s` shifts the keying in time.
pub fn envelope(keying: &Keying, tx: &TxParams, start_s: f64, n: usize) -> Vec<f32> {
    let mut env = vec![0.0f32; n];
    let rise = tx.rise_ms / 1000.0;
    let fall = tx.fall_ms / 1000.0;
    for m in &keying.marks {
        let lo = ((start_s + m.t_on) * FS).floor().max(0.0);
        let hi = ((start_s + m.t_off + fall) * FS).ceil() + 1.0;
        if hi < 0.0 || lo >= n as f64 {
            continue;
        }
        let (lo, hi) = (lo as usize, (hi as usize).min(n));
        for (i, e) in env.iter_mut().enumerate().take(hi).skip(lo) {
            let t = i as f64 / FS - start_s;
            let v = ramp(t - m.t_on, rise) * (1.0 - ramp(t - m.t_off, fall));
            if v as f32 > *e {
                *e = v as f32;
            }
        }
    }
    env
}

/// Adds amplitude * Re{ gain[n] * env[n] * exp(j*phase[n]) } to `out`.
/// `gain` is the complex fading gain per sample (re, im); pass None for no fading.
/// A `gain` slice shorter than `out` must not be used: missing samples fall back to gain 1.
/// `keying.marks` must be sorted by `t_on` (as produced by `key_text`).
pub fn render_station(
    out: &mut [f32],
    keying: &Keying,
    tx: &TxParams,
    start_s: f64,
    amplitude: f64,
    gain: Option<&[(f32, f32)]>,
) {
    let n = out.len();
    let env = envelope(keying, tx, start_s, n);
    let tau = tx.chirp_tau_ms / 1000.0;
    let mut phase = tx.phase0.rem_euclid(2.0 * PI);
    let mut last_on = 0usize; // number of marks started so far
    for i in 0..n {
        let t = i as f64 / FS - start_s;
        if env[i] > 0.0 {
            let (gr, gi) = gain
                .and_then(|g| g.get(i))
                .map_or((1.0, 0.0), |&(r, im)| (f64::from(r), f64::from(im)));
            let (s, c) = phase.sin_cos();
            out[i] += (amplitude * f64::from(env[i]) * (gr * c - gi * s)) as f32;
        }
        while last_on < keying.marks.len() && keying.marks[last_on].t_on <= t {
            last_on += 1;
        }
        let mut f = tx.freq_hz + tx.drift_hz_per_s * t.max(0.0);
        if tx.chirp_hz != 0.0 && tau > 0.0 && last_on > 0 {
            f += tx.chirp_hz * (-(t - keying.marks[last_on - 1].t_on) / tau).exp();
        }
        phase = (phase + 2.0 * PI * f / FS).rem_euclid(2.0 * PI);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keying::Mark;
    use cw_testkit::{peak_freq, rms};

    fn one(t_on: f64, t_off: f64) -> Keying {
        Keying {
            marks: vec![Mark { t_on, t_off }],
            chars: vec![],
            duration_s: t_off,
        }
    }

    fn at(env: &[f32], t: f64) -> f64 {
        f64::from(env[(t * FS).round() as usize])
    }

    /// Mean frequency from linearly interpolated upward zero crossings in [i0, i1).
    fn crossing_freq(x: &[f32], i0: usize, i1: usize) -> f64 {
        let mut c = Vec::new();
        for i in i0..i1 - 1 {
            if x[i] < 0.0 && x[i + 1] >= 0.0 {
                c.push(i as f64 + f64::from(-x[i]) / f64::from(x[i + 1] - x[i]));
            }
        }
        (c.len() - 1) as f64 * FS / (c[c.len() - 1] - c[0])
    }

    fn render(k: &Keying, tx: &TxParams, start: f64, n: usize) -> Vec<f32> {
        let mut o = vec![0.0; n];
        render_station(&mut o, k, tx, start, 1.0, None);
        o
    }

    #[test]
    fn envelope_shape() {
        let e = envelope(&one(0.1, 0.2), &TxParams::clean(600.0), 0.0, 3200);
        assert!(e[..800].iter().all(|v| v.abs() < 1e-12));
        assert!((at(&e, 0.1025) - 0.5).abs() < 0.01);
        assert!(e[840..=1600].iter().all(|v| (v - 1.0).abs() < 1e-6));
        assert!((at(&e, 0.2025) - 0.5).abs() < 0.01);
        assert!(e[1641..].iter().all(|v| v.abs() < 1e-12));
    }

    #[test]
    fn negative_start_clips_at_zero() {
        let e = envelope(&one(0.0, 0.1), &TxParams::clean(600.0), -0.05, 1600);
        assert!(e[..360].iter().all(|v| (v - 1.0).abs() < 1e-6));
        assert!(e[440..].iter().all(|v| v.abs() < 1e-12));
        let far = envelope(&one(0.0, 0.1), &TxParams::clean(600.0), -5.0, 100);
        assert!(far.iter().all(|v| v.abs() < 1e-12));
    }

    #[test]
    fn hard_keying() {
        let tx = TxParams {
            rise_ms: 0.0,
            fall_ms: 0.0,
            ..TxParams::clean(600.0)
        };
        let e = envelope(&one(0.1, 0.2), &tx, 0.0, 3200);
        for (i, v) in e.iter().enumerate() {
            let t = i as f64 / FS;
            let want = if (0.1..0.2).contains(&t) { 1.0 } else { 0.0 };
            // exact 0/1 is required by the spec for hard keying
            assert_eq!(f64::from(*v), want, "i={i}");
        }
    }

    #[test]
    fn short_gap_stays_in_range() {
        let k = Keying {
            marks: vec![
                Mark {
                    t_on: 0.1,
                    t_off: 0.2,
                },
                Mark {
                    t_on: 0.202,
                    t_off: 0.3,
                },
            ],
            chars: vec![],
            duration_s: 0.3,
        };
        let e = envelope(&k, &TxParams::clean(600.0), 0.0, 3200);
        assert!(e.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(e[1601..1616].iter().all(|v| *v > 0.0));
    }

    #[test]
    fn steady_tone() {
        let k = one(0.0, 1.0);
        let o = render(&k, &TxParams::clean(600.0), 0.0, 8000);
        assert!((peak_freq(&o) - 600.0).abs() < 1.0);
        let r = rms(&o[800..7000]);
        assert!((r - 0.5f64.sqrt()).abs() / 0.5f64.sqrt() < 0.01);
    }

    #[test]
    fn drift() {
        let tx = TxParams {
            drift_hz_per_s: 10.0,
            ..TxParams::clean(600.0)
        };
        let o = render(&one(0.0, 3.0), &tx, 0.0, 24000);
        let f = crossing_freq(&o, 15200, 16800);
        assert!((f - 620.0).abs() < 2.0, "f={f}");
    }

    #[test]
    fn chirp() {
        let tx = TxParams {
            chirp_hz: 30.0,
            chirp_tau_ms: 10.0,
            ..TxParams::clean(600.0)
        };
        let o = render(&one(0.0, 1.0), &tx, 0.0, 8000);
        let early = crossing_freq(&o, 0, 40);
        let late = crossing_freq(&o, 400, 480);
        assert!(early - late >= 10.0, "early={early} late={late}");
    }

    #[test]
    fn start_offset() {
        let o = render(&one(0.0, 1.0), &TxParams::clean(600.0), 0.5, 8000);
        assert!(o[..4000].iter().all(|v| v.abs() < 1e-12));
        assert!(o[4000..].iter().any(|v| v.abs() > 0.1));
    }

    #[test]
    fn complex_gain_quadrature() {
        let k = one(0.0, 1.0);
        let tx = TxParams::clean(600.0);
        let a = render(&k, &tx, 0.0, 8000);
        let g = vec![(0.0f32, 1.0f32); 8000];
        let mut b = vec![0.0; 8000];
        render_station(&mut b, &k, &tx, 0.0, 1.0, Some(&g));
        assert!((rms(&b[800..7000]) / rms(&a[800..7000]) - 1.0).abs() < 0.01);
        // -sin vs cos: b[n] = -sin(phi) = cos(phi + pi/2); correlation with a ~ 0
        let dot: f64 = a[800..7000]
            .iter()
            .zip(&b[800..7000])
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum();
        assert!(dot.abs() / (6200.0 * 0.5) < 0.01);
        // sign: gain +j equals a +90 degree phase shift
        let tx90 = TxParams {
            phase0: PI / 2.0,
            ..tx.clone()
        };
        let c = render(&k, &tx90, 0.0, 8000);
        for (x, y) in b[800..7000].iter().zip(&c[800..7000]) {
            assert!((x - y).abs() < 1e-3);
        }
    }

    #[test]
    fn additive() {
        let k = one(0.0, 1.0);
        let tx = TxParams::clean(600.0);
        let mut o = vec![0.0; 8000];
        render_station(&mut o, &k, &tx, 0.0, 1.0, None);
        render_station(&mut o, &k, &tx, 0.0, 1.0, None);
        let s = render(&k, &tx, 0.0, 8000);
        for (a, b) in o.iter().zip(&s) {
            assert!((a - 2.0 * b).abs() < 1e-6);
        }
    }
}
