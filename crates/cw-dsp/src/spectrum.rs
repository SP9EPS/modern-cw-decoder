//! Spectrum analyzer for the whole audio band (T2.4).

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::Arc;

/// FFT length (128 ms at 8 kHz).
pub const SPEC_FFT: usize = 1024;
/// Hop between rows in samples (32 ms).
pub const SPEC_HOP: usize = 256;
/// Number of bins per row.
pub const SPEC_BINS: usize = 513;
/// Bin width in Hz.
pub const SPEC_BIN_HZ: f64 = 7.8125;

/// Streaming spectrum analyzer producing one power row per 256 samples.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    inv_sum_w_sq4: f32,
    ring: Vec<f32>,
    total: u64,
    next_row: u64,
    work: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumAnalyzer {
    /// Create an analyzer.
    pub fn new() -> Self {
        let fft = FftPlanner::<f32>::new().plan_fft_forward(SPEC_FFT);
        let w: Vec<f64> = (0..SPEC_FFT)
            .map(|n| 0.5 - 0.5 * (2.0 * PI * n as f64 / SPEC_FFT as f64).cos())
            .collect();
        let sum: f64 = w.iter().sum();
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        SpectrumAnalyzer {
            fft,
            window: w.iter().map(|&v| v as f32).collect(),
            inv_sum_w_sq4: (4.0 / (sum * sum)) as f32,
            ring: vec![0.0; SPEC_FFT],
            total: 0,
            next_row: 0,
            work: vec![Complex::new(0.0, 0.0); SPEC_FFT],
            scratch,
            power: vec![0.0; SPEC_BINS],
        }
    }

    /// The number of samples consumed so far (row `r` spans the samples `SPEC_HOP * r .. SPEC_HOP * r + SPEC_FFT`).
    pub fn total_samples(&self) -> u64 {
        self.total
    }

    /// Capacity (bytes) of the internal buffers (fixed size; for memory-bound tests).
    pub fn debug_buffer_bytes(&self) -> usize {
        self.ring.capacity() * 4
            + self.work.capacity() * 8
            + self.scratch.capacity() * 8
            + self.power.capacity() * 4
    }

    /// Consumes 8 kHz audio. For every completed row calls `on_row(row_index, power)`
    /// with linear power per bin (a sine of amplitude `A` centred on a bin gives `A²`).
    pub fn process(&mut self, audio: &[f32], on_row: &mut dyn FnMut(u64, &[f32])) {
        for &x in audio {
            self.ring[(self.total % SPEC_FFT as u64) as usize] = x;
            self.total += 1;
            // row r spans samples [256 r, 256 r + 1024)
            if self.total >= (SPEC_FFT as u64) + SPEC_HOP as u64 * self.next_row {
                self.row(on_row);
            }
        }
    }

    fn row(&mut self, on_row: &mut dyn FnMut(u64, &[f32])) {
        let start = SPEC_HOP as u64 * self.next_row;
        for n in 0..SPEC_FFT {
            let v = self.ring[((start + n as u64) % SPEC_FFT as u64) as usize];
            self.work[n] = Complex::new(v * self.window[n], 0.0);
        }
        self.transform();
        on_row(self.next_row, &self.power);
        self.next_row += 1;
    }

    /// The power of the one row that a window of [`SPEC_FFT`] samples makes, as [`SpectrumAnalyzer::process`] gives it for the same samples, bit for
    /// bit. Takes nothing from the stream of `process` and gives it nothing: the rows of the past are made with it (FUNC8.5).
    pub fn window_power(&mut self, samples: &[f32; SPEC_FFT]) -> &[f32] {
        for ((w, &v), &h) in self.work.iter_mut().zip(samples).zip(&self.window) {
            *w = Complex::new(v * h, 0.0);
        }
        self.transform();
        &self.power
    }

    /// Transforms the windowed sound in `work` into `power`.
    fn transform(&mut self) {
        self.fft
            .process_with_scratch(&mut self.work, &mut self.scratch);
        for (k, p) in self.power.iter_mut().enumerate() {
            let c = self.work[k];
            let mut v = (c.re * c.re + c.im * c.im) * self.inv_sum_w_sq4;
            if k == 0 || k == SPEC_BINS - 1 {
                v /= 4.0; // DC and Nyquist are not doubled
            }
            *p = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;
    use cw_testkit::{blocks, noise, tone};

    fn rows(x: &[f32], split: bool) -> Vec<(u64, Vec<f32>)> {
        let mut a = SpectrumAnalyzer::new();
        let mut out = Vec::new();
        let mut cb = |i: u64, p: &[f32]| out.push((i, p.to_vec()));
        if split {
            for b in blocks(x) {
                a.process(b, &mut cb);
            }
        } else {
            a.process(x, &mut cb);
        }
        out
    }

    #[test]
    fn sine_on_bin() {
        let r = rows(&tone(1000.0, 0.5, 4096), false);
        let p = &r[0].1;
        assert!((f64::from(p[128]) / 0.25 - 1.0).abs() < 0.01, "{}", p[128]);
        for (k, v) in p.iter().enumerate() {
            if k.abs_diff(128) >= 4 {
                assert!(*v < 1e-6, "bin {k}: {v}");
            }
        }
    }

    #[test]
    fn row_counts_and_indices() {
        for n in [0usize, 1023, 1024, 1279, 1280, 5000] {
            let r = rows(&vec![0.1; n], false);
            let want = if n < 1024 { 0 } else { (n - 1024) / 256 + 1 };
            assert_eq!(r.len(), want, "{n}");
            for (i, row) in r.iter().enumerate() {
                assert_eq!(row.0, i as u64);
                assert_eq!(row.1.len(), SPEC_BINS);
            }
        }
    }

    #[test]
    fn block_independence() {
        let mut x = noise(0.3, 6000, 4);
        for (a, b) in x.iter_mut().zip(tone(900.0, 0.2, 6000)) {
            *a += b;
        }
        assert_eq!(rows(&x, false), rows(&x, true));
    }

    /// The window function gives the rows of the stream bit for bit, and leaves the stream as it was.
    #[test]
    fn a_window_gives_the_row_of_the_stream() {
        let mut x = noise(0.3, 6000, 9);
        for (a, b) in x.iter_mut().zip(tone(700.0, 0.2, 6000)) {
            *a += b;
        }
        let want = rows(&x, false);
        let mut a = SpectrumAnalyzer::new();
        let mut got = Vec::new();
        let mut cb = |_: u64, p: &[f32]| got.push(p.to_vec());
        a.process(&x[..3000], &mut cb);
        for (r, row) in &want {
            let from = SPEC_HOP * *r as usize;
            let window: &[f32; SPEC_FFT] = x[from..from + SPEC_FFT].try_into().unwrap();
            assert_eq!(a.window_power(window), row.as_slice(), "row {r}");
        }
        a.process(&x[3000..], &mut cb);
        assert_eq!(got, want.into_iter().map(|(_, p)| p).collect::<Vec<_>>());
    }

    #[test]
    fn white_noise_level() {
        let sigma = 0.5f64;
        let mut rng = Rng::from_seed(2);
        let x: Vec<f32> = (0..8000 * 20)
            .map(|_| (sigma * rng.normal()) as f32)
            .collect();
        let r = rows(&x, false);
        let (mut sum, mut cnt) = (0.0f64, 0usize);
        for (_, p) in &r {
            for v in &p[1..512] {
                sum += f64::from(*v);
                cnt += 1;
            }
        }
        let want = sigma * sigma * 1.5 * 4.0 / 1024.0;
        assert!(
            (sum / cnt as f64 / want - 1.0).abs() < 0.1,
            "{}",
            sum / cnt as f64 / want
        );
    }
}
