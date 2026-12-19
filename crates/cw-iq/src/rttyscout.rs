//! Finds RTTY signals in the rows of the wideband spectrum (T44.19, SPEC §17 for the signal; thresholds R2 and R3 of `docs/QUESTIONS.md`).
//!
//! An RTTY signal is two tones a known shift apart (170 Hz for amateur RTTY) that take turns: when the mark is on the space is off. A CW
//! signal is one keyed tone, and two CW stations 170 Hz apart are independent. So the test is on the time series of the two tones in the rows
//! of the spectrum: both are above the floor on average, and their powers are **anti-correlated** over a few seconds (a row is
//! 0.17 s long at 384 kS/s, several bits, so it carries the share of marks in it; the shares of mark and space add up to one).
//!
//! The scout reads the same rows the CW detector reads and changes nothing in them; a [`crate::live::LiveBand`] without it decodes exactly as
//! before (R6). It finds the pair and its centre; the baud rate is for the decoder to try.

use std::collections::VecDeque;

/// Rows of the series the correlation is computed on (about 8 s at 384 kS/s, hop N/4 = 43 ms).
pub const SERIES_ROWS: usize = 192;
/// Fewest rows of a series before a pair can be confirmed.
pub const MIN_ROWS: usize = 100;
/// Both tones must be this far above the floor on average, dB.
pub const TONE_MIN_DB: f64 = 6.0;
/// The mean powers of the two tones may differ by this much, dB.
pub const TONE_BALANCE_DB: f64 = 10.0;
/// A pair is RTTY when the correlation of its tones is below this.
pub const CORR_MAX: f64 = -0.35;
/// A pair is confirmed when this many of the last [`CHECKS`] checks were below [`CORR_MAX`].
pub const CONFIRM_CHECKS: usize = 6;
/// Checks kept per pair.
pub const CHECKS: usize = 8;
/// A pair not seen for this long is forgotten, seconds.
pub const DROP_AFTER_S: f64 = 4.0;
/// Pairs followed at once.
pub const MAX_PAIRS: usize = 128;
/// The distance of the tones from the nominal shift that still counts, bins.
const SHIFT_TOL_BINS: usize = 2;
/// The series takes the power of the bins up to this many on each side of a tone (the keying spreads a tone over some tens of Hz) ...
const SUM_HALF_BINS: usize = 12;
/// ... but only the bins that are this far over the floor on average (the rest is noise that blurs the series).
const SUM_MIN_DB: f64 = 3.0;
/// A tone is a local maximum over this many bins on each side.
const PEAK_HALF_BINS: usize = 3;
/// Bins of a block whose median is the floor.
const FLOOR_BLOCK: usize = 64;
/// Time between two looks at the averages, seconds.
const UPDATE_S: f64 = 0.128;
/// Time constant of the average, seconds.
const AVG_S: f64 = 1.0;

/// An RTTY signal found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RttyFind {
    /// Number of the find (unique while the scout lives).
    pub id: u32,
    /// Baseband frequency of the middle of the two tones, Hz.
    pub center_bb_hz: f64,
    /// Distance of the tones, Hz.
    pub shift_hz: f64,
    /// The weaker tone's mean power over the floor, dB.
    pub snr_db: f64,
    /// Correlation of the two tones' powers (negative for RTTY).
    pub corr: f64,
    /// Time of the first confirmation, seconds of the stream.
    pub t_first_s: f64,
}

struct Pair {
    id: u32,
    lo: usize,
    hi: usize,
    /// The bins that make the series of each tone: the ones around it that stand out of the floor when the pair was found.
    bins: [Vec<usize>; 2],
    shift_hz: f64,
    snr_db: f64,
    series: VecDeque<(f32, f32)>,
    checks: VecDeque<bool>,
    last_seen: f64,
    corr: f64,
    confirmed: Option<f64>,
}

/// The scout of one window.
pub struct RttyScout {
    n: usize,
    bin_hz: f64,
    row_s: f64,
    fs: f64,
    lo: usize,
    hi: usize,
    shifts_bins: Vec<(f64, usize)>,
    avg: Vec<f64>,
    floor: Vec<f64>,
    scratch: Vec<f64>,
    alpha: f64,
    rows: u64,
    update_rows: u64,
    pairs: Vec<Pair>,
    next_id: u32,
}

impl RttyScout {
    /// A scout for rows of `n` bins covering `fs` Hz (ordered from `-fs/2`), `hop` frames apart, looking only at `|f| <= usable_hz`,
    /// for pairs of tones `shifts_hz` apart (170 Hz for amateur RTTY).
    pub fn new(fs: f64, n: usize, hop: usize, usable_hz: f64, shifts_hz: &[f64]) -> Self {
        let bin_hz = fs / n as f64;
        let row_s = hop as f64 / fs;
        let c = n / 2;
        let half = (usable_hz / bin_hz).floor() as usize;
        RttyScout {
            n,
            bin_hz,
            row_s,
            fs,
            lo: c
                .saturating_sub(half)
                .max(SUM_HALF_BINS + PEAK_HALF_BINS + 1),
            hi: (c + half + 1).min(n - SUM_HALF_BINS - PEAK_HALF_BINS - 1),
            shifts_bins: shifts_hz
                .iter()
                .map(|&s| (s, (s / bin_hz).round() as usize))
                .collect(),
            avg: vec![0.0; n],
            floor: vec![0.0; n],
            scratch: Vec::new(),
            alpha: (row_s / AVG_S).min(0.5),
            rows: 0,
            update_rows: (UPDATE_S / row_s).round().max(1.0) as u64,
            pairs: Vec::new(),
            next_id: 1,
        }
    }

    /// Takes one row of power (`power[j]` for baseband frequency `(j - n/2)·bin_hz`) that starts at frame `start_frame`.
    pub fn push_row(&mut self, start_frame: u64, power: &[f32]) {
        self.rows += 1;
        for (a, &p) in self.avg.iter_mut().zip(power) {
            *a += self.alpha * (f64::from(p) - *a);
        }
        for pair in &mut self.pairs {
            let s = |b: &[usize]| b.iter().map(|&k| power[k]).sum::<f32>();
            if pair.series.len() == SERIES_ROWS {
                pair.series.pop_front();
            }
            pair.series.push_back((s(&pair.bins[0]), s(&pair.bins[1])));
        }
        let warm = (1.5 / self.row_s) as u64;
        if self.rows <= warm || !self.rows.is_multiple_of(self.update_rows) {
            return;
        }
        let now = (start_frame as f64 + self.n as f64 / 2.0) / self.fs;
        self.update(now, power);
    }

    /// The RTTY signals confirmed now.
    pub fn finds(&self) -> Vec<RttyFind> {
        self.pairs
            .iter()
            .filter_map(|p| {
                p.confirmed.map(|t| RttyFind {
                    id: p.id,
                    center_bb_hz: ((p.lo + p.hi) as f64 / 2.0 - (self.n / 2) as f64) * self.bin_hz,
                    shift_hz: p.shift_hz,
                    snr_db: p.snr_db,
                    corr: p.corr,
                    t_first_s: t,
                })
            })
            .collect()
    }

    fn compute_floor(&mut self) {
        let mut k = self.lo;
        while k < self.hi {
            let end = (k + FLOOR_BLOCK).min(self.hi);
            self.scratch.clear();
            self.scratch.extend_from_slice(&self.avg[k..end]);
            let idx = (self.scratch.len() - 1) / 2;
            let v = *self.scratch.select_nth_unstable_by(idx, f64::total_cmp).1;
            self.floor[k..end].fill(v);
            k = end;
        }
    }

    fn is_tone(&self, k: usize, ratio: f64) -> bool {
        let v = self.avg[k];
        if v <= self.floor[k] * ratio || v <= 0.0 {
            return false;
        }
        (k - PEAK_HALF_BINS..=k + PEAK_HALF_BINS).all(|j| {
            if j < k {
                v > self.avg[j]
            } else {
                v >= self.avg[j]
            }
        })
    }

    fn update(&mut self, now: f64, power: &[f32]) {
        let _ = power;
        self.compute_floor();
        let ratio = 10f64.powf(TONE_MIN_DB / 10.0);
        let balance = 10f64.powf(TONE_BALANCE_DB / 10.0);
        // the tones: local maxima of the average well above the floor
        let mut tones: Vec<usize> = (self.lo + PEAK_HALF_BINS..self.hi - PEAK_HALF_BINS)
            .filter(|&k| self.is_tone(k, ratio))
            .collect();
        tones.dedup_by(|b, a| *b - *a <= PEAK_HALF_BINS); // a flat top is one tone
        let mut seen: Vec<usize> = Vec::new();
        for (i, &p) in tones.iter().enumerate() {
            for &(shift_hz, sb) in &self.shifts_bins {
                for &q in tones[i + 1..]
                    .iter()
                    .take_while(|&&q| q <= p + sb + SHIFT_TOL_BINS)
                {
                    if q + SHIFT_TOL_BINS < p + sb {
                        continue;
                    }
                    let (a, b) = (self.avg[p], self.avg[q]);
                    if a > b * balance || b > a * balance {
                        continue;
                    }
                    let snr = 10.0 * (a.min(b) / self.floor[p].max(1e-30)).log10();
                    let centre = (p + q) / 2;
                    match self.pairs.iter().position(|x| {
                        (x.lo + x.hi) / 2 + 3 >= centre && (x.lo + x.hi) / 2 <= centre + 3
                    }) {
                        Some(j) => {
                            let x = &mut self.pairs[j];
                            x.last_seen = now;
                            x.snr_db = snr;
                            seen.push(j);
                        }
                        None if self.pairs.len() < MAX_PAIRS => {
                            let id = self.next_id;
                            self.next_id += 1;
                            let gate = 10f64.powf(SUM_MIN_DB / 10.0);
                            // each bin belongs to the nearer tone
                            let mid = (p + q) / 2;
                            let bins_of = |k: usize| -> Vec<usize> {
                                (k - SUM_HALF_BINS..=k + SUM_HALF_BINS)
                                    .filter(|&j| (j <= mid) == (k <= mid))
                                    .filter(|&j| j == k || self.avg[j] > self.floor[j] * gate)
                                    .collect()
                            };
                            let bins = [bins_of(p), bins_of(q)];
                            self.pairs.push(Pair {
                                id,
                                lo: p,
                                hi: q,
                                bins,
                                shift_hz,
                                snr_db: snr,
                                series: VecDeque::new(),
                                checks: VecDeque::new(),
                                last_seen: now,
                                corr: 0.0,
                                confirmed: None,
                            });
                        }
                        None => {}
                    }
                }
            }
        }
        for pair in &mut self.pairs {
            if pair.series.len() >= MIN_ROWS {
                pair.corr = correlation(&pair.series);
                if pair.checks.len() == CHECKS {
                    pair.checks.pop_front();
                }
                pair.checks.push_back(pair.corr < CORR_MAX);
                let good = pair.checks.iter().filter(|&&c| c).count();
                if pair.confirmed.is_none() && good >= CONFIRM_CHECKS {
                    pair.confirmed = Some(now);
                }
                if pair.confirmed.is_some() && pair.checks.len() == CHECKS && good == 0 {
                    pair.confirmed = None;
                }
            }
        }
        self.pairs.retain(|p| now - p.last_seen <= DROP_AFTER_S);
    }
}

/// Pearson correlation of the two columns of a series (0 when one of them does not vary).
fn correlation(s: &VecDeque<(f32, f32)>) -> f64 {
    let n = s.len() as f64;
    let (ma, mb) = s.iter().fold((0.0, 0.0), |(a, b), &(x, y)| {
        (a + f64::from(x), b + f64::from(y))
    });
    let (ma, mb) = (ma / n, mb / n);
    let (mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0);
    for &(x, y) in s {
        let (da, db) = (f64::from(x) - ma, f64::from(y) - mb);
        saa += da * da;
        sbb += db * db;
        sab += da * db;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        0.0
    } else {
        sab / (saa * sbb).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_correlation_is_minus_one_for_complementary_series_and_zero_for_a_constant() {
        let anti: VecDeque<(f32, f32)> = (0..50)
            .map(|i| {
                (
                    if i % 3 == 0 { 1.0 } else { 0.0 },
                    if i % 3 == 0 { 0.0 } else { 1.0 },
                )
            })
            .collect();
        assert!((correlation(&anti) + 1.0).abs() < 1e-9);
        let flat: VecDeque<(f32, f32)> = (0..50).map(|_| (1.0, 2.0)).collect();
        assert!(correlation(&flat).abs() < 1e-12);
    }

    #[test]
    fn two_tones_that_take_turns_are_found_at_their_middle_and_two_keyed_independently_are_not() {
        let (n, hop) = (4096usize, 1024usize);
        let fs = 96_000.0;
        let bin = fs / n as f64;
        let (k0, k1) = (n / 2 + 100, n / 2 + 100 + (170.0 / bin).round() as usize);
        let rows = |alternate: bool| {
            let mut sc = RttyScout::new(fs, n, hop, 0.48 * fs, &[170.0]);
            let mut rng = cw_core::rng::Rng::from_seed(4);
            for r in 0..600u64 {
                let mut row = vec![1e-6f32; n];
                let a = rng.bool(0.5);
                let b = if alternate { !a } else { rng.bool(0.5) };
                row[k0] = if a { 1e-3 } else { 2e-4 };
                row[k1] = if b { 1e-3 } else { 2e-4 };
                sc.push_row(r * hop as u64, &row);
            }
            sc.finds()
        };
        let f = rows(true);
        assert_eq!(f.len(), 1, "{f:?}");
        let mid = ((k0 + k1) as f64 / 2.0 - (n / 2) as f64) * bin;
        assert!(
            (f[0].center_bb_hz - mid).abs() <= 2.0 * bin && (f[0].shift_hz - 170.0).abs() < 1e-9
        );
        assert!(f[0].corr < CORR_MAX);
        assert!(rows(false).is_empty());
    }

    #[test]
    fn a_scout_on_empty_rows_finds_nothing_and_a_pair_of_steady_tones_is_not_rtty() {
        let (n, hop) = (4096usize, 1024usize);
        let fs = 96_000.0;
        let mut sc = RttyScout::new(fs, n, hop, 0.48 * fs, &[170.0]);
        let bin = fs / n as f64;
        let k0 = n / 2 + 100;
        let k1 = k0 + (170.0 / bin).round() as usize;
        for r in 0..400u64 {
            let mut row = vec![1e-6f32; n];
            for k in [k0, k1] {
                row[k] = 1e-3; // both on all the time: not a keyed pair
            }
            sc.push_row(r * hop as u64, &row);
        }
        assert!(sc.finds().is_empty());
    }
}
