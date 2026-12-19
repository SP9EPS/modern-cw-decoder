//! Wideband signal detector (T20.6): the algorithm of `cw_dsp::detector` (average of the
//! spectrum, lower median of the neighbourhood as the floor, threshold, peak, parabolic
//! interpolation, track confirmation) with every constant rescaled to the row interval `T` and
//! the bin width `B` of [`crate::spectrum::WideSpectrum`], and a limit of 800 tracks. New code:
//! `cw-dsp` is not touched.

use serde::{Deserialize, Serialize};

/// Seconds of simple averaging at the start (the product: 66 rows of 32 ms).
pub const SIMPLE_AVG_S: f64 = 2.112;
/// Seconds before the first result (96 rows of 32 ms).
pub const WARMUP_S: f64 = 3.072;
/// Seconds between track updates (4 rows of 32 ms).
pub const UPDATE_S: f64 = 0.128;
/// Exponential averaging constant for a row interval of 32 ms.
pub const EXP_ALPHA_32MS: f64 = 0.015;
/// The exponential constant is at most this.
pub const EXP_ALPHA_MAX: f64 = 0.05;
/// Half-width of the floor window, Hz.
pub const FLOOR_HALF_HZ: f64 = 250.0;
/// The floor is computed for every this many bins and held for the next ones.
pub const FLOOR_STRIDE: usize = 8;
/// Threshold over the floor, dB (the product's 4.5).
pub const THRESHOLD_DB: f64 = 4.5;
/// Half-width of the local-maximum test, Hz (3 bins of 7.8 Hz in the product).
pub const PEAK_HALF_HZ: f64 = 23.4;
/// Minimum distance between candidates, Hz.
pub const MIN_SEPARATION_HZ: f64 = 25.0;
/// Maximum distance between a candidate and its track, Hz.
pub const MATCH_HZ: f64 = 20.0;
/// Hits that confirm a track.
pub const CONFIRM_HITS: u32 = 3;
/// Updates within which the hits must come.
pub const CONFIRM_WINDOW: u32 = 8;
/// A track without a hit for this long is closed, seconds.
pub const DROP_AFTER_S: f64 = 15.0;
/// A candidate counts only when some row since the previous update had at least this many dB over
/// the floor within `INSTANT_HALF_BINS` bins of it. The exponential average alone keeps a strong
/// signal "present" for about ten seconds after it stops; this gate ends the track when the
/// signal ends (a deviation from `cw_dsp::detector`, which has no such gate).
pub const INSTANT_GATE_DB: f64 = 12.0;
/// Half-width, in bins, of the neighbourhood of the instantaneous gate.
pub const INSTANT_HALF_BINS: usize = 2;
/// At most this many confirmed tracks are alive; the strongest stay.
pub const MAX_TRACKS: usize = 800;

/// What is known of a confirmed track that is still alive (T44.6, mode "Band").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveInfo {
    /// Identifier, as in [`WideTrack::id`].
    pub id: u32,
    /// Time of the first hit, seconds.
    pub t_first: f64,
    /// Time of the last hit so far, seconds.
    pub t_last: f64,
    /// Baseband frequency of the last hit, Hz.
    pub freq_hz: f64,
    /// Mean peak-to-floor ratio so far, dB.
    pub snr_db_mean: f64,
    /// Number of hits so far.
    pub hits: u32,
}

/// A finished track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WideTrack {
    /// Increasing identifier (in order of first appearance).
    pub id: u32,
    /// Time of the first hit (before confirmation), seconds from the first frame.
    pub t_first: f64,
    /// Time of the last hit, seconds.
    pub t_last: f64,
    /// Median baseband frequency of the hits, Hz.
    pub bb_hz: f64,
    /// Lowest baseband frequency of a hit, Hz.
    pub bb_min_hz: f64,
    /// Highest baseband frequency of a hit, Hz.
    pub bb_max_hz: f64,
    /// Largest peak-to-floor ratio, dB.
    pub snr_db_max: f64,
    /// Mean peak-to-floor ratio, dB.
    pub snr_db_mean: f64,
    /// Number of hits.
    pub hits: u32,
}

struct Live {
    id: u32,
    freq: f64,
    snr: f64,
    confirmed: bool,
    hits: u32,
    age: u32,
    t_first: f64,
    t_last: f64,
    freqs: Vec<f32>,
    snr_max: f64,
    snr_sum: f64,
}

struct Cand {
    freq: f64,
    snr_db: f64,
}

/// Detector over the stream of rows of a `WideSpectrum`.
pub struct WideDetector {
    n: usize,
    fs: f64,
    bin_hz: f64,
    lo: usize,
    hi: usize,
    row_s: f64,
    simple_rows: u64,
    warmup_rows: u64,
    update_rows: u64,
    alpha: f64,
    floor_half: usize,
    peak_half: usize,
    avg: Vec<f64>,
    recent_max: Vec<f32>,
    scratch: Vec<f64>,
    /// Marks of the local maxima of the average ([`WideDetector::mark_peaks`]).
    peak: Vec<u8>,
    rows: u64,
    live: Vec<Live>,
    closed: Vec<WideTrack>,
    next_id: u32,
}

fn median_f32(v: &mut [f32]) -> f64 {
    let mid = v.len() / 2;
    let (_, m, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    f64::from(*m)
}

impl WideDetector {
    /// New detector for rows of `n` bins covering `fs` Hz (ordered from `-fs/2`), `hop` frames
    /// apart, searching only `|f| <= usable_hz`.
    pub fn new(fs: f64, n: usize, hop: usize, usable_hz: f64) -> Self {
        let bin_hz = fs / n as f64;
        let row_s = hop as f64 / fs;
        let c = n / 2;
        let half = (usable_hz / bin_hz).floor() as usize;
        WideDetector {
            n,
            fs,
            bin_hz,
            lo: (c.saturating_sub(half)).max(2),
            hi: (c + half + 1).min(n - 2),
            row_s,
            simple_rows: (SIMPLE_AVG_S / row_s).round().max(1.0) as u64,
            warmup_rows: (WARMUP_S / row_s).round().max(1.0) as u64,
            update_rows: (UPDATE_S / row_s).round().max(1.0) as u64,
            alpha: (EXP_ALPHA_32MS * row_s / 0.032).min(EXP_ALPHA_MAX),
            floor_half: (FLOOR_HALF_HZ / bin_hz).round().max(1.0) as usize,
            peak_half: ((PEAK_HALF_HZ / bin_hz).round() as usize).max(2),
            avg: vec![0.0; n],
            recent_max: vec![0.0; n],
            scratch: Vec::new(),
            peak: Vec::new(),
            rows: 0,
            live: Vec::new(),
            closed: Vec::new(),
            next_id: 1,
        }
    }

    /// Tracks that were closed since the last call (in order of closing).
    pub fn take_closed(&mut self) -> Vec<WideTrack> {
        std::mem::take(&mut self.closed)
    }

    /// The confirmed tracks alive now, in order of appearance, appended to `out` (cleared first).
    pub fn live_tracks_into(&self, out: &mut Vec<LiveInfo>) {
        out.clear();
        out.extend(
            self.live
                .iter()
                .filter(|t| t.confirmed && t.hits > 0)
                .map(|t| LiveInfo {
                    id: t.id,
                    t_first: t.t_first,
                    t_last: t.t_last,
                    freq_hz: t.freqs.last().map_or(t.freq, |&f| f64::from(f)),
                    snr_db_mean: t.snr_sum / f64::from(t.hits),
                    hits: t.hits,
                }),
        );
    }

    /// The median baseband frequency of the hits so far of the live track `id` (as [`WideTrack::bb_hz`] will be).
    pub fn live_median_hz(&self, id: u32) -> Option<f64> {
        let t = self.live.iter().find(|t| t.id == id && t.confirmed)?;
        let mut v = t.freqs.clone();
        (!v.is_empty()).then(|| median_f32(&mut v))
    }

    /// Number of confirmed tracks alive now.
    pub fn live_confirmed(&self) -> usize {
        self.live.iter().filter(|t| t.confirmed).count()
    }

    /// Feeds one row; `start_frame` is the first frame of its window (row time = its centre).
    pub fn push_row(&mut self, start_frame: u64, power: &[f32]) {
        self.rows += 1;
        let r = self.rows;
        for (m, &p) in self.recent_max.iter_mut().zip(power) {
            // written as a choice of the value (not as a store under a condition) so that the loop vectorises
            *m = if p > *m { p } else { *m };
        }
        if r <= self.simple_rows {
            let rf = r as f64;
            for (a, &p) in self.avg.iter_mut().zip(power) {
                *a += (f64::from(p) - *a) / rf;
            }
        } else {
            let alpha = self.alpha;
            for (a, &p) in self.avg.iter_mut().zip(power) {
                *a += alpha * (f64::from(p) - *a);
            }
        }
        if r <= self.warmup_rows || !r.is_multiple_of(self.update_rows) {
            return;
        }
        let now = (start_frame as f64 + self.n as f64 / 2.0) / self.fs;
        self.update(now);
    }

    /// The floor of bin `k` (the lower median of the average within [`FLOOR_HALF_HZ`] of the first bin of its block of
    /// [`FLOOR_STRIDE`] bins), computed when a candidate needs it.
    fn floor_of(&mut self, k: usize) -> f64 {
        let kb = self.lo + (k - self.lo) / FLOOR_STRIDE * FLOOR_STRIDE;
        let (a, b) = (
            kb.saturating_sub(self.floor_half).max(1),
            (kb + self.floor_half).min(self.n - 2),
        );
        self.scratch.clear();
        self.scratch.extend_from_slice(&self.avg[a..=b]);
        let idx = (self.scratch.len() - 1) / 2; // lower median
        *self.scratch.select_nth_unstable_by(idx, f64::total_cmp).1
    }

    /// Whether `v` is over the floor of bin `k` by `ratio`, that is `floor * ratio < v`, without computing the floor: the
    /// floor is the `idx`-th smallest of the window, and `e * ratio` does not decrease with `e`, so the product is below `v`
    /// exactly when at least `idx + 1` elements have a product below `v`.
    fn over_floor(&self, k: usize, v: f64, ratio: f64) -> bool {
        let kb = self.lo + (k - self.lo) / FLOOR_STRIDE * FLOOR_STRIDE;
        let (a, b) = (
            kb.saturating_sub(self.floor_half).max(1),
            (kb + self.floor_half).min(self.n - 2),
        );
        let need = (b - a) / 2 + 1;
        self.avg[a..=b].iter().filter(|&&e| e * ratio < v).count() >= need
    }

    /// Whether the average `v` of bin `k` is a local maximum: above every bin up to `peak_half` below it and not below
    /// any bin up to `peak_half` above it (bins 1 to `n - 2` only).
    fn is_peak(&self, k: usize, v: f64) -> bool {
        let (a, b) = (
            k.saturating_sub(self.peak_half).max(1),
            (k + self.peak_half).min(self.n - 2),
        );
        (a..=b).all(|j| {
            if j < k {
                v > self.avg[j]
            } else {
                v >= self.avg[j]
            }
        })
    }

    /// The test of [`WideDetector::is_peak`] (and `v > 0`) for all the searched bins whose neighbourhood is whole, at
    /// once: `peak[k - i0]` is 1 when bin `k` of the returned range `i0..i1` passes, else 0. The same comparisons as
    /// bin by bin, made one distance at a time over the whole range: no jump depends on the data (on noise the place of
    /// the first failing comparison cannot be predicted) and the loops vectorise.
    fn mark_peaks(&mut self) -> (usize, usize) {
        let ph = self.peak_half;
        let i0 = self.lo.max(ph + 1);
        let i1 = self.hi.min((self.n - 1).saturating_sub(ph)).max(i0);
        let c = &self.avg[i0..i1];
        self.peak.clear();
        self.peak.extend(c.iter().map(|&v| u8::from(v > 0.0)));
        for d in 1..=ph {
            let (below, above) = (&self.avg[i0 - d..i1 - d], &self.avg[i0 + d..i1 + d]);
            for (((m, &v), &a), &b) in self.peak.iter_mut().zip(c).zip(below).zip(above) {
                *m &= u8::from(v > a) & u8::from(v >= b);
            }
        }
        (i0, i1)
    }

    fn candidates(&mut self) -> Vec<Cand> {
        let ratio = 10f64.powf(THRESHOLD_DB / 10.0);
        let gate = 10f64.powf(INSTANT_GATE_DB / 10.0);
        let mut cands = Vec::new();
        let (i0, i1) = self.mark_peaks();
        for k in self.lo..self.hi {
            let v = self.avg[k];
            if v <= 0.0 {
                continue;
            }
            let is_peak = if (i0..i1).contains(&k) {
                self.peak[k - i0] != 0
            } else {
                self.is_peak(k, v)
            };
            if !is_peak || !self.over_floor(k, v, ratio) {
                continue;
            }
            let floor = self.floor_of(k);
            let (ga, gb) = (
                k.saturating_sub(INSTANT_HALF_BINS),
                (k + INSTANT_HALF_BINS).min(self.n - 1),
            );
            let inst = self.recent_max[ga..=gb]
                .iter()
                .fold(0.0f32, |a, &x| a.max(x));
            if f64::from(inst) <= floor * gate {
                continue;
            }
            let (l, m, r) = (
                self.avg[k - 1].max(1e-30).ln(),
                v.ln(),
                self.avg[k + 1].max(1e-30).ln(),
            );
            let den = l - 2.0 * m + r;
            let delta = if den == 0.0 {
                0.0
            } else {
                (0.5 * (l - r) / den).clamp(-0.5, 0.5)
            };
            cands.push(Cand {
                freq: (k as f64 + delta - (self.n / 2) as f64) * self.bin_hz,
                snr_db: 10.0 * (v / floor).log10(),
            });
        }
        cands.sort_by(|x, y| {
            y.snr_db
                .total_cmp(&x.snr_db)
                .then(x.freq.total_cmp(&y.freq))
        });
        let mut accepted: Vec<Cand> = Vec::new();
        for c in cands {
            if accepted
                .iter()
                .all(|a| (a.freq - c.freq).abs() >= MIN_SEPARATION_HZ)
            {
                accepted.push(c);
            }
        }
        accepted
    }

    fn close(&mut self, mut t: Live) {
        if !t.confirmed || t.freqs.is_empty() {
            return;
        }
        let (mn, mx) = t
            .freqs
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |a, &f| {
                (a.0.min(f), a.1.max(f))
            });
        let med = median_f32(&mut t.freqs);
        self.closed.push(WideTrack {
            id: t.id,
            t_first: t.t_first,
            t_last: t.t_last,
            bb_hz: med,
            bb_min_hz: f64::from(mn),
            bb_max_hz: f64::from(mx),
            snr_db_max: t.snr_max,
            snr_db_mean: t.snr_sum / f64::from(t.hits),
            hits: t.hits,
        });
    }

    fn update(&mut self, now: f64) {
        let cands = self.candidates();
        self.recent_max.iter_mut().for_each(|m| *m = 0.0);
        for t in &mut self.live {
            if !t.confirmed {
                t.age += 1;
            }
        }
        let mut matched = vec![false; self.live.len()];
        let mut fresh = Vec::new();
        for c in &cands {
            let best = self
                .live
                .iter()
                .enumerate()
                .filter(|(i, t)| !matched[*i] && (t.freq - c.freq).abs() <= MATCH_HZ)
                .min_by(|a, b| {
                    (a.1.freq - c.freq)
                        .abs()
                        .total_cmp(&(b.1.freq - c.freq).abs())
                })
                .map(|(i, _)| i);
            match best {
                Some(i) => {
                    matched[i] = true;
                    let t = &mut self.live[i];
                    t.freq += 0.3 * (c.freq - t.freq);
                    t.snr = c.snr_db;
                    t.t_last = now;
                    t.hits += 1;
                    t.freqs.push(c.freq as f32);
                    t.snr_max = t.snr_max.max(c.snr_db);
                    t.snr_sum += c.snr_db;
                }
                None if self.next_id == u32::MAX => {}
                None => {
                    fresh.push(Live {
                        id: self.next_id,
                        freq: c.freq,
                        snr: c.snr_db,
                        confirmed: false,
                        hits: 1,
                        age: 0,
                        t_first: now,
                        t_last: now,
                        freqs: vec![c.freq as f32],
                        snr_max: c.snr_db,
                        snr_sum: c.snr_db,
                    });
                    self.next_id += 1;
                }
            }
        }
        self.live.extend(fresh);
        for t in &mut self.live {
            if !t.confirmed && t.hits >= CONFIRM_HITS {
                t.confirmed = true;
            }
        }
        // Close what has been silent for too long; forget candidates that did not confirm.
        let mut kept = Vec::with_capacity(self.live.len());
        for t in std::mem::take(&mut self.live) {
            let alive = if t.confirmed {
                now - t.t_last <= DROP_AFTER_S
            } else {
                t.age < CONFIRM_WINDOW
            };
            if alive {
                kept.push(t);
            } else {
                self.close(t);
            }
        }
        self.live = kept;
        // At most MAX_TRACKS confirmed tracks: the strongest stay.
        let n_conf = self.live.iter().filter(|t| t.confirmed).count();
        if n_conf > MAX_TRACKS {
            let mut snrs: Vec<(usize, f64)> = self
                .live
                .iter()
                .enumerate()
                .filter(|(_, t)| t.confirmed)
                .map(|(i, t)| (i, t.snr))
                .collect();
            snrs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let drop: Vec<usize> = snrs[MAX_TRACKS..].iter().map(|x| x.0).collect();
            let mut kept = Vec::new();
            for (i, t) in std::mem::take(&mut self.live).into_iter().enumerate() {
                if drop.contains(&i) {
                    self.close(t);
                } else {
                    kept.push(t);
                }
            }
            self.live = kept;
        }
    }

    /// Closes all confirmed tracks (end of the file) and returns every track not yet taken,
    /// sorted by `(t_first, bb_hz, id)`.
    pub fn finish(&mut self) -> Vec<WideTrack> {
        for t in std::mem::take(&mut self.live) {
            self.close(t);
        }
        let mut v = std::mem::take(&mut self.closed);
        v.sort_by(|a, b| {
            a.t_first
                .total_cmp(&b.t_first)
                .then(a.bb_hz.total_cmp(&b.bb_hz))
                .then(a.id.cmp(&b.id))
        });
        v
    }

    /// Row interval, seconds.
    pub fn row_s(&self) -> f64 {
        self.row_s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    /// T44.24: the marks of the local maxima made for the whole range at once are the bin-by-bin test, also with equal
    /// neighbours, zeros, values that are not numbers, and a searched band that reaches the ends of the spectrum.
    #[test]
    fn the_peak_marks_equal_the_test_bin_by_bin() {
        let mut rng = Rng::from_seed(4424);
        for (n, fs, usable) in [
            (64usize, 500.0, 250.0),
            (256, 2000.0, 1000.0),
            (1024, 8000.0, 3000.0),
            (1024, 8000.0, 4000.0),
        ] {
            let mut det = WideDetector::new(fs, n, n / 4, usable);
            for round in 0..20 {
                for a in det.avg.iter_mut() {
                    // few distinct values, so that equal neighbours are common
                    *a = match rng.int_range(0, 12) {
                        0 => 0.0,
                        1 if round % 5 == 4 => f64::NAN,
                        2 if round % 5 == 3 => f64::INFINITY,
                        3 => -1.0,
                        k => k as f64 * 0.25,
                    };
                }
                let (i0, i1) = det.mark_peaks();
                assert!(i0 <= i1 && i1 <= det.hi.max(i0));
                assert_eq!(det.peak.len(), i1 - i0);
                let mut peaks = 0;
                for k in i0..i1 {
                    let v = det.avg[k];
                    let want = v > 0.0 && det.is_peak(k, v);
                    assert_eq!(det.peak[k - i0] != 0, want, "n {n} round {round} bin {k}");
                    peaks += usize::from(want);
                }
                assert!(round % 5 >= 3 || peaks > 0, "n {n} round {round}: no peak");
            }
        }
    }
}
