//! The noise of a whole received band (T44.46d): most bins of a wide spectrum are empty, so a low percentile of them is the noise, whoever sends.

use crate::error::IqError;
use crate::spectrum::WideSpectrum;
use std::collections::VecDeque;

/// Frames of one spectrum.
const ROW: usize = 1024;
/// Bins left out at each edge (10 %: the filter of the receiver falls off there).
const EDGE: usize = ROW / 10;
/// Bins left out on both sides of the centre (the spike of the receiver), and the centre.
const AROUND_CENTRE: usize = 2;
/// Measurements of so many in a second are taken of the sound that goes on.
const PER_SECOND: u32 = 4;
/// So many of the last measurements are kept.
const KEPT: usize = 8;
/// With fewer kept measurements there is no usual level.
const ENOUGH: usize = 4;

/// The level of the noise of a band: the 25th percentile of the power of the bins of a spectrum, per hertz.
pub struct BandLevel {
    spec: WideSpectrum,
    /// A quarter of a second, in frames.
    period: usize,
    /// Frames of the period so far.
    at: usize,
    /// The first frames of the period.
    head: Vec<(f32, f32)>,
    bins: Vec<f32>,
    kept: VecDeque<f64>,
}

/// The middle of some values (of two, their mean); `None` of none.
fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some((*values.get(n.checked_sub(1)? / 2)? + *values.get(n / 2)?) / 2.0)
}

/// The level of one spectrum of [`ROW`] frames.
fn level(spec: &mut WideSpectrum, bins: &mut Vec<f32>, row: &[(f32, f32)]) -> Option<f64> {
    let width = spec.noise_bandwidth_hz();
    let mut found = None;
    spec.restart(0);
    spec.process(row, &mut |_, power| {
        let centre = power.len() / 2;
        bins.clear();
        bins.extend_from_slice(&power[EDGE..centre - AROUND_CENTRE]);
        bins.extend_from_slice(&power[centre + AROUND_CENTRE + 1..power.len() - EDGE]);
        let k = (bins.len() - 1) / 4;
        let (_, p, _) = bins.select_nth_unstable_by(k, f32::total_cmp);
        found = Some(f64::from(*p) / width);
    });
    found
}

impl BandLevel {
    /// For a stream of `sample_rate` frames per second.
    pub fn new(sample_rate: u32) -> Result<Self, IqError> {
        Ok(BandLevel {
            spec: WideSpectrum::with_len(sample_rate, ROW, ROW)?,
            period: (sample_rate / PER_SECOND).max(ROW as u32) as usize,
            at: 0,
            head: Vec::with_capacity(ROW),
            bins: Vec::with_capacity(ROW),
            kept: VecDeque::with_capacity(KEPT),
        })
    }

    /// Takes frames of the sound that goes on: one measurement of each quarter second, however the frames are cut.
    pub fn hear(&mut self, mut frames: &[(f32, f32)]) {
        while !frames.is_empty() {
            let n = frames.len().min(self.period - self.at);
            let wanted = ROW.saturating_sub(self.head.len()).min(n);
            self.head.extend_from_slice(&frames[..wanted]);
            self.at += n;
            frames = &frames[n..];
            if self.at == self.period {
                if let Some(v) = level(&mut self.spec, &mut self.bins, &self.head) {
                    if self.kept.len() == KEPT {
                        self.kept.pop_front();
                    }
                    self.kept.push_back(v);
                }
                self.head.clear();
                self.at = 0;
            }
        }
    }

    /// The median of the kept measurements (power per hertz); `None` with fewer than four.
    pub fn usual(&self) -> Option<f64> {
        if self.kept.len() < ENOUGH {
            return None;
        }
        let mut v: Vec<f64> = self.kept.iter().copied().collect();
        median(&mut v)
    }

    /// The level of a short stretch: the median of the spectra of its second half. `None` when that half is shorter than one spectrum.
    pub fn of(&mut self, frames: &[(f32, f32)]) -> Option<f64> {
        let (rows, _) = frames[frames.len() / 2..].as_chunks::<ROW>();
        let mut v: Vec<f64> = rows
            .iter()
            .filter_map(|row| level(&mut self.spec, &mut self.bins, row))
            .collect();
        median(&mut v)
    }

    /// Multiplies the kept measurements by a ratio of powers.
    pub fn scale(&mut self, ratio: f64) {
        self.kept.iter_mut().for_each(|v| *v *= ratio);
    }

    /// Forgets all measurements (another part of the radio spectrum is received).
    pub fn forget(&mut self) {
        self.kept.clear();
        self.head.clear();
        self.at = 0;
    }

    /// Takes over the kept measurements of another (of another sample rate: they are per hertz).
    pub fn take_over(&mut self, other: &BandLevel) {
        self.kept.clone_from(&other.kept);
    }
}
