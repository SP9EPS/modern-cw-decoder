//! Wideband spectrum of an IQ stream (T20.2): Hann-windowed complex FFT rows (the streaming part; the long-term
//! average, peaks and occupancy of `iq check` stay in `cw-wide`).

use crate::error::IqError;
use crate::history::{History, BLOCK};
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

/// What the computation of a row needs besides the frames. Nothing is remembered in it between two rows, so one set can serve many
/// spectra in turn (and stays in the cache of the processor then).
#[derive(Default)]
pub(crate) struct RowBuffers {
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// The power of the row, as [`WideSpectrum::process`] gives it.
    pub(crate) row: Vec<f32>,
}

/// Streaming spectrum rows. Row `r` covers frames `[r·hop, r·hop + n)` of the stream.
pub struct WideSpectrum {
    /// FFT length.
    pub n: usize,
    /// Distance between rows, frames.
    pub hop: usize,
    /// Frames per second.
    pub fs: f64,
    window: Arc<Vec<f32>>,
    sum_w: f64,
    sum_w2: f64,
    fft: Arc<dyn Fft<f32>>,
    pending: Vec<(f32, f32)>,
    next_start: u64,
    work: RowBuffers,
}

impl WideSpectrum {
    /// Creates the analyser for a sample rate (FFT length from [`TARGET_BIN_HZ`], hop `N/4`).
    pub fn new(sample_rate: u32) -> Result<Self, IqError> {
        let n = fft_len(sample_rate)?;
        Self::with_len(sample_rate, n, n / 4)
    }

    /// An analyser with another FFT length and another distance between rows.
    pub fn with_len(sample_rate: u32, n: usize, hop: usize) -> Result<Self, IqError> {
        if !(16..=1 << 20).contains(&n) || !n.is_multiple_of(2) || hop == 0 || hop > n {
            return Err(IqError::Invalid(format!("rows of {n} frames, {hop} apart")));
        }
        let fs = f64::from(sample_rate);
        let window: Vec<f32> = (0..n)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32)
            .collect();
        let sum_w: f64 = window.iter().map(|&w| f64::from(w)).sum();
        let sum_w2: f64 = window.iter().map(|&w| f64::from(w).powi(2)).sum();
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        Ok(WideSpectrum {
            n,
            hop,
            fs,
            window: Arc::new(window),
            sum_w,
            sum_w2,
            fft,
            pending: Vec::new(),
            next_start: 0,
            work: RowBuffers::default(),
        })
    }

    /// Another analyser of the same sample rate, for another stream; the tables are shared.
    #[cfg(feature = "skimmer")]
    pub(crate) fn sibling(&self) -> WideSpectrum {
        WideSpectrum {
            window: self.window.clone(),
            fft: self.fft.clone(),
            pending: Vec::new(),
            next_start: 0,
            work: RowBuffers::default(),
            ..*self
        }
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
        let mut w = std::mem::take(&mut self.work);
        self.fit(&mut w);
        while self.pending.len() - used >= self.n {
            self.load(&mut w, 0, &self.pending[used..used + self.n]);
            self.transform(&mut w);
            sink(self.next_start, &w.row);
            self.next_start += self.hop as u64;
            used += self.hop;
        }
        self.work = w;
        self.pending.drain(..used);
    }

    /// The first frame of the next row.
    pub(crate) fn next_start(&self) -> u64 {
        self.next_start
    }

    /// The next row of a stream whose frames are kept in `hist` (instead of [`WideSpectrum::process`], which keeps its own): its
    /// first frame and, in `w.row`, its power; `None` as long as not all of its frames have come.
    pub(crate) fn next_row(&mut self, hist: &History, w: &mut RowBuffers) -> Option<u64> {
        let (start, end) = (self.next_start, self.next_start + self.n as u64);
        if end > hist.end() {
            return None;
        }
        self.fit(w);
        let mut at = start;
        while at < end {
            let to = ((at / BLOCK + 1) * BLOCK).min(end);
            self.load(w, (at - start) as usize, hist.get(at, to)?);
            at = to;
        }
        self.transform(w);
        self.next_start += self.hop as u64;
        Some(start)
    }

    fn fit(&self, w: &mut RowBuffers) {
        let zero = Complex::new(0.0, 0.0);
        w.buf.resize(self.n, zero);
        w.scratch.resize(self.fft.get_inplace_scratch_len(), zero);
        w.row.resize(self.n, 0.0);
    }

    /// Windows `frames`, which are the frames `at ..` of the row.
    fn load(&self, w: &mut RowBuffers, at: usize, frames: &[(f32, f32)]) {
        for ((b, w), &(i, q)) in w.buf[at..].iter_mut().zip(&self.window[at..]).zip(frames) {
            *b = Complex::new(i * w, q * w);
        }
    }

    /// The power spectrum of the frames loaded.
    fn transform(&self, w: &mut RowBuffers) {
        let norm = (self.sum_w * self.sum_w) as f32;
        self.fft.process_with_scratch(&mut w.buf, &mut w.scratch);
        // row[j] is bin (j + n/2) mod n: the upper half of the FFT first, then the lower half
        let h = self.n / 2;
        let (lower, upper) = w.buf.split_at(h);
        let (row_lo, row_hi) = w.row.split_at_mut(h);
        for (r, c) in row_lo.iter_mut().zip(upper) {
            *r = (c.re * c.re + c.im * c.im) / norm;
        }
        for (r, c) in row_hi.iter_mut().zip(lower) {
            *r = (c.re * c.re + c.im * c.im) / norm;
        }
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
    use cw_core::rng::Rng;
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

    /// T44.30: the rows made from the history are the rows of [`WideSpectrum::process`], bit for bit: for a stream that starts
    /// anywhere inside a block, for frames that come in pieces of any size, and with buffers used for another spectrum before.
    #[test]
    fn rows_from_the_history_are_the_rows_of_the_stream() {
        let mut rng = Rng::from_seed(4430);
        let mut w = RowBuffers::default();
        for (rate, start) in [
            (48_000u32, 0u64),
            (48_000, 12_345),
            (384_000, BLOCK + 1),
            (16_000, 3 * BLOCK - 1),
        ] {
            let mut stream = WideSpectrum::new(rate).unwrap();
            stream.restart(start);
            let n = stream.n;
            let x: Vec<(f32, f32)> = (0..3 * n + 777)
                .map(|_| (rng.normal() as f32, rng.normal() as f32))
                .collect();
            let mut want: Vec<(u64, Vec<f32>)> = Vec::new();
            stream.process(&x, &mut |at, row| want.push((at, row.to_vec())));
            assert_eq!(want.len(), (x.len() - n) / stream.hop + 1);

            let mut spec = WideSpectrum::new(rate).unwrap();
            spec.restart(start);
            let mut hist = History::new(start);
            let mut want = want.into_iter();
            let mut rest = &x[..];
            while !rest.is_empty() {
                let some = rng.int_range(1, n as i64) as usize;
                let (now, later) = rest.split_at(some.min(rest.len()));
                rest = later;
                // nobody needs the frames before the next row
                hist.push(now, 1 << 30, spec.next_start());
                while let Some(at) = spec.next_row(&hist, &mut w) {
                    let (want_at, row) = want.next().unwrap();
                    assert_eq!((at, w.row.len()), (want_at, n));
                    let same = |(a, b): (&f32, &f32)| a.to_bits() == b.to_bits();
                    assert!(w.row.iter().zip(&row).all(same), "rate {rate} row {at}");
                }
            }
            assert!(want.next().is_none());
        }
    }
}
