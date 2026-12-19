//! Channelizer: 8 kHz audio -> complex baseband at 500 Hz (SPEC §7).

use std::f64::consts::PI;

/// Complex sample `(re, im)`.
pub type Cplx = (f32, f32);

const TAPS: usize = 257;
const DECIM: u64 = cw_core::consts::BB_DECIM as u64;
const FS: f64 = cw_core::consts::FS as f64;

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// The 257 channel filter taps (SPEC §7), computed in f64.
pub fn channel_fir() -> Vec<f64> {
    let fc = 150.0 / FS;
    let raw: Vec<f64> = (0..TAPS)
        .map(|j| {
            let m = j as f64 - 128.0;
            2.0 * fc * sinc(2.0 * fc * m) * (0.54 - 0.46 * (2.0 * PI * j as f64 / 256.0).cos())
        })
        .collect();
    let sum: f64 = raw.iter().sum();
    raw.iter().map(|v| v / sum).collect()
}

/// Mixes one signal to baseband, filters and decimates by 16.
pub struct Channelizer {
    phase: f64,
    freq: f64,
    h: Vec<f64>,
    /// Doubled ring of the last 257 mixed samples (slot `p` and `p + 257` are equal).
    ring: Vec<(f64, f64)>,
    n: u64,
}

impl Channelizer {
    /// Create a channelizer tuned to `freq_hz`.
    pub fn new(freq_hz: f64) -> Self {
        Channelizer {
            // phi[-1] = -2 pi f0 / FS (SPEC §7); not wrapped so that phi[0] is exactly 0
            phase: -2.0 * PI * freq_hz / FS,
            freq: freq_hz,
            h: channel_fir(),
            ring: vec![(0.0, 0.0); 2 * TAPS],
            n: 0,
        }
    }

    /// Current tuning frequency.
    pub fn freq_hz(&self) -> f64 {
        self.freq
    }

    /// Changes the tuning frequency; phase stays continuous.
    pub fn set_freq_hz(&mut self, freq_hz: f64) {
        self.freq = freq_hz;
    }

    /// Consumes 8 kHz audio, appends baseband samples (500 Hz) to `out`.
    pub fn process(&mut self, audio: &[f32], out: &mut Vec<Cplx>) {
        for &x in audio {
            self.phase = (self.phase + 2.0 * PI * self.freq / FS).rem_euclid(2.0 * PI);
            let (s, c) = self.phase.sin_cos();
            let xv = f64::from(x);
            let p = (self.n % TAPS as u64) as usize;
            let z = (xv * c, -xv * s);
            self.ring[p] = z;
            self.ring[p + TAPS] = z;
            if self.n.is_multiple_of(DECIM) {
                // z[n - j] sits at ring[p + TAPS - j]; slots before the start are zero
                let (mut re, mut im) = (0.0, 0.0);
                for (j, h) in self.h.iter().enumerate() {
                    let z = self.ring[p + TAPS - j];
                    re += h * z.0;
                    im += h * z.1;
                }
                out.push((re as f32, im as f32));
            }
            self.n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_testkit::{blocks, read_f32};

    fn run(f0: f64, x: &[f32]) -> Vec<Cplx> {
        let mut c = Channelizer::new(f0);
        let mut out = Vec::new();
        c.process(x, &mut out);
        out
    }

    fn tone_at(f: f64, a: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (a * (2.0 * PI * f * i as f64 / FS).cos()) as f32)
            .collect()
    }

    #[test]
    fn golden_vector() {
        let x = read_f32("testdata/golden/chan_input_8k.f32");
        let want = read_f32("testdata/golden/chan_bb_expected.f32");
        let got = run(605.0, &x);
        assert_eq!(got.len(), 1500);
        assert_eq!(want.len(), 3000);
        for (i, b) in got.iter().enumerate() {
            assert!((b.0 - want[2 * i]).abs() <= 2e-5, "re {i}");
            assert!((b.1 - want[2 * i + 1]).abs() <= 2e-5, "im {i}");
        }
    }

    #[test]
    fn block_independence() {
        let x = read_f32("testdata/golden/chan_input_8k.f32");
        let whole = run(605.0, &x);
        let mut c = Channelizer::new(605.0);
        let mut out = Vec::new();
        for b in blocks(&x) {
            c.process(b, &mut out);
        }
        assert_eq!(out, whole);
    }

    #[test]
    fn fir_properties_and_response() {
        let h = channel_fir();
        assert_eq!(h.len(), 257);
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        for j in 0..128 {
            assert!((h[j] - h[256 - j]).abs() < 1e-15);
        }
        let resp = |f: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, c) in h.iter().enumerate() {
                let w = 2.0 * PI * f / FS * j as f64;
                re += c * w.cos();
                im -= c * w.sin();
            }
            20.0 * re.hypot(im).log10()
        };
        assert!(resp(94.0) >= -0.05);
        assert!(resp(110.0) >= -0.35);
        let mut f = 250.0;
        while f <= 4000.0 {
            assert!(resp(f) <= -55.0, "{f}: {}", resp(f));
            f += 1.0;
        }
    }

    #[test]
    fn tone_on_frequency() {
        let b = run(600.0, &tone_at(600.0, 0.8, 8000));
        let tail = &b[20..];
        let ph0 = f64::from(tail[0].1).atan2(f64::from(tail[0].0));
        for z in tail {
            let m = f64::from(z.0).hypot(f64::from(z.1));
            assert!((m / 0.4 - 1.0).abs() < 0.005, "{m}");
            let ph = f64::from(z.1).atan2(f64::from(z.0));
            assert!((ph - ph0).abs() < 0.01);
        }
    }

    #[test]
    fn tone_offsets() {
        let b = run(600.0, &tone_at(650.0, 0.8, 8000));
        let tail = &b[20..];
        let want = 2.0 * PI * 50.0 / 500.0;
        for w in tail.windows(2) {
            let d = f64::from(w[1].1).atan2(f64::from(w[1].0))
                - f64::from(w[0].1).atan2(f64::from(w[0].0));
            let d = (d + PI).rem_euclid(2.0 * PI) - PI;
            assert!((d / want - 1.0).abs() < 0.01, "{d}");
        }
        let b = run(600.0, &tone_at(900.0, 0.8, 8000));
        let m = b[20..]
            .iter()
            .map(|z| f64::from(z.0).hypot(f64::from(z.1)))
            .fold(0.0, f64::max);
        assert!(20.0 * (m / 0.4).log10() <= -55.0);
    }

    #[test]
    fn set_same_freq_is_noop() {
        let x = tone_at(600.0, 0.5, 4000);
        let whole = run(600.0, &x);
        let mut c = Channelizer::new(600.0);
        let mut out = Vec::new();
        c.process(&x[..1500], &mut out);
        c.set_freq_hz(600.0);
        assert_eq!(c.freq_hz().to_bits(), 600.0f64.to_bits());
        c.process(&x[1500..], &mut out);
        assert_eq!(out, whole);
    }

    #[test]
    fn time_varying_frequency_matches_spec_recurrence() {
        let x = tone_at(603.0, 0.5, 3200);
        let mut c = Channelizer::new(600.0);
        let mut out = Vec::new();
        let mut freqs = vec![600.0; 3200];
        for (n, f) in freqs.iter_mut().enumerate() {
            if n >= 1000 {
                *f = 602.5;
            }
            if n >= 2000 {
                *f = 598.0;
            }
        }
        for n in 0..3200 {
            c.set_freq_hz(freqs[n]);
            c.process(&x[n..=n], &mut out);
        }
        // reference: phi[n] = phi[n-1] + 2 pi f[n] / FS, phi[-1] = -2 pi f[0] / FS
        let h = channel_fir();
        let mut phi = -2.0 * PI * freqs[0] / FS;
        let z: Vec<(f64, f64)> = (0..3200)
            .map(|n| {
                phi += 2.0 * PI * freqs[n] / FS;
                (f64::from(x[n]) * phi.cos(), -f64::from(x[n]) * phi.sin())
            })
            .collect();
        assert_eq!(out.len(), 200);
        for (m, b) in out.iter().enumerate() {
            let n = 16 * m;
            let (mut re, mut im) = (0.0, 0.0);
            for (j, hj) in h.iter().enumerate() {
                if n >= j {
                    re += hj * z[n - j].0;
                    im += hj * z[n - j].1;
                }
            }
            assert!(
                (f64::from(b.0) - re).abs() < 1e-5 && (f64::from(b.1) - im).abs() < 1e-5,
                "{m}"
            );
        }
    }

    #[test]
    fn output_count() {
        assert_eq!(run(600.0, &vec![0.0; 1000]).len(), 63);
        assert_eq!(run(600.0, &[]).len(), 0);
    }
}
