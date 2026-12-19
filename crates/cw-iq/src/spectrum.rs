//! Wideband spectrum of an IQ stream (T20.2): Hann-windowed complex FFT rows (the streaming part; the long-term
//! average, peaks and occupancy of `iq check` stay in `cw-wide`).

use crate::error::IqError;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Target width of an FFT bin, Hz (`N = 2^round(log2(fs / 7.8125))`).
pub const TARGET_BIN_HZ: f64 = 7.8125;
/// Half-width of the window of the local background, Hz.
pub const BG_HALF_WIDTH_HZ: f64 = 250.0;
/// A peak must exceed the local background by this many dB.
pub const PEAK_MIN_DB: f64 = 10.0;
/// Minimum distance between reported peaks, Hz.
pub const PEAK_MIN_SPACING_HZ: f64 = 300.0;
/// Nominal width of an occupancy sub-band, Hz.
pub const OCC_BAND_HZ: f64 = 10_000.0;
/// A bin counts as occupied when it exceeds the local background by this many dB.
pub const OCC_MIN_DB: f64 = 6.0;
/// Fraction of the sample rate that the usable band covers at most.
pub const USABLE_FRACTION: f64 = 0.48;

/// FFT length of the spectrum for a sample rate (`2^round(log2(fs / 7.8125))`), the same as [`WideSpectrum::new`] uses.
pub fn fft_len(sample_rate: u32) -> Result<usize, IqError> {
    if !(1000..=2_000_000).contains(&sample_rate) {
        return Err(IqError::Invalid(format!(
            "sample rate {sample_rate} Hz outside 1000..2000000"
        )));
    }
    Ok(1usize << (f64::from(sample_rate) / TARGET_BIN_HZ).log2().round() as u32)
}

/// Streaming spectrum rows. Row `r` covers frames `[r·hop, r·hop + n)` of the stream.
pub struct WideSpectrum {
    /// FFT length.
    pub n: usize,
    /// Distance between rows, frames.
    pub hop: usize,
    /// Frames per second.
    pub fs: f64,
    window: Vec<f32>,
    sum_w: f64,
    sum_w2: f64,
    fft: Arc<dyn Fft<f32>>,
    pending: Vec<(f32, f32)>,
    next_start: u64,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    row: Vec<f32>,
}

impl WideSpectrum {
    /// Creates the analyser for a sample rate (FFT length from [`TARGET_BIN_HZ`], hop `N/4`).
    pub fn new(sample_rate: u32) -> Result<Self, IqError> {
        let n = fft_len(sample_rate)?;
        let fs = f64::from(sample_rate);
        let window: Vec<f32> = (0..n)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32)
            .collect();
        let sum_w: f64 = window.iter().map(|&w| f64::from(w)).sum();
        let sum_w2: f64 = window.iter().map(|&w| f64::from(w).powi(2)).sum();
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        Ok(WideSpectrum {
            n,
            hop: n / 4,
            fs,
            window,
            sum_w,
            sum_w2,
            fft,
            pending: Vec::new(),
            next_start: 0,
            buf: vec![Complex::new(0.0, 0.0); n],
            scratch,
            row: vec![0.0; n],
        })
    }

    /// Width of a bin, Hz.
    pub fn bin_hz(&self) -> f64 {
        self.fs / self.n as f64
    }

    /// Equivalent noise bandwidth of the window, Hz (`fs · Σw² / (Σw)²`).
    pub fn noise_bandwidth_hz(&self) -> f64 {
        self.fs * self.sum_w2 / (self.sum_w * self.sum_w)
    }

    /// Feeds frames; calls `sink(first_frame_of_row, power)` for each completed row, where
    /// `power[j] = |X|² / (Σw)²` for baseband frequency `(j - n/2)·bin_hz` (a complex tone of
    /// amplitude A at a bin centre gives A²). The frame counter starts at the first frame fed
    /// (or at `start_frame` of the last call of [`WideSpectrum::restart`]).
    pub fn process(&mut self, frames: &[(f32, f32)], sink: &mut dyn FnMut(u64, &[f32])) {
        self.pending.extend_from_slice(frames);
        let mut used = 0usize;
        let norm = (self.sum_w * self.sum_w) as f32;
        while self.pending.len() - used >= self.n {
            let frames = &self.pending[used..used + self.n];
            for ((b, w), &(i, q)) in self.buf.iter_mut().zip(&self.window).zip(frames) {
                *b = Complex::new(i * w, q * w);
            }
            self.fft
                .process_with_scratch(&mut self.buf, &mut self.scratch);
            // row[j] is bin (j + n/2) mod n: the upper half of the FFT first, then the lower half
            let h = self.n / 2;
            let (lower, upper) = self.buf.split_at(h);
            let (row_lo, row_hi) = self.row.split_at_mut(h);
            for (r, c) in row_lo.iter_mut().zip(upper) {
                *r = (c.re * c.re + c.im * c.im) / norm;
            }
            for (r, c) in row_hi.iter_mut().zip(lower) {
                *r = (c.re * c.re + c.im * c.im) / norm;
            }
            sink(self.next_start, &self.row);
            self.next_start += self.hop as u64;
            used += self.hop;
        }
        self.pending.drain(..used);
    }

    /// Forgets buffered frames and sets the number of the next frame fed.
    pub fn restart(&mut self, start_frame: u64) {
        self.pending.clear();
        self.next_start = start_frame;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn tone_frames(fs: f64, f: f64, a: f64, n: usize) -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let p = 2.0 * PI * f * i as f64 / fs;
                ((a * p.cos()) as f32, (a * p.sin()) as f32)
            })
            .collect()
    }

    #[test]
    fn fft_len_matches_the_analyser() {
        for fs in [1000, 32_000, 96_000, 100_000, 192_000, 2_000_000] {
            assert_eq!(fft_len(fs).unwrap(), WideSpectrum::new(fs).unwrap().n);
        }
        assert!(fft_len(999).is_err());
        assert!(fft_len(2_000_001).is_err());
    }

    #[test]
    fn geometry_for_100_khz() {
        let s = WideSpectrum::new(100_000).unwrap();
        assert_eq!(s.n, 16384);
        assert_eq!(s.hop, 4096);
        assert!((s.bin_hz() - 6.1035).abs() < 1e-3);
        // ENBW of the Hann window is 1.5 bins.
        assert!((s.noise_bandwidth_hz() / s.bin_hz() - 1.5).abs() < 1e-3);
        assert!(WideSpectrum::new(10).is_err());
    }

    #[test]
    fn tone_at_a_bin_centre_gives_a_squared_and_the_right_bin() {
        let mut s = WideSpectrum::new(100_000).unwrap();
        let f = -5120.0 * s.bin_hz();
        let x = tone_frames(100_000.0, f, 0.1, 40_000);
        let mut rows = 0;
        s.process(&x, &mut |start, row| {
            let (k, &p) = row
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            assert_eq!(k, 16384 / 2 - 5120);
            assert!((f64::from(p) - 0.01).abs() < 1e-4, "{p}");
            assert_eq!(start, rows * 4096);
            rows += 1;
        });
        assert_eq!(rows, (40_000 - 16384) / 4096 + 1);
        // Fed in pieces the rows are the same.
        let mut s2 = WideSpectrum::new(100_000).unwrap();
        let mut n2 = 0;
        for c in x.chunks(777) {
            s2.process(c, &mut |_, _| n2 += 1);
        }
        assert_eq!(n2, rows);
    }
}
