//! The level of the signal over time (SPEC §35, "Kanał" and "Poziom sygnału").

use super::batch::{bessel, exp, ln_near};
use super::signal::{Bank, Cx, HOP};
use std::f64::consts::PI;
use std::ops::Range;

/// Window of the frames (samples) and the power of a tone of amplitude 1 in it.
const LEN: usize = 32;
const GAIN: f64 = LEN as f64 * 2.0 / 3.0;
/// Levels of the hidden Markov model: their number, the lowest one (power of a sample over the noise, dB) and the step.
const LEVELS: usize = 28;
const LOWEST_DB: f64 = -26.0;
const STEP_DB: f64 = 2.0;

/// The part of the samples from `a` to `e` where the key is down.
pub(super) type Mark = (usize, usize);

/// A chance or a score for every level.
type Levels = [f64; LEVELS];

/// Power on the tone of the channel in every frame.
fn frames(b: &[Cx]) -> Vec<f64> {
    let tone = Bank::new(LEN, &[0.0]);
    let mut p = vec![0f64; b.len().div_ceil(HOP)];
    for (i, p) in p.iter_mut().enumerate() {
        tone.power(b, i * HOP, |k, plus, _| {
            if k == 0 {
                *p = f64::from(plus);
            }
        });
    }
    p
}

/// The noise variance `v`, but not lower than `rho` times the local power of the signal: the ringing of filters and the shape of
/// the keying of a strong signal are no evidence.
pub(super) fn signal_floor(b: &[Cx], v: &[f64], rho: f64, near: f64) -> Vec<f64> {
    let p: Vec<f64> = frames(b).iter().map(|p| p / GAIN).collect();
    let level = local_level(&p, near);
    v.iter()
        .enumerate()
        .map(|(i, v)| v.max(rho * level[i / HOP]))
        .collect()
}

/// Level of the signal at every frame of the power `p`: the lower one of those in the 1.5 s before and after it (0.1 s of
/// overlap), so that a weak station that answers a strong one is measured by its own level, but not below that within 0.4 s.
/// A level is the 85th percentile of the power, or the share `near` of the fourth strongest of the closest frames when only a
/// short piece of the signal is there.
pub(super) fn local_level(p: &[f64], near: f64) -> Vec<f64> {
    const RANGE: usize = 93;
    const NEAR: usize = 31;
    const OVERLAP: usize = 6;
    const OWN: usize = 25;
    // the frames i - before .. i + after, in the order of their power
    let mut windows = [
        (RANGE, OVERLAP + 1),
        (NEAR, OVERLAP + 1),
        (OVERLAP, RANGE),
        (OVERLAP, NEAR),
        (OWN, OWN + 1),
    ]
    .map(|(before, after)| (before, after, Sorted::new(p)));
    let level = |all: &[f64], close: &[f64]| -> f64 {
        let level = all[(0.85 * (all.len() - 1) as f64) as usize];
        if near > 0.0 && close.len() >= 4 {
            level.max(near * close[close.len() - 4])
        } else {
            level
        }
    };
    (0..p.len())
        .map(|i| {
            for (before, after, x) in &mut windows {
                x.move_to(i.saturating_sub(*before)..(i + *after).min(p.len()));
            }
            let [past, close_past, next, close_next, own] = &windows;
            let past = level(&past.2.x, &close_past.2.x);
            let next = level(&next.2.x, &close_next.2.x);
            past.min(next).max(level(&own.2.x, &own.2.x))
        })
        .collect()
}

/// The values of a window that only moves on, the lowest first.
pub(super) struct Sorted<'a> {
    of: &'a [f64],
    range: Range<usize>,
    pub x: Vec<f64>,
}

impl<'a> Sorted<'a> {
    pub fn new(of: &'a [f64]) -> Sorted<'a> {
        Sorted {
            of,
            range: 0..0,
            x: Vec::new(),
        }
    }

    pub fn move_to(&mut self, range: Range<usize>) {
        let place = |x: &[f64], v: f64| x.partition_point(|y| y.total_cmp(&v).is_lt());
        for v in &self.of[self.range.end..range.end] {
            self.x.insert(place(&self.x, *v), *v);
        }
        for v in &self.of[self.range.start..range.start] {
            self.x.remove(place(&self.x, *v));
        }
        self.range = range;
    }
}

/// Follows the level of a clip.
pub(super) struct LevelTrack<'a> {
    /// Power of every frame over the noise.
    p: Vec<f64>,
    /// Noise variance of every sample.
    v: &'a [f64],
    /// Chance that a mark is not there.
    p_off: f64,
    /// Step of the level (dB per frame).
    step_db: f64,
}

impl<'a> LevelTrack<'a> {
    /// `v` = noise variance of every sample of `b`; neither is empty.
    pub fn new(b: &[Cx], v: &'a [f64], p_off: f64, step_db: f64) -> LevelTrack<'a> {
        let p = frames(b)
            .iter()
            .enumerate()
            .map(|(i, p)| (p / v[i * HOP]).min(1e6))
            .collect();
        LevelTrack {
            p,
            v,
            p_off,
            step_db,
        }
    }

    /// Amplitude expected in every sample when the key is down, from a hidden Markov model of the level (a random walk in dB,
    /// forward and backward). Without marks every frame may be keyed, partly keyed or empty; with marks its key is known.
    pub fn amplitude(&self, marks: &[Mark]) -> Vec<f64> {
        let (m, n) = (self.p.len(), self.v.len());
        let chance: Vec<Levels> = self.evidence(marks).iter().map(relative).collect();
        let mut before = Vec::with_capacity(m);
        let mut now = [1.0 / LEVELS as f64; LEVELS];
        for e in &chance {
            multiply(&mut now, e);
            before.push(now);
            now = self.step(&now);
        }
        let mut after = [1.0 / LEVELS as f64; LEVELS];
        let mut db = vec![0f64; m];
        for i in (0..m).rev() {
            let (mut mean, mut sum) = (0.0, 0.0);
            for k in 0..LEVELS {
                let w = before[i][k] * after[k];
                mean += w * k as f64;
                sum += w;
            }
            db[i] = LOWEST_DB + STEP_DB * mean / sum.max(1e-300);
            multiply(&mut after, &chance[i]);
            after = self.step(&after);
        }
        // the level goes on evenly between two frames
        let mut out = Vec::with_capacity(m * HOP);
        for j in 0..m {
            let (now, next) = (db[j], db[(j + 1).min(m - 1)]);
            let mut a = 10f64.powf(now / 20.0);
            let step = 10f64.powf((next - now) / (20 * HOP) as f64);
            for v in &self.v[j * HOP..((j + 1) * HOP).min(n)] {
                out.push(a * v.sqrt());
                a *= step;
            }
        }
        out
    }

    /// Log-likelihood of every level in every frame.
    fn evidence(&self, marks: &[Mark]) -> Vec<[f32; LEVELS]> {
        /// The frames overlap four times.
        const WEIGHT: f32 = 0.35;
        // the amplitudes of the levels, and those of a frame that is keyed for a part of its time
        let full: [f32; LEVELS] = std::array::from_fn(|k| {
            (10f64.powf((LOWEST_DB + STEP_DB * k as f64) / 10.0) * GAIN).sqrt() as f32
        });
        let cover = self.cover(marks);
        self.p
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let root = p.sqrt() as f32;
                let mut ln_p = [0f32; LEVELS];
                // the ln of the evidence of a tone of the amplitude a over that of noise alone
                let tone = |a: f32| a * (2.0 * root - a) - 0.5 * ln_near(bessel(2.0 * root * a));
                match cover.get(i) {
                    None => {
                        for (ln_p, a) in ln_p.iter_mut().zip(&full) {
                            let (x, y) = (tone(*a), tone(*a * 0.577_350_3));
                            let top = if x > y { x } else { y };
                            let top = if top > 0.0 { top } else { 0.0 };
                            let sum = 0.35 * exp(x - top) + 0.2 * exp(y - top) + 0.45 * exp(-top);
                            *ln_p = WEIGHT * (top + ln_near(sum));
                        }
                    }
                    // a floor against a wrong decision about the key
                    Some(&c) if c > 0.05 => {
                        let (share, off) = (c.sqrt() as f32, self.p_off as f32);
                        for (ln_p, a) in ln_p.iter_mut().zip(&full) {
                            let x = tone(*a * share);
                            let top = if x > 0.0 { x } else { 0.0 };
                            let sum = (1.0 - off) * exp(x - top) + off * exp(-top);
                            *ln_p = WEIGHT * (top + ln_near(sum));
                        }
                    }
                    Some(_) => {}
                }
                ln_p
            })
            .collect()
    }

    /// The squared share of the window of every frame that lies under a mark; empty when there are no marks.
    fn cover(&self, marks: &[Mark]) -> Vec<f64> {
        if marks.is_empty() {
            return Vec::new();
        }
        let n = self.v.len();
        let mut on = vec![false; n];
        for &(a, e) in marks {
            on[a.min(n)..e.min(n)].fill(true);
        }
        let mut window = [0f64; LEN];
        for (k, w) in window.iter_mut().enumerate() {
            *w = 0.5 - 0.5 * (2.0 * PI * (k as f64 + 0.5) / LEN as f64).cos();
        }
        (0..self.p.len())
            .map(|i| {
                let (mut under, mut all) = (0.0, 0.0);
                for (k, w) in window.iter().enumerate() {
                    all += w;
                    let key = (i * HOP + k).checked_sub(LEN / 2).and_then(|j| on.get(j));
                    if key == Some(&true) {
                        under += w;
                    }
                }
                (under / all).powi(2)
            })
            .collect()
    }

    /// The chances of the levels one frame later: one or two steps up or down.
    fn step(&self, x: &Levels) -> Levels {
        let q = (self.step_db / STEP_DB).powi(2);
        let (one, two) = (q / 2.0 * 0.8, q / 8.0 * 0.2);
        let at = |k: isize| x[k.clamp(0, LEVELS as isize - 1) as usize];
        let mut y = [0f64; LEVELS];
        for (i, y) in y.iter_mut().enumerate() {
            let k = i as isize;
            *y = (1.0 - 2.0 * one - 2.0 * two) * x[i]
                + one * (at(k - 1) + at(k + 1))
                + two * (at(k - 2) + at(k + 2));
        }
        y
    }
}

/// The likelihoods relative to the largest one.
fn relative(ln: &[f32; LEVELS]) -> Levels {
    let top = ln
        .iter()
        .fold(f32::MIN, |top, x| if *x > top { *x } else { top });
    ln.map(|x| f64::from(exp(x - top)))
}

/// `x` times `e`, with the sum 1.
fn multiply(x: &mut Levels, e: &Levels) {
    for (x, e) in x.iter_mut().zip(e) {
        *x *= e;
    }
    let sum: f64 = x.iter().sum();
    for x in x {
        *x /= sum.max(1e-300);
    }
}

#[cfg(test)]
mod tests {
    use super::super::signal::tests::noise;
    use super::*;

    #[test]
    fn a_weak_station_is_measured_by_its_own_level() {
        // strong keying for 4 s, then weak keying (frames of 16 ms, half of them with the key down)
        let p: Vec<f64> = (0..500)
            .map(|i| match (i / 5 % 2, i < 250) {
                (1, _) => 1e-6,
                (_, true) => 1.0,
                _ => 0.01,
            })
            .collect();
        for near in [0.0, 0.5] {
            let level = local_level(&p, near);
            // strong up to the last mark and at once after it, then that of the weak station
            assert!(level[100] > 0.4 && level[249] > 0.4 && level[252] > 0.4);
            assert!((level[280] - 0.01).abs() < 1e-9 && (level[400] - 0.01).abs() < 1e-9);
        }
        assert!(local_level(&[], 0.5).is_empty());
        let one = local_level(&[2.0], 0.5);
        assert!(one.len() == 1 && (one[0] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn the_floor_follows_a_strong_signal_only() {
        let b = vec![Cx { re: 0.1, im: 0.0 }; 1000];
        let v = signal_floor(&b, &vec![1e-3; 1000], 0.4, 0.5);
        assert!((v[500] - 0.4 * 0.01).abs() < 1e-9);
        let v = signal_floor(&b, &vec![1e-1; 1000], 0.4, 0.5);
        assert!(v.iter().all(|v| (v - 1e-1).abs() < 1e-9));
    }

    #[test]
    fn the_level_of_known_marks_is_found_in_noise() {
        // marks of 100 ms, amplitude 0.05 for 4 s, then half of it; noise variance 2e-4
        let key = |i: usize| (i / 50).is_multiple_of(2);
        let amp = |i: usize| if i < 2000 { 0.05 } else { 0.025 };
        let b: Vec<Cx> = noise(0.01, 4000, 6)
            .iter()
            .enumerate()
            .map(|(i, z)| Cx {
                re: z.re + if key(i) { amp(i) } else { 0.0 },
                im: z.im,
            })
            .collect();
        let v = vec![2e-4; 4000];
        let track = LevelTrack::new(&b, &v, 0.3, 0.7);
        let marks: Vec<Mark> = (0..40).map(|k| (k * 100, k * 100 + 50)).collect();
        let a = track.amplitude(&marks);
        assert_eq!(a.len(), 4000);
        assert!((a[1000] / 0.05 - 1.0).abs() < 0.2, "{}", a[1000]);
        assert!((a[3000] / 0.025 - 1.0).abs() < 0.25, "{}", a[3000]);
        // without marks the level is only a guess of the same size
        let a = track.amplitude(&[]);
        assert!((a[1000] / 0.05 - 1.0).abs() < 0.5, "{}", a[1000]);
    }
}
