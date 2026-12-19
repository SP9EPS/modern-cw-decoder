//! The input decimator (T44.4): brings the IQ stream of a receiver (for example 2.4 MS/s) down to the working rate
//! (for example 240 kHz) by an integer factor, with a cascade of linear-phase Kaiser FIR stages.
//!
//! Guarantees, for the final output rate `fo`: the useful band is `|f| <= 0.4 fo`; a signal that would fold into
//! the useful band (`f = k fo + g`, `k != 0`, `|g| <= 0.4 fo`) is attenuated by at least 80 dB (the design aims at 90 dB);
//! the useful band is flat to well within 0.1 dB. The output is a pure function of the input samples: the same for any
//! way the input is cut into blocks. The first output needs a full filter length of input ("valid" convolution).

use crate::Frame;
use std::f64::consts::PI;

/// Stop-band attenuation the filters are designed for (dB).
const DESIGN_DB: f64 = 90.0;
/// Edge of the useful band as a fraction of the output rate.
const USEFUL: f64 = 0.4;
/// Largest prime factor of the decimation that is accepted (a bigger one would need a very long filter).
const MAX_PRIME: u32 = 61;

/// Errors of the decimator set-up.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DecimateError {
    /// The input rate is not a whole multiple of the output rate, or a rate is 0.
    #[error("{0} Hz cannot be decimated to {1} Hz by a whole factor")]
    NotWhole(u32, u32),
    /// The factor has a prime factor above [`MAX_PRIME`] (61).
    #[error("the factor {0} has a prime factor above 61")]
    TooCoarse(u32),
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0f64, 1.0f64);
    for k in 1..60 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
        if term < 1e-18 * sum {
            break;
        }
    }
    sum
}

/// Taps of a Kaiser-windowed low-pass with the pass-band edge `fp` and the stop-band edge `fs` (Hz) at the sample rate
/// `rate`, unit gain at DC, odd length, symmetric.
pub fn kaiser_lowpass(rate: f64, fp: f64, fs: f64, atten_db: f64) -> Vec<f64> {
    let df = (fs - fp) / rate;
    let mut n = ((atten_db - 7.95) / (14.36 * df)).ceil() as usize + 1;
    if n.is_multiple_of(2) {
        n += 1;
    }
    let beta = 0.1102 * (atten_db - 8.7);
    let fc = 0.5 * (fp + fs) / rate;
    let mid = (n - 1) as f64 / 2.0;
    let mut h: Vec<f64> = (0..n)
        .map(|j| {
            let m = j as f64 - mid;
            let sinc = if m == 0.0 {
                2.0 * fc
            } else {
                (2.0 * PI * fc * m).sin() / (PI * m)
            };
            let r = m / mid;
            sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= sum);
    h
}

fn prime_factors(mut d: u32) -> Vec<u32> {
    let mut f = Vec::new();
    let mut p = 2;
    while p * p <= d {
        while d.is_multiple_of(p) {
            f.push(p);
            d /= p;
        }
        p += 1;
    }
    if d > 1 {
        f.push(d);
    }
    f.sort_unstable_by(|a, b| b.cmp(a));
    f
}

struct Stage {
    m: usize,
    /// Symmetric taps (f32), odd length.
    taps: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Stage {
    fn new(rate_in: f64, m: usize, fo_final: f64, rate_out: f64) -> Stage {
        let fp = USEFUL * fo_final;
        let fs = rate_out - fp;
        let taps = kaiser_lowpass(rate_in, fp, fs, DESIGN_DB)
            .into_iter()
            .map(|v| v as f32)
            .collect();
        Stage {
            m,
            taps,
            re: Vec::new(),
            im: Vec::new(),
        }
    }

    /// Appends the outputs the new input completes. y[k] = sum_j h[j] x[k m + j].
    fn process(&mut self, input: &[Frame], out: &mut Vec<Frame>) {
        for &(i, q) in input {
            self.re.push(i);
            self.im.push(q);
        }
        let n = self.taps.len();
        let half = n / 2;
        let mut start = 0usize;
        while start + n <= self.re.len() {
            let (xr, xi) = (&self.re[start..start + n], &self.im[start..start + n]);
            let mut ar = self.taps[half] * xr[half];
            let mut ai = self.taps[half] * xi[half];
            for j in 0..half {
                ar += self.taps[j] * (xr[j] + xr[n - 1 - j]);
                ai += self.taps[j] * (xi[j] + xi[n - 1 - j]);
            }
            out.push((ar, ai));
            start += self.m;
        }
        // keep what the next output still needs
        self.re.drain(..start);
        self.im.drain(..start);
    }
}

/// An integer-factor decimator for a stream of IQ frames.
pub struct Decimator {
    stages: Vec<Stage>,
    ratio: u32,
    in_rate: u32,
    scratch: [Vec<Frame>; 2],
}

impl Decimator {
    /// A cascade for `in_rate` -> `out_rate`; the stages take the prime factors of the ratio, largest first.
    pub fn new(in_rate: u32, out_rate: u32) -> Result<Decimator, DecimateError> {
        let d = Self::ratio_of(in_rate, out_rate)?;
        let mut stages = Vec::new();
        let mut rate = f64::from(in_rate);
        for p in prime_factors(d) {
            let out = rate / f64::from(p);
            stages.push(Stage::new(rate, p as usize, f64::from(out_rate), out));
            rate = out;
        }
        Ok(Decimator {
            stages,
            ratio: d,
            in_rate,
            scratch: [Vec::new(), Vec::new()],
        })
    }

    /// The same result with one filter for the whole factor (the plain design the cascade is measured against).
    pub fn single_stage(in_rate: u32, out_rate: u32) -> Result<Decimator, DecimateError> {
        let d = Self::ratio_of(in_rate, out_rate)?;
        let stages = if d == 1 {
            Vec::new()
        } else {
            vec![Stage::new(
                f64::from(in_rate),
                d as usize,
                f64::from(out_rate),
                f64::from(out_rate),
            )]
        };
        Ok(Decimator {
            stages,
            ratio: d,
            in_rate,
            scratch: [Vec::new(), Vec::new()],
        })
    }

    fn ratio_of(in_rate: u32, out_rate: u32) -> Result<u32, DecimateError> {
        if in_rate == 0 || out_rate == 0 || !in_rate.is_multiple_of(out_rate) {
            return Err(DecimateError::NotWhole(in_rate, out_rate));
        }
        let d = in_rate / out_rate;
        if prime_factors(d).first().is_some_and(|&p| p > MAX_PRIME) {
            return Err(DecimateError::TooCoarse(d));
        }
        Ok(d)
    }

    /// The factor.
    pub fn ratio(&self) -> u32 {
        self.ratio
    }

    /// The output rate.
    pub fn out_rate(&self) -> u32 {
        self.in_rate / self.ratio
    }

    /// Group delay in input frames: the input frame this much before an output frame's position is what it describes.
    pub fn delay_frames(&self) -> f64 {
        let mut delay = 0.0;
        let mut step = 1.0;
        for s in &self.stages {
            delay += (s.taps.len() - 1) as f64 / 2.0 * step;
            step *= s.m as f64;
        }
        delay
    }

    /// Feeds frames; appends the output frames they complete to `out`. With a ratio of 1 the frames pass unchanged.
    pub fn process(&mut self, input: &[Frame], out: &mut Vec<Frame>) {
        if self.stages.is_empty() {
            out.extend_from_slice(input);
            return;
        }
        let last = self.stages.len() - 1;
        let mut cur = 0usize;
        for (k, st) in self.stages.iter_mut().enumerate() {
            let [a, b] = &mut self.scratch;
            let (src_buf, dst_buf) = if cur == 0 { (a, b) } else { (b, a) };
            dst_buf.clear();
            if k == 0 {
                if k == last {
                    st.process(input, out);
                } else {
                    st.process(input, dst_buf);
                }
            } else if k == last {
                st.process(src_buf, out);
            } else {
                st.process(src_buf, dst_buf);
            }
            cur ^= 1;
        }
    }
}
