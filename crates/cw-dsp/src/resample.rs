//! Rational polyphase resampler to 8 kHz (SPEC §6).

use crate::error::DspError;
use std::f64::consts::PI;

const SUPPORTED: [u32; 10] = cw_core::limits::AUDIO_SAMPLE_RATES;

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// Streaming resampler `fs_in -> 8000 Hz`.
pub struct Resampler {
    passthrough: bool,
    l: usize,
    m: usize,
    h: Vec<f64>,
    n_hist: usize,
    /// Input samples; `buf[0]` has global index `base`.
    buf: Vec<f32>,
    base: usize,
    /// Index of the next output sample.
    k: u64,
}

/// Prototype low-pass filter of SPEC §6 (length `24 * max(L, M) + 1`, DC gain `L`).
fn prototype(fs_in: u32, l: usize, m: usize) -> Vec<f64> {
    let len = 24 * l.max(m) + 1;
    let fc = 3700.0 / (f64::from(fs_in) * l as f64);
    let centre = (len - 1) as f64 / 2.0;
    let mut h: Vec<f64> = (0..len)
        .map(|j| {
            let jj = j as f64;
            let n = len as f64 - 1.0;
            let w = 0.42 - 0.5 * (2.0 * PI * jj / n).cos() + 0.08 * (4.0 * PI * jj / n).cos();
            2.0 * fc * sinc(2.0 * fc * (jj - centre)) * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    for v in &mut h {
        *v *= l as f64 / sum;
    }
    h
}

impl Resampler {
    /// Err(DspError::UnsupportedSampleRate) for rates not listed in SPEC §6.
    pub fn new(fs_in: u32) -> Result<Self, DspError> {
        if !SUPPORTED.contains(&fs_in) {
            return Err(DspError::UnsupportedSampleRate(fs_in));
        }
        let g = gcd(8000, fs_in);
        let (l, m) = ((8000 / g) as usize, (fs_in / g) as usize);
        let passthrough = fs_in == 8000;
        let h = if passthrough {
            vec![]
        } else {
            prototype(fs_in, l, m)
        };
        let n_hist = h.len().div_ceil(l).max(1);
        Ok(Resampler {
            passthrough,
            l,
            m,
            h,
            n_hist,
            buf: vec![0.0; n_hist],
            base: 0,
            k: 0,
        })
    }

    /// Capacity (bytes) of the internal history buffer.
    pub fn debug_buffer_bytes(&self) -> usize {
        self.buf.capacity() * std::mem::size_of::<f32>()
    }

    /// Appends resampled 8 kHz samples to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.passthrough {
            out.extend_from_slice(input);
            return;
        }
        // buffer starts with n_hist zeros representing x[-n_hist..0]
        self.buf.extend_from_slice(input);
        // global input index of the last available sample, in "x" coordinates:
        // buf[i] has x-index base + i - n_hist (the zero history sits before index 0)
        let offset = self.n_hist;
        let last = (self.base + self.buf.len()) as i64 - offset as i64 - 1;
        loop {
            let pos = self.k * self.m as u64;
            let q = (pos / self.l as u64) as i64;
            if q > last {
                break;
            }
            let p = (pos % self.l as u64) as usize;
            let mut acc = 0.0f64;
            let mut idx = p;
            let mut i = 0usize;
            while idx < self.h.len() {
                let xi = q - i as i64;
                let b = xi + offset as i64 - self.base as i64;
                if b >= 0 {
                    acc += self.h[idx] * f64::from(self.buf[b as usize]);
                }
                idx += self.l;
                i += 1;
            }
            out.push(acc as f32);
            self.k += 1;
        }
        // drop samples that can no longer be needed
        let q_next = ((self.k * self.m as u64) / self.l as u64) as i64;
        let keep_from =
            (q_next - self.n_hist as i64 + 1 + offset as i64 - self.base as i64).max(0) as usize;
        let drop = keep_from.min(self.buf.len());
        if drop > 0 {
            self.buf.drain(..drop);
            self.base += drop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_testkit::{peak_freq, random_blocks, rms};

    fn tone_at(fs: u32, f: f64, a: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (a * (2.0 * PI * f * i as f64 / f64::from(fs)).sin()) as f32)
            .collect()
    }

    fn run(fs: u32, x: &[f32]) -> Vec<f32> {
        let mut r = Resampler::new(fs).unwrap();
        let mut out = Vec::new();
        r.process(x, &mut out);
        out
    }

    fn amp(fs: u32, f: f64) -> f64 {
        let y = run(fs, &tone_at(fs, f, 0.5, fs as usize));
        rms(&y[100..]) * 2f64.sqrt()
    }

    #[test]
    fn prototype_check_values() {
        // SPEC §6: 145 taps at 48 kHz; <= 0.1 dB at 3000 Hz, >= 65 dB above 4600 Hz
        let h = prototype(48000, 1, 6);
        assert_eq!(h.len(), 145);
        let resp = |f: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, c) in h.iter().enumerate() {
                let w = 2.0 * PI * f / 48000.0 * j as f64;
                re += c * w.cos();
                im -= c * w.sin();
            }
            20.0 * re.hypot(im).log10()
        };
        assert!(resp(3000.0).abs() <= 0.1);
        let mut f = 4600.0;
        while f < 24000.0 {
            assert!(resp(f) <= -65.0, "{f}: {}", resp(f));
            f += 50.0;
        }
    }

    #[test]
    fn tone_48k() {
        let y = run(48000, &tone_at(48000, 1000.0, 0.5, 48000));
        assert!((peak_freq(&y[100..7900]) - 1000.0).abs() < 2.0);
        assert!((rms(&y[100..]) * 2f64.sqrt() / 0.5 - 1.0).abs() < 0.01);
    }

    #[test]
    fn attenuation_48k() {
        assert!((amp(48000, 3000.0) / 0.5).log10() * 20.0 >= -0.1);
        let x = tone_at(48000, 5000.0, 0.5, 48000);
        let y = run(48000, &x);
        let db = 20.0 * (rms(&y[100..]) / rms(&x)).log10();
        assert!(db <= -60.0, "{db}");
    }

    #[test]
    fn tone_44k1() {
        let y = run(44100, &tone_at(44100, 700.0, 0.5, 44100));
        assert!((peak_freq(&y[100..7900]) - 700.0).abs() < 2.0);
        assert!((rms(&y[100..]) * 2f64.sqrt() / 0.5 - 1.0).abs() < 0.01);
    }

    #[test]
    fn kiwi_12k() {
        let y = run(12000, &tone_at(12000, 700.0, 0.5, 12000));
        assert!((peak_freq(&y[100..7900]) - 700.0).abs() < 2.0);
        assert!((rms(&y[100..]) * 2f64.sqrt() / 0.5 - 1.0).abs() < 0.01);
        let x = tone_at(12000, 5000.0, 0.5, 12000);
        let y = run(12000, &x);
        assert!(20.0 * (rms(&y[100..]) / rms(&x)).log10() <= -60.0);
    }

    #[test]
    fn high_rate_sound_cards_192k_176k_88k() {
        for fs in [192_000u32, 176_400, 88_200] {
            // a 700 Hz tone keeps its frequency and level, 5 kHz is removed (SPEC section 6 filter)
            let y = run(fs, &tone_at(fs, 700.0, 0.5, fs as usize));
            assert!((peak_freq(&y[100..7900]) - 700.0).abs() < 2.0, "{fs}");
            assert!(
                (rms(&y[100..]) * 2f64.sqrt() / 0.5 - 1.0).abs() < 0.01,
                "{fs}"
            );
            let x = tone_at(fs, 5000.0, 0.5, fs as usize);
            let y = run(fs, &x);
            assert!(20.0 * (rms(&y[100..]) / rms(&x)).log10() <= -60.0, "{fs}");
        }
    }

    #[test]
    fn output_length() {
        for fs in SUPPORTED {
            for n in [0usize, 1, 1000, 12345, 100_000] {
                let y = run(fs, &vec![0.1; n]);
                let want = (n as u64 * 8000 / u64::from(fs)) as i64;
                assert!(
                    (y.len() as i64 - want).abs() <= 1,
                    "{fs} {n}: {} vs {want}",
                    y.len()
                );
            }
        }
    }

    #[test]
    fn rational_factors() {
        for (fs, l, m) in [
            (48000, 1, 6),
            (44100, 80, 441),
            (16000, 1, 2),
            (12000, 2, 3),
            (192000, 1, 24),
            (96000, 1, 12),
            (176400, 20, 441),
            (88200, 40, 441),
        ] {
            let r = Resampler::new(fs).unwrap();
            assert_eq!((r.l, r.m), (l, m), "{fs}");
        }
    }

    #[test]
    fn empty_blocks_are_harmless() {
        let x = tone_at(44100, 700.0, 0.5, 5000);
        let whole = run(44100, &x);
        let mut r = Resampler::new(44100).unwrap();
        let mut out = Vec::new();
        for c in x.chunks(3) {
            r.process(&[], &mut out);
            r.process(c, &mut out);
        }
        assert_eq!(out, whole);
    }

    #[test]
    fn passthrough_and_error() {
        let x = tone_at(8000, 500.0, 0.3, 1000);
        assert_eq!(run(8000, &x), x);
        assert_eq!(
            Resampler::new(12345).err(),
            Some(DspError::UnsupportedSampleRate(12345))
        );
    }

    #[test]
    fn block_independence() {
        for fs in [48000u32, 44100, 12000, 16000, 22050, 96000] {
            let x: Vec<f32> = tone_at(fs, 900.0, 0.5, fs as usize / 2);
            let whole = run(fs, &x);
            let mut r = Resampler::new(fs).unwrap();
            let mut out = Vec::new();
            for b in cw_testkit::blocks(&x) {
                r.process(b, &mut out);
            }
            assert_eq!(out, whole, "{fs}");
            let mut r = Resampler::new(fs).unwrap();
            let mut out = Vec::new();
            for b in random_blocks(&x, 2000, 7) {
                r.process(b, &mut out);
            }
            assert_eq!(out, whole, "{fs} random");
        }
    }
}
