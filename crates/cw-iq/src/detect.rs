//! Wideband signal detector (T20.6): the algorithm of `cw_dsp::detector` (average of the
//! spectrum, lower median of the neighbourhood as the floor, threshold, peak, parabolic
//! interpolation, track confirmation) with every constant rescaled to the row interval `T` and
//! the bin width `B` of [`crate::spectrum::WideSpectrum`], and a limit of 800 tracks. New code:
//! `cw-dsp` is not touched.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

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
/// The part of the distance to its new hit that the frequency of a track moves by.
const FOLLOW: f64 = 0.3;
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
///
/// 11 dB since T70.6: at 12 dB weak callers of -14 to -10 dB had no track.
pub const INSTANT_GATE_DB: f64 = 11.0;
/// Half-width, in bins, of the neighbourhood of the instantaneous gate.
pub const INSTANT_HALF_BINS: usize = 2;
/// The present tone of a track is the median of its hits in this many seconds up to the last one (T70.6), and of at least its last
/// [`TONE_HITS`].
pub const TONE_S: f64 = 10.0;
/// See [`TONE_S`]: a station that calls seldom does not move with the few hits of a caller beside it.
pub const TONE_HITS: usize = 8;
/// A station has moved when the present tone is farther than this from the tone it was followed at, Hz (T70.6). Less would not do: hits
/// up to [`MATCH_HZ`] beside a track are taken for its own, so callers beside a station that stands still draw the median some 20 to
/// 30 Hz away and back (simulated contest sessions; in 3 of 3865 tracks even farther, for which see [`WideTrack::moves`]). A decoder reads what is this far off all the same, and so does the second opinion.
pub const TONE_MOVE_HZ: f64 = 32.0;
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
    /// The tone over time of a station that moved ([`TONE_MOVE_HZ`]): `[seconds, Hz]`, the first at `t_first`, each valid up to the next.
    /// Empty for one that stood still, never farther than that from `bb_hz`: its tone is `bb_hz`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<[f64; 2]>,
}

/// Whether a station followed at `tone` that is heard at `present` (Hz) has moved.
pub(crate) fn has_moved(tone: f64, present: f64) -> bool {
    (tone - present).abs() > TONE_MOVE_HZ
}

/// The present tone of a track, and where it has been.
#[derive(Default)]
struct Tone {
    /// The hits of the last [`TONE_S`], at least [`TONE_HITS`] when there are as many: time and frequency.
    recent: VecDeque<(f64, f32)>,
    /// Their upper median.
    present: f64,
    /// The tone the track is at in its file, known after the first [`TONE_S`].
    at: Option<f64>,
    /// [`WideTrack::moves`].
    moves: Vec<[f64; 2]>,
}

impl Tone {
    /// Takes a hit of a track that began at `t_first`; `keep`: the moves are remembered.
    fn hit(&mut self, t_first: f64, now: f64, hz: f32, keep: bool, scratch: &mut Vec<f32>) {
        self.recent.push_back((now, hz));
        while self.recent.len() > TONE_HITS
            && self.recent.front().is_some_and(|h| now - h.0 > TONE_S)
        {
            self.recent.pop_front();
        }
        scratch.clear();
        scratch.extend(self.recent.iter().map(|h| h.1));
        let half = scratch.len() / 2;
        self.present = f64::from(*scratch.select_nth_unstable_by(half, f32::total_cmp).1);
        if !keep || now - t_first < TONE_S || self.recent.len() < TONE_HITS {
            return;
        }
        let at = *self.at.get_or_insert(self.present);
        if has_moved(at, self.present) {
            if self.moves.is_empty() {
                self.moves.push([t_first, at]);
            }
            self.moves.push([now, self.present]);
            self.at = Some(self.present);
        }
    }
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
    /// Frequencies of the hits in ascending order (`f32::total_cmp`; at least one): the median is at hand at any time, whatever
    /// the age of the track (a station that calls for an hour has 28 000 hits). With [`WideDetector::limit_hits_kept`] an evenly
    /// spaced part of them, always with the lowest and the highest.
    freqs: Vec<f32>,
    /// Every this many hits one goes into `freqs` (1 until the limit is reached), and how many to leave out before the next.
    every: u32,
    leave_out: u32,
    /// Frequency of the last hit.
    last: f32,
    snr_max: f64,
    snr_sum: f64,
    tone: Tone,
}

impl Live {
    fn info(&self) -> LiveInfo {
        LiveInfo {
            id: self.id,
            t_first: self.t_first,
            t_last: self.t_last,
            freq_hz: f64::from(self.last),
            snr_db_mean: self.snr_sum / f64::from(self.hits),
            hits: self.hits,
        }
    }

    /// The upper median of the hits.
    fn median(&self) -> f64 {
        self.freqs
            .get(self.freqs.len() / 2)
            .map_or(self.freq, |&f| f64::from(f))
    }

    /// Takes the frequency of a hit. At `limit` frequencies every other one is dropped and from then on half as many hits are
    /// taken, so the memory and the work per hit stay bounded for a signal that never ends.
    fn take_freq(&mut self, x: f32, limit: usize) {
        let inside = self
            .freqs
            .first()
            .zip(self.freqs.last())
            .is_some_and(|(lo, hi)| *lo <= x && x <= *hi);
        if self.leave_out > 0 && inside {
            self.leave_out -= 1;
            return;
        }
        self.leave_out = self.every - 1;
        insert_sorted(&mut self.freqs, x);
        if self.freqs.len() >= limit {
            let last = self.freqs.len() - 1;
            let mut i = 0;
            self.freqs.retain(|_| {
                i += 1;
                (i - 1) % 2 == 0 || i - 1 == last
            });
            self.every = self.every.saturating_mul(2);
            self.leave_out = self.every - 1;
        }
    }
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
    rows: u64,
    live: Vec<Live>,
    closed: Vec<WideTrack>,
    next_id: u32,
    /// Most frequencies kept per track.
    hits_kept: usize,
    /// The instantaneous gate, dB ([`INSTANT_GATE_DB`]).
    gate_db: f64,
}

/// The smallest of `v`; what is not a number does not count, infinity when nothing does.
fn smallest(v: &[f64]) -> f64 {
    // a choice of the value and several minima side by side, so that the loop vectorises
    let min = |m: f64, &x: &f64| if x < m { x } else { m };
    let mut m = [f64::INFINITY; 8];
    let (whole, rest) = v.as_chunks::<8>();
    for c in whole {
        for (m, x) in m.iter_mut().zip(c) {
            *m = min(*m, x);
        }
    }
    m.iter().chain(rest).fold(f64::INFINITY, min)
}

/// Puts `x` in its place in the ascending `v`.
fn insert_sorted(v: &mut Vec<f32>, x: f32) {
    let at = v.partition_point(|y| y.total_cmp(&x).is_le());
    v.insert(at, x);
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
            rows: 0,
            live: Vec::new(),
            closed: Vec::new(),
            next_id: 1,
            hits_kept: usize::MAX,
            gate_db: INSTANT_GATE_DB,
        }
    }

    /// Keeps at most `n` (at least 16) frequencies per track, for a receiver that works for weeks: the median of a track with
    /// more hits than that comes from an evenly spaced part of them, and [`WideTrack::moves`] stays empty. Without this call all are kept
    /// and the median is exact.
    pub fn limit_hits_kept(&mut self, n: usize) {
        self.hits_kept = n.max(16);
    }

    /// Sets the instantaneous gate, dB ([`INSTANT_GATE_DB`] without a call), before the first row.
    pub fn set_instant_gate_db(&mut self, db: f64) {
        self.gate_db = db;
    }

    /// Tracks that were closed since the last call (in order of closing).
    pub fn take_closed(&mut self) -> Vec<WideTrack> {
        std::mem::take(&mut self.closed)
    }

    /// The confirmed tracks alive now, in order of appearance, appended to `out` (cleared first).
    pub fn live_tracks_into(&self, out: &mut Vec<LiveInfo>) {
        out.clear();
        out.extend(self.live().map(|(info, _, _)| info));
    }

    /// The tracks of [`WideDetector::live_tracks_into`], each with its [`WideDetector::live_median_hz`] and its present tone: the median
    /// of the hits of the last [`TONE_S`].
    pub(crate) fn live(&self) -> impl Iterator<Item = (LiveInfo, f64, f64)> + '_ {
        self.live
            .iter()
            .filter(|t| t.confirmed && t.hits > 0)
            .map(|t| (t.info(), t.median(), t.tone.present))
    }

    /// For every track alive, confirmed or not: the time of its first hit and the number of the row still to come (the next one
    /// is 1) at which its median frequency can be in `own` at the earliest. The frequency of a track moves by at most
    /// [`FOLLOW`] · [`MATCH_HZ`] per update and a hit is at most [`MATCH_HZ`] away from it; the median is one of the hits.
    pub(crate) fn first_hits(
        &self,
        own: Option<(f64, f64)>,
    ) -> impl Iterator<Item = (f64, u64)> + '_ {
        self.live.iter().map(move |t| {
            let (min, max) = (
                t.freqs.first().map_or(t.freq, |&f| f64::from(f)),
                t.freqs.last().map_or(t.freq, |&f| f64::from(f)),
            );
            // the distance to the border as long as no hit lies in the interval (a little less, for the rounding of the hits)
            let away = match own {
                Some((lo, _)) if max < lo => lo - t.freq - MATCH_HZ - 1.0,
                Some((_, hi)) if min >= hi => t.freq - hi - MATCH_HZ - 1.0,
                _ => 0.0,
            };
            let updates = (away / (FOLLOW * MATCH_HZ + 0.01)).max(0.0) as u64;
            (t.t_first, 1 + updates * self.update_rows)
        })
    }

    /// The median baseband frequency of the hits so far of the live track `id` (as [`WideTrack::bb_hz`] will be).
    pub fn live_median_hz(&self, id: u32) -> Option<f64> {
        let t = self.live.iter().find(|t| t.id == id && t.confirmed)?;
        Some(t.median())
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

    /// The searched bins that are local maxima of the average and over their floor by `ratio`, in ascending order, put into `out`.
    ///
    /// Few bins are looked at one by one. The floor of a bin is one of the values around it, so it is not below the smallest of
    /// them, and a block of [`FLOOR_STRIDE`] bins (they share one floor) in which nothing is over that by `ratio` is passed over
    /// at once: on noise nearly every block.
    fn peaks_over_floor(&self, ratio: f64, out: &mut Vec<usize>) {
        out.clear();
        let smallest_in = |a: usize, b: usize| smallest(&self.avg[a.min(self.n)..b.min(self.n)]);
        // the floor windows of the blocks that begin in `at .. at + w` lie in `at - w .. at + 2 w`
        let w = self.floor_half.next_multiple_of(FLOOR_STRIDE);
        let mut at = self.lo;
        let mut below = smallest_in(at.saturating_sub(w), at);
        let mut here = smallest_in(at, at + w);
        while at < self.hi {
            let above = smallest_in(at + w, at + 2 * w);
            let bound = below.min(here).min(above) * ratio;
            for kb in (at..self.hi.min(at + w)).step_by(FLOOR_STRIDE) {
                let block = &self.avg[kb..self.hi.min(kb + FLOOR_STRIDE)];
                if !block.iter().fold(false, |any, &v| any | (v > bound)) {
                    continue;
                }
                out.extend((kb..).zip(block).filter_map(|(k, &v)| {
                    let found = v > 0.0 && self.is_peak(k, v) && self.over_floor(k, v, ratio);
                    found.then_some(k)
                }));
            }
            (below, here) = (here, above);
            at += w;
        }
    }

    fn candidates(&mut self) -> Vec<Cand> {
        let ratio = 10f64.powf(THRESHOLD_DB / 10.0);
        let gate = 10f64.powf(self.gate_db / 10.0);
        let mut cands = Vec::new();
        let mut peaks = Vec::new();
        self.peaks_over_floor(ratio, &mut peaks);
        for k in peaks {
            let v = self.avg[k];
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

    fn close(&mut self, t: Live) {
        if !t.confirmed || t.freqs.is_empty() {
            return;
        }
        let (mn, mx) = t
            .freqs
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |a, &f| {
                (a.0.min(f), a.1.max(f))
            });
        let bb_hz = t.median();
        // a caller beside a station that stands still may draw the first or the last tone to one side: the station moved only when it was
        // away from the middle of the whole track
        let mut moves = t.tone.moves;
        if !moves.iter().any(|m| has_moved(bb_hz, m[1])) {
            moves.clear();
        }
        self.closed.push(WideTrack {
            id: t.id,
            t_first: t.t_first,
            t_last: t.t_last,
            bb_hz,
            bb_min_hz: f64::from(mn),
            bb_max_hz: f64::from(mx),
            snr_db_max: t.snr_max,
            snr_db_mean: t.snr_sum / f64::from(t.hits),
            hits: t.hits,
            moves,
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
        let keep = self.hits_kept == usize::MAX;
        let mut scratch = Vec::new();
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
                    t.freq += FOLLOW * (c.freq - t.freq);
                    t.snr = c.snr_db;
                    t.t_last = now;
                    t.hits += 1;
                    t.last = c.freq as f32;
                    t.take_freq(t.last, self.hits_kept);
                    t.tone.hit(t.t_first, now, t.last, keep, &mut scratch);
                    t.snr_max = t.snr_max.max(c.snr_db);
                    t.snr_sum += c.snr_db;
                }
                None if self.next_id == u32::MAX => {}
                None => {
                    let mut tone = Tone::default();
                    tone.hit(now, now, c.freq as f32, keep, &mut scratch);
                    fresh.push(Live {
                        tone,
                        id: self.next_id,
                        freq: c.freq,
                        snr: c.snr_db,
                        confirmed: false,
                        hits: 1,
                        age: 0,
                        t_first: now,
                        t_last: now,
                        freqs: vec![c.freq as f32],
                        every: 1,
                        leave_out: 0,
                        last: c.freq as f32,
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

    /// T70.6: the tone of a track over time, from hits every 0.25 s that end at `end_s` and are at `hz(t)`.
    fn tone_after(end_s: f64, hz: &dyn Fn(f64) -> f64) -> Tone {
        let (mut tone, mut scratch) = (Tone::default(), Vec::new());
        for k in 0..=(end_s * 4.0) as u32 {
            let t = f64::from(k) / 4.0;
            tone.hit(0.0, t, hz(t) as f32, true, &mut scratch);
        }
        tone
    }

    #[test]
    fn the_tone_of_a_track_follows_a_station_that_moves_and_no_other() {
        // it stands still, with a caller 40 Hz beside it in every third hit
        let t = tone_after(300.0, &|t| {
            if ((t * 4.0) as u32).is_multiple_of(3) {
                1040.0
            } else {
                1000.0
            }
        });
        assert!(t.moves.is_empty() && (t.present - 1000.0).abs() < 1e-9);
        // 40 Hz a minute: a step each time it is more than TONE_MOVE_HZ from the last, and the present tone is half of TONE_S behind
        let t = tone_after(300.0, &|t| 1000.0 + t * 40.0 / 60.0);
        assert!((t.present - 1196.7).abs() < 0.5, "{}", t.present);
        assert_eq!(t.moves.len(), 7, "{:?}", t.moves);
        assert_eq!(t.moves[0][0], 0.0);
        for m in t.moves.windows(2) {
            assert!(m[1][0] > m[0][0] && (m[1][1] - m[0][1] - TONE_MOVE_HZ).abs() < 0.5);
        }
        // a jump
        let t = tone_after(60.0, &|t| if t < 30.0 { 1000.0 } else { 1080.0 });
        assert_eq!(t.moves, [[0.0, 1000.0], [35.0, 1080.0]]);
        // a station that has been silent for a minute, and then a few hits of a caller beside it
        let mut t = tone_after(30.0, &|_| 1000.0);
        for k in 0..3 {
            t.hit(
                0.0,
                90.0 + f64::from(k) / 4.0,
                1040.0,
                true,
                &mut Vec::new(),
            );
        }
        assert!(t.moves.is_empty() && (t.present - 1000.0).abs() < 1e-9);
    }

    /// The bins [`WideDetector::peaks_over_floor`] has to find, from the definition: above zero, a local maximum, and the lower
    /// median of the window of its block times `ratio` below it.
    fn peaks_bin_by_bin(det: &mut WideDetector, ratio: f64) -> Vec<usize> {
        (det.lo..det.hi)
            .filter(|&k| {
                let v = det.avg[k];
                v > 0.0 && det.is_peak(k, v) && det.floor_of(k) * ratio < v
            })
            .collect()
    }

    /// T44.24, T44.30: the search that passes over whole blocks finds the bins of the test bin by bin, also with equal neighbours,
    /// zeros, values that are not numbers, and a searched band that reaches the ends of the spectrum. With the ratio 0 every
    /// local maximum counts.
    #[test]
    fn the_search_for_peaks_equals_the_test_bin_by_bin() {
        let mut rng = Rng::from_seed(4424);
        for (n, fs, usable) in [
            (64usize, 500.0, 250.0),
            (256, 2000.0, 1000.0),
            (1024, 8000.0, 3000.0),
            (1024, 8000.0, 4000.0),
            (1024, 6000.0, 2880.0),
            (1024, 6000.0, 3000.0),
        ] {
            let mut det = WideDetector::new(fs, n, n / 4, usable);
            let (mut got, mut over) = (Vec::new(), 0);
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
                for ratio in [0.0, 1.0, 1.3, 2.8] {
                    det.peaks_over_floor(ratio, &mut got);
                    let want = peaks_bin_by_bin(&mut det, ratio);
                    assert_eq!(got, want, "n {n} fs {fs} round {round} ratio {ratio}");
                    if ratio == 0.0 {
                        assert!(round % 5 >= 3 || !got.is_empty(), "round {round}: no peak");
                    } else {
                        over += got.len();
                    }
                }
            }
            assert!(over > 0, "n {n} fs {fs}: no peak over the floor");
        }
    }

    /// The same on what the detector sees: averaged noise that is not level, with lines from below the threshold to far above it.
    #[test]
    fn the_search_for_peaks_equals_the_test_bin_by_bin_on_noise_with_lines() {
        let mut rng = Rng::from_seed(4430);
        let ratio = 10f64.powf(THRESHOLD_DB / 10.0);
        for (fs, usable) in [(48_000.0, 23_040.0), (32_000.0, 15_360.0)] {
            let n = 8192;
            let mut det = WideDetector::new(fs, n, n / 4, usable);
            let mut got = Vec::new();
            for lines in [0usize, 40, 400] {
                for (k, a) in det.avg.iter_mut().enumerate() {
                    let level = 1e-9 * (1.5 + (k as f64 * 0.004).sin());
                    *a = level * (1.0 + 0.17 * rng.normal()).max(0.01);
                }
                for _ in 0..lines {
                    let (k, h) = (rng.int_range(0, n as i64 - 1), rng.range(1.0, 40.0));
                    for d in -3i64..=3 {
                        if let Some(a) = det.avg.get_mut((k + d).max(0) as usize) {
                            *a += 1e-9 * h * 0.3f64.powi(d.abs() as i32);
                        }
                    }
                }
                det.peaks_over_floor(ratio, &mut got);
                assert_eq!(got, peaks_bin_by_bin(&mut det, ratio), "{lines} lines");
                assert!(got.len() >= lines / 4 && got.len() <= 3 * lines + 5);
            }
        }
    }

    /// The same where the shortcut is at its limit: the floor is as low as the lowest value around, the lines are just below, on
    /// and just above the threshold, and the level changes in steps, also right where a block or a group of blocks ends.
    #[test]
    fn the_search_for_peaks_equals_the_test_bin_by_bin_at_the_threshold() {
        let mut rng = Rng::from_seed(4431);
        let ratio = 10f64.powf(THRESHOLD_DB / 10.0);
        // half-widths of the floor window of 32 and 43 bins: a whole number of blocks and not
        for fs in [8000.0, 6000.0] {
            let mut det = WideDetector::new(fs, 1024, 256, 0.48 * fs);
            let (mut got, mut found, mut close) = (Vec::new(), 0, 0);
            for _ in 0..400 {
                let mut k = 0;
                while k < det.n {
                    let len = [8, 16, 31, 32, 33, 48, 64, 100][rng.int_range(0, 7) as usize];
                    // most steps begin where a group of blocks can begin
                    let end = if rng.bool(0.7) {
                        det.lo % 8 + (k + len) / 8 * 8
                    } else {
                        k + len
                    };
                    let end = end.clamp(k + 1, det.n);
                    det.avg[k..end].fill([1.0, 2.0, 4.0][rng.int_range(0, 2) as usize]);
                    k = end;
                }
                for _ in 0..12 {
                    let k = rng.int_range(6, det.n as i64 - 7) as usize;
                    let near = [0.999, 1.0, 1.001, 1.05, 1.4, 3.0][rng.int_range(0, 5) as usize];
                    let level = [1.0, 2.0, 4.0][rng.int_range(0, 2) as usize];
                    det.avg[k] = level * ratio * near;
                }
                det.peaks_over_floor(ratio, &mut got);
                assert_eq!(got, peaks_bin_by_bin(&mut det, ratio));
                found += got.len();
                close += got
                    .iter()
                    .filter(|&&k| det.avg[k] < 1.01 * det.floor_of(k) * ratio)
                    .count();
            }
            assert!(found > 1000 && close > 100, "{found} found, {close} close");
        }
    }

    /// One update of `det` at `now` that hears a single strong line near `freq` Hz; gives the frequency the detector must find.
    fn hear(det: &mut WideDetector, freq: f64, now: f64) -> f64 {
        det.avg.iter_mut().for_each(|a| *a = 1.0);
        det.recent_max.iter_mut().for_each(|m| *m = 1.0);
        let k = (freq / det.bin_hz).round() as i64 + (det.n / 2) as i64;
        det.avg[k as usize] = 100.0;
        det.recent_max[k as usize] = 1000.0;
        det.update(now);
        (k - (det.n / 2) as i64) as f64 * det.bin_hz
    }

    /// T44.30: the median that is kept up to date hit by hit is the one selected from all the hits (the form before), also for
    /// a station that is heard for minutes; the lowest, the highest and the last hit are at hand too.
    #[test]
    fn the_median_kept_up_to_date_is_the_median_of_all_hits() {
        let mut rng = Rng::from_seed(44_30);
        let mut det = WideDetector::new(2000.0, 1024, 256, 900.0);
        let mut hits: Vec<f32> = Vec::new();
        for u in 0..3000 {
            let now = u as f64 * 0.128;
            let from = det.live.first().map_or(100.0, |t| t.freq);
            // hits come back to the same few bins again and again, so equal values are common
            let pull = (100.0 - from) * 0.1;
            hits.push(hear(&mut det, from + pull + rng.range(-15.0, 15.0), now) as f32);
            assert_eq!(det.live.len(), 1, "the line is one track");
            let mut all = hits.clone();
            let mid = all.len() / 2;
            let want = f64::from(*all.select_nth_unstable_by(mid, f32::total_cmp).1);
            let t = &det.live[0];
            assert_eq!(t.median().to_bits(), want.to_bits(), "update {u}");
            all.sort_by(f32::total_cmp);
            assert_eq!(t.freqs, all);
            assert_eq!(t.info().freq_hz, f64::from(hits[u]));
        }
        assert_eq!(det.live_median_hz(1), Some(det.live[0].median()));
        let want = det.live[0].median();
        let track = &det.finish()[0];
        assert_eq!((track.hits, track.bb_hz), (3000, want));
    }

    /// FUNC1.2: with a limit nothing changes up to the limit; after it the memory is bounded, the lowest and the highest hit are
    /// exact and the median stays close to that of all hits.
    #[test]
    fn a_limit_on_the_hits_kept_bounds_the_memory_and_keeps_the_median() {
        let mut rng = Rng::from_seed(12);
        let mut det = WideDetector::new(2000.0, 1024, 256, 900.0);
        det.limit_hits_kept(256);
        let mut hits: Vec<f32> = Vec::new();
        for u in 0..20_000 {
            let from = det.live.first().map_or(100.0, |t| t.freq);
            let at = from + (100.0 - from) * 0.1 + rng.range(-15.0, 15.0);
            hits.push(hear(&mut det, at, u as f64 * 0.128) as f32);
            let t = &det.live[0];
            assert!(t.freqs.len() < 256);
            assert!(t.freqs.is_sorted_by(|a, b| a.total_cmp(b).is_le()));
            if u == 254 {
                let mut all = hits.clone();
                all.sort_by(f32::total_cmp);
                assert_eq!(t.freqs, all);
            }
        }
        hits.sort_by(f32::total_cmp);
        let kept = det.finish();
        let t = &kept[0];
        assert_eq!((kept.len(), t.hits), (1, 20_000));
        assert_eq!(t.bb_min_hz, f64::from(hits[0]));
        assert_eq!(t.bb_max_hz, f64::from(hits[19_999]));
        // the bins are 1.95 Hz wide and the hits lie on them
        let exact = f64::from(hits[10_000]);
        assert!((t.bb_hz - exact).abs() < 2.0, "{} {exact}", t.bb_hz);
    }

    /// T44.30: the row before which the median of a track cannot be in the owned interval ([`WideDetector::first_hits`]) is never
    /// too late, for tracks that come nearer as fast as a track can move; and it says something about tracks far away.
    #[test]
    fn a_track_does_not_come_into_the_owned_interval_sooner_than_announced() {
        let mut rng = Rng::from_seed(44_31);
        let own = Some((-100.0, 100.0));
        let (mut came, mut far) = (0, 0);
        for _ in 0..300 {
            let mut det = WideDetector::new(2000.0, 1024, 256, 900.0);
            det.update_rows = rng.int_range(1, 6) as u64;
            let side = if rng.bool(0.5) { 1.0 } else { -1.0 };
            let start = side * rng.range(101.0, 400.0);
            // announced after update `u`: the row (the next one is 1)
            let mut told: Vec<u64> = Vec::new();
            for u in 0..120u64 {
                let from = det.live.first().map_or(start, |t| t.freq);
                let step = if rng.bool(0.8) {
                    18.9
                } else {
                    rng.range(-18.9, 18.9)
                };
                let to = if u == 0 { start } else { from - side * step };
                hear(&mut det, to, u as f64 * 0.128);
                assert_eq!(det.live.len(), 1);
                let bb = det.live[0].median();
                if (-100.0..100.0).contains(&bb) {
                    // this update came with row 1 + (u - v - 1) · update_rows at the earliest, counted after update v
                    for (v, &row) in told.iter().enumerate() {
                        let earliest = 1 + (u - v as u64 - 1) * det.update_rows;
                        assert!(
                            row <= earliest,
                            "row {row} announced, {earliest} was enough"
                        );
                    }
                    came += 1;
                    break;
                }
                let (t_first, row) = det.first_hits(own).next().unwrap();
                assert_eq!(t_first, 0.0);
                far += u64::from(row > 1);
                told.push(row);
            }
        }
        assert!(
            came > 200 && far > 1000,
            "{came} came, {far} times far away"
        );
        // without an interval every track may be asked for at once
        let mut det = WideDetector::new(2000.0, 1024, 256, 900.0);
        hear(&mut det, 700.0, 5.0);
        assert_eq!(det.first_hits(None).next(), Some((5.0, 1)));
        assert!(det.first_hits(own).next().is_some_and(|(_, row)| row > 90));
    }
}
