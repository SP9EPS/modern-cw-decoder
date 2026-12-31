//! Finds RTTY signals in an IQ stream (T44.19, rewritten in T69.5 for the short transmissions of a contest; SPEC §17 for the signal).
//!
//! An RTTY signal is two tones 170 Hz apart that take turns: when the mark is on the space is off. The scout has rows of its own
//! ([`RttyScout::spectrum`]), about 43 ms long, two bits, and looks at a window of about a second at a time: both tones are above the
//! floor and the logarithms of their powers are **anti-correlated**. Two CW stations 170 Hz apart are independent. One window proves
//! little, so the windows of a frequency add up over the last minute, whatever pauses are between them: transmissions of three
//! seconds are enough. FT8 also has tones that take turns, but they last 160 ms ([`lasting`]).
//!
//! The scout changes nothing for the CW detector; a [`crate::live::LiveBand`] without it decodes exactly as before. The baud rate is
//! for the decoder to try.

use crate::error::IqError;
use crate::spectrum::{fft_len, WideSpectrum};
use std::collections::VecDeque;

/// Distance of the tones, Hz.
pub const SHIFT_HZ: f64 = 170.0;
/// Rows of a window (about a second), and the step from one window to the next.
pub const WINDOW_ROWS: usize = 48;
/// See [`WINDOW_ROWS`].
pub const WINDOW_STEP: usize = 24;
/// Middles of a pair looked at are this many bins apart.
pub const STEP_BINS: f64 = 0.5;
/// The tones of a window take turns when the correlation of their logarithms is below this.
pub const TURNS_MAX: f64 = -0.45;
/// Each tone's mean power over the floor in a window, at least (a ratio).
pub const TONE_MIN: f64 = 2.0;
/// The larger tone's mean power against the smaller one's, at most.
pub const BALANCE_MAX: f64 = 30.0;
/// Rows between the two looks of [`lasting`], about 85 ms.
pub const LATER: usize = 4;
/// A signal whose tones last longer than this ([`lasting`], the mean of its windows) is not RTTY. On a synthetic contest the first
/// look at a station gives 0.04 (median) and 0.21 (95 %), and FT8 went as low as 0.208 in one of 24 signals.
pub const LASTING_MAX: f64 = 0.2;
/// Fewest windows of a signal.
pub const MIN_WINDOWS: usize = 6;
/// Windows this close in frequency are one signal, Hz.
pub const SAME_HZ: f64 = 40.0;
/// A frequency with less than [`BESIDE_SHARE`] of the windows of a neighbour nearer than this is that neighbour's side, Hz.
pub const BESIDE_HZ: f64 = 230.0;
/// See [`BESIDE_HZ`].
pub const BESIDE_SHARE: f64 = 0.25;
/// Windows older than this are forgotten, seconds.
pub const MEMORY_S: f64 = 60.0;
/// A signal without a window for this long is gone, seconds: longer than a station listens between two calls.
pub const DROP_AFTER_S: f64 = 30.0;
/// Signals followed at once.
pub const MAX_PAIRS: usize = 256;
/// Time constant of the mean the floor is taken from, seconds.
const MEAN_S: f64 = 20.0;

/// An RTTY signal found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RttyFind {
    /// Number of the find (unique while the scout lives).
    pub id: u32,
    /// Baseband frequency of the middle of the two tones, Hz.
    pub center_bb_hz: f64,
    /// Distance of the tones, Hz.
    pub shift_hz: f64,
    /// The weaker tone's mean power over the floor in its latest windows, dB.
    pub snr_db: f64,
    /// Start of its first window, seconds of the stream.
    pub t_first_s: f64,
    /// When there were enough windows, seconds of the stream.
    pub t_found_s: f64,
}

/// A window that looks like RTTY.
#[derive(Clone, Copy)]
struct Hit {
    /// Index of the middle.
    mid: usize,
    /// Start of the window, seconds.
    t: f64,
    /// The weaker tone over the floor, dB.
    db: f64,
    lasting: f64,
}

struct Pair {
    find: RttyFind,
    last_seen: f64,
}

/// The scout of one window of the band.
pub struct RttyScout {
    n: usize,
    bin_hz: f64,
    fs: f64,
    /// The middles looked at: `first + i · STEP_BINS`, bins.
    first: f64,
    count: usize,
    /// The last [`WINDOW_ROWS`] rows and the frame each starts at.
    rows: VecDeque<(u64, Vec<f32>)>,
    seen: u64,
    /// Rows the mean goes back.
    memory_rows: f64,
    mean: Vec<f64>,
    floor: Vec<f32>,
    hits: VecDeque<Hit>,
    pairs: Vec<Pair>,
    max_pairs: usize,
    next_id: u32,
}

impl RttyScout {
    /// The spectrum whose rows the scout takes: a quarter of the length of that of the CW detector, half a row apart.
    pub fn spectrum(sample_rate: u32) -> Result<WideSpectrum, IqError> {
        let n = fft_len(sample_rate)? / 4;
        WideSpectrum::with_len(sample_rate, n, n / 2)
    }

    /// A scout for the rows of `spec` ([`RttyScout::spectrum`]), looking only at `|f| <= usable_hz`.
    pub fn new(spec: &WideSpectrum, usable_hz: f64) -> Self {
        Self::with_max_pairs(spec, usable_hz, MAX_PAIRS)
    }

    pub(crate) fn with_max_pairs(spec: &WideSpectrum, usable_hz: f64, max_pairs: usize) -> Self {
        let (n, bin_hz) = (spec.n, spec.bin_hz());
        let half = (usable_hz - SHIFT_HZ / 2.0).max(0.0) / bin_hz;
        RttyScout {
            n,
            bin_hz,
            fs: spec.fs,
            first: n as f64 / 2.0 - half,
            count: (2.0 * half / STEP_BINS) as usize,
            rows: VecDeque::new(),
            seen: 0,
            memory_rows: MEAN_S * spec.fs / spec.hop as f64,
            mean: vec![0.0; n],
            floor: vec![1.0; n],
            hits: VecDeque::new(),
            pairs: Vec::new(),
            max_pairs,
            next_id: 1,
        }
    }

    /// Takes one row of power (`power[j]` for baseband frequency `(j - n/2) · bin`) that starts at frame `start`. Returns whether the
    /// finds were looked at anew.
    pub fn push_row(&mut self, start: u64, power: &[f32]) -> bool {
        self.seen += 1;
        let alpha = 1.0 / (self.seen as f64).min(self.memory_rows);
        for (m, &p) in self.mean.iter_mut().zip(power) {
            *m += alpha * (f64::from(p) - *m);
        }
        let mut row = if self.rows.len() == WINDOW_ROWS {
            self.rows.pop_front().map(|r| r.1).unwrap_or_default()
        } else {
            Vec::new()
        };
        row.clear();
        row.extend_from_slice(power);
        self.rows.push_back((start, row));
        if self.rows.len() < WINDOW_ROWS || !self.seen.is_multiple_of(WINDOW_STEP as u64) {
            return false;
        }
        self.look();
        self.update((start + self.n as u64) as f64 / self.fs);
        true
    }

    /// The RTTY signals there are now.
    pub fn finds(&self) -> Vec<RttyFind> {
        self.pairs.iter().map(|p| p.find).collect()
    }

    /// Baseband frequency of a middle, Hz.
    fn hz(&self, i: f64) -> f64 {
        (self.first + i * STEP_BINS - self.n as f64 / 2.0) * self.bin_hz
    }

    /// The floor of a bin: the quiet quarter of the mean power of the bins around it.
    fn find_floor(&mut self) {
        let lo = (self.first as usize).saturating_sub(4);
        let hi = self.n - lo;
        let mut v = Vec::new();
        for from in (lo..hi).step_by(128) {
            let to = (from + 128).min(hi);
            v.clear();
            v.extend_from_slice(&self.mean[to.saturating_sub(256).max(lo)..to]);
            let quarter = v.len() / 4;
            let (_, q, _) = v.select_nth_unstable_by(quarter, f64::total_cmp);
            self.floor[from..to].fill(q.max(1e-30) as f32);
        }
    }

    /// Looks for pairs in the window of the last rows.
    fn look(&mut self) {
        self.find_floor();
        let mut mean = vec![0.0f32; self.n];
        for (_, r) in &self.rows {
            for (m, p) in mean.iter_mut().zip(r) {
                *m += p / WINDOW_ROWS as f32;
            }
        }
        for (m, f) in mean.iter_mut().zip(&self.floor) {
            *m /= f;
        }
        let at = |v: &[f32], x: f64| {
            let (k, w) = (x as usize, x.fract() as f32);
            v[k] * (1.0 - w) + v[k + 1] * w
        };
        let t = self.rows.front().map_or(0.0, |r| r.0 as f64 / self.fs);
        let tone = SHIFT_HZ / 2.0 / self.bin_hz;
        let mut logs = Vec::with_capacity(WINDOW_ROWS);
        for mid in 0..self.count {
            let x = self.first + mid as f64 * STEP_BINS;
            let (a, b) = (x - tone, x + tone);
            if a < 1.0 || b + 2.0 > self.n as f64 {
                continue;
            }
            let m = [a, b].map(|x| f64::from(at(&mean, x)));
            let weak = m[0].min(m[1]);
            if weak < TONE_MIN || m[0].max(m[1]) > BALANCE_MAX * weak {
                continue;
            }
            logs.clear();
            logs.extend(self.rows.iter().map(|(_, r)| {
                // the floor hardly changes over a bin
                [a, b].map(|x| (0.5 + at(r, x) / self.floor[x as usize]).ln())
            }));
            if correlation(&logs) < TURNS_MAX {
                self.hits.push_back(Hit {
                    mid,
                    t,
                    db: 10.0 * weak.log10(),
                    lasting: lasting(&logs),
                });
            }
        }
    }

    /// Puts the windows of the last minute together: the middle with the most of them takes what is near it.
    fn update(&mut self, now: f64) {
        while self.hits.front().is_some_and(|h| h.t < now - MEMORY_S) {
            self.hits.pop_front();
        }
        let bins = |hz: f64| hz / self.bin_hz / STEP_BINS;
        let (near, beside) = (bins(SAME_HZ), bins(BESIDE_HZ));
        let mut latest = vec![None; self.count];
        let mut count = vec![0u32; self.count + 2];
        for h in &self.hits {
            let at = &mut latest[h.mid];
            if at.is_none_or(|(t, db)| h.t > t || (h.t == t && h.db > db)) {
                *at = Some((h.t, h.db));
            }
            count[h.mid + 1] += 1;
        }
        for p in &mut self.pairs {
            let mid =
                (p.find.center_bb_hz / self.bin_hz + self.n as f64 / 2.0 - self.first) / STEP_BINS;
            let first = ((mid - near).floor() as usize).min(self.count);
            let end = ((mid + near).ceil() as usize + 1).min(self.count);
            let last = (first..end)
                .filter(|&i| (i as f64 - mid).abs() <= near)
                .filter_map(|i| latest[i])
                .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            if let Some((at, snr)) = last {
                p.last_seen = at;
                p.find.snr_db = snr;
            }
        }
        self.pairs.retain(|p| now - p.last_seen <= DROP_AFTER_S);
        // three neighbours together: a station lies between the middles looked at
        let sum: Vec<u32> = count.windows(3).map(|w| w.iter().sum()).collect();
        let mut order: Vec<usize> = (0..sum.len())
            .filter(|&i| sum[i] >= MIN_WINDOWS as u32)
            .collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(sum[i]), i));
        let mut peaks: Vec<usize> = Vec::new();
        for i in order {
            let side = peaks.iter().any(|&p| {
                let far = (p as f64 - i as f64).abs();
                far <= 1.5 * near
                    || (far <= beside && f64::from(sum[i]) < BESIDE_SHARE * f64::from(sum[p]))
            });
            if !side {
                peaks.push(i);
            }
        }
        for p in peaks {
            let bb = self.hz(p as f64);
            let known = |x: &Pair| (x.find.center_bb_hz - bb).abs() <= 1.5 * SAME_HZ;
            if self.pairs.len() >= self.max_pairs {
                break;
            }
            if self.pairs.iter().any(known) {
                continue;
            }
            let mine: Vec<&Hit> = self
                .hits
                .iter()
                .filter(|h| (h.mid as f64 - p as f64).abs() <= near)
                .collect();
            let windows = 1 + mine.windows(2).filter(|w| w[0].t < w[1].t).count();
            let n = mine.len() as f64;
            let mean = |f: &dyn Fn(&Hit) -> f64| mine.iter().map(|h| f(h)).sum::<f64>() / n;
            let (Some(first), Some(last)) = (mine.first(), mine.last()) else {
                continue;
            };
            if windows < MIN_WINDOWS
                || now - last.t > DROP_AFTER_S
                || mean(&|h| h.lasting) > LASTING_MAX
            {
                continue;
            }
            self.pairs.push(Pair {
                find: RttyFind {
                    id: self.next_id,
                    center_bb_hz: self.hz(mean(&|h| h.mid as f64)),
                    shift_hz: SHIFT_HZ,
                    snr_db: mean(&|h| h.db),
                    t_first_s: first.t,
                    t_found_s: now,
                },
                last_seen: last.t,
            });
            self.next_id += 1;
        }
    }
}

/// How much the tone of a row is still that of the row [`LATER`] rows on: about 0 for RTTY, whose bits are shorter than that, and
/// about a half for FT8, whose tones last 160 ms. (A correlation of the differences of the two logarithms.)
pub fn lasting(v: &[[f32; 2]]) -> f64 {
    let d: Vec<f64> = v.iter().map(|x| f64::from(x[0] - x[1])).collect();
    let mean = d.iter().sum::<f64>() / d.len().max(1) as f64;
    let all: f64 = d.iter().map(|x| (x - mean).powi(2)).sum();
    if all <= 0.0 || d.len() <= LATER {
        return 0.0;
    }
    let later: f64 = d
        .iter()
        .zip(&d[LATER..])
        .map(|(a, b)| (a - mean) * (b - mean))
        .sum();
    later / all * d.len() as f64 / (d.len() - LATER) as f64
}

/// Correlation of the two columns; 0 when one of them does not vary.
pub fn correlation(v: &[[f32; 2]]) -> f64 {
    let n = v.len() as f64;
    let mean = [0, 1].map(|j| v.iter().map(|x| f64::from(x[j])).sum::<f64>() / n);
    let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
    for x in v {
        let (a, b) = (f64::from(x[0]) - mean[0], f64::from(x[1]) - mean[1]);
        aa += a * a;
        bb += b * b;
        ab += a * b;
    }
    if aa * bb > 0.0 {
        ab / (aa * bb).sqrt()
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    const RATE: u32 = 24_000;

    /// The finds after `secs` of a tone in noise: `tone(t)` is its baseband frequency, or silence.
    fn finds(secs: f64, tone: impl Fn(f64) -> Option<f64>) -> Vec<RttyFind> {
        let fs = f64::from(RATE);
        let mut rng = Rng::from_seed(7);
        let mut phase = 0.0f64;
        let x: Vec<(f32, f32)> = (0..(secs * fs) as usize)
            .map(|i| {
                let f = tone(i as f64 / fs);
                phase += 2.0 * std::f64::consts::PI * f.unwrap_or(0.0) / fs;
                let a = if f.is_some() { 0.5 } else { 0.0 };
                (
                    (a * phase.cos() + 0.3 * rng.normal()) as f32,
                    (a * phase.sin() + 0.3 * rng.normal()) as f32,
                )
            })
            .collect();
        let mut spec = RttyScout::spectrum(RATE).unwrap();
        let mut scout = RttyScout::new(&spec, 0.46 * fs);
        spec.process(&x, &mut |start, row| {
            scout.push_row(start, row);
        });
        scout.finds()
    }

    /// A random bit that lasts `len` seconds.
    fn bit(t: f64, len: f64) -> bool {
        Rng::from_seed(5).fork((t / len) as u64).bool(0.5)
    }

    #[test]
    fn the_correlation_is_minus_one_for_complementary_series_and_zero_for_a_constant() {
        let anti: Vec<[f32; 2]> = (0..50)
            .map(|i| if i % 3 == 0 { [1.0, 0.0] } else { [0.0, 1.0] })
            .collect();
        assert!((correlation(&anti) + 1.0).abs() < 1e-9);
        assert!(correlation(&[[1.0, 2.0]; 50]).abs() < 1e-12);
    }

    #[test]
    fn lasting_tells_tones_of_one_row_from_tones_of_eight() {
        let series = |len: f64| -> Vec<[f32; 2]> {
            (0..480)
                .map(|i| {
                    if bit(f64::from(i), len) {
                        [1.0, 0.0]
                    } else {
                        [0.0, 1.0]
                    }
                })
                .collect()
        };
        assert!(lasting(&series(1.0)).abs() < 0.15);
        assert!(lasting(&series(8.0)) > 0.35);
        assert_eq!(lasting(&[[1.0, 0.0]; 48]), 0.0);
    }

    #[test]
    fn short_transmissions_with_pauses_are_one_signal_at_the_middle_of_the_pair() {
        let f = finds(40.0, |t| {
            (t % 9.0 < 3.0).then(|| 3000.0 + if bit(t, 0.022) { 85.0 } else { -85.0 })
        });
        assert_eq!(f.len(), 1, "{f:?}");
        assert!((f[0].center_bb_hz - 3000.0).abs() < 12.0, "{f:?}");
        assert!(f[0].t_first_s < 1.5, "{f:?}");
    }

    #[test]
    fn a_signal_that_ended_is_gone_after_the_drop_time_and_not_before() {
        let end = 8.0;
        let on = |t: f64| (t < end).then(|| if bit(t, 0.022) { 1085.0 } else { 915.0 });
        assert_eq!(finds(end + DROP_AFTER_S - 4.0, on).len(), 1);
        assert!(finds(end + DROP_AFTER_S + 3.0, on).is_empty());
    }

    #[test]
    fn noise_a_carrier_a_keyed_tone_and_slow_tones_are_not_rtty() {
        assert!(finds(40.0, |_| None).is_empty());
        assert!(finds(40.0, |_| Some(3000.0)).is_empty());
        assert!(finds(40.0, |t| bit(t, 0.05).then_some(3000.0)).is_empty());
        // tones of 160 ms, as those of FT8
        let slow = finds(40.0, |t| {
            Some(3000.0 + if bit(t, 0.16) { 85.0 } else { -85.0 })
        });
        assert!(slow.is_empty(), "{slow:?}");
    }
}
