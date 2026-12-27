//! The noise of a clip behind the CW filter of a receiver (SPEC §35, "Za filtrem odbiornika"). The filter has taken it away beside the channel, where
//! [`noise_track`](super::signal::noise_track) measures it: the noise at the tone would seem too weak and be read as dots and dashes. The AGC makes what is left
//! louder whenever the station pauses.

use super::level::Sorted;
use super::signal::{
    dot, guard_powers, near_powers, Banks, Cx, FB, GUARDS, GUARD_STEP, LEAST_NOISE, LEVEL_STEP,
    NEAR,
};
use cw_core::consts::FS;
use std::f64::consts::{LN_2, PI};
use std::ops::Range;

/// A filter ends near the channel when the noise 94 to 125 Hz from the tone is so many times stronger than that further away on one side, for three quarters of
/// the time (flat noise: about 0.3).
const CUT: f64 = 4.0;
/// A guard ([`guard_powers`]) tells the noise when the filter lets through at least one part in so many of it. (Behind a filter of 100 Hz the guards have
/// one part in 20 to 80: what their window hears of the channel itself, and so of the station.)
const LARGEST_GAIN: f64 = 12.0;
/// The filter of the channel leaves one part in so many of flat noise at the outermost guards.
const OUTERMOST: f64 = 1.5;
/// The first quarter in time of the noise near the tone over the slow level of a guard, in flat noise.
const QUARTER: f64 = 0.72;
/// Gains that differ less are the same.
const ALIKE: f64 = 1.3;
/// Steps of the guards within which a level is a mean (0.15 s).
const HALF: usize = (0.15 * FB) as usize / GUARD_STEP;
/// The AGC has just answered a station that begins where the noise falls so many times within [`HALF`] steps. (After a station it lets
/// the noise come up little by little: no moment there is an edge.)
const EDGE: f64 = 4.0;
/// Where the channel is so many times quieter than the noise before an edge, the AGC has already taken the noise back.
const QUIET: f64 = 20.0;
/// The shortest mark, and the shortest silence after it, that count for the place of an edge (samples).
const SHORTEST: usize = 8;
/// The noise of a pause rises until the pause ends: for the last step before an edge the mean of those before it is too low by half of
/// what the noise falls there, at most by so much (dB).
const RISE_DB: f64 = 6.0;

/// The value at the share `q` of the way from the lowest to the highest; 0 without values.
fn quantile(x: &mut [f64], q: f64) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let nth = (q * (x.len() - 1) as f64) as usize;
    *x.select_nth_unstable_by(nth, f64::total_cmp).1
}

/// Whether the filter of a receiver ends within some 230 Hz of the tone, on one side at least. (The tracks of an IQ recording have flat noise to 350 Hz.)
pub(super) fn is_cut(audio: &[f32], tone_hz: f64) -> bool {
    /// Samples of a window (32 ms, as those of the guards), and from one to the next.
    const N: usize = 256;
    const STEP: usize = 512;
    /// Distances from the tone (steps of 31.25 Hz): near the channel, and further away.
    const INSIDE: [f64; 2] = [3.0, 4.0];
    const OUTSIDE: [f64; 2] = [9.0, 10.0];
    let table = |k: f64| -> [Vec<f32>; 2] {
        let hz = tone_hz + 31.25 * k;
        let at = |n: usize, f: fn(f64) -> f64| {
            let window = 0.5 - 0.5 * (2.0 * PI * (n as f64 + 0.5) / N as f64).cos();
            (window * f(2.0 * PI * (hz * n as f64 / f64::from(FS) % 1.0))) as f32
        };
        [f64::cos as fn(f64) -> f64, f64::sin].map(|f| (0..N).map(|n| at(n, f)).collect())
    };
    let [inside, outside] =
        [INSIDE, OUTSIDE].map(|k| [-1.0, 1.0].map(|side| k.map(|k| table(side * k))));
    let power = |x: &[f32], tones: &[[Vec<f32>; 2]; 2]| {
        let parts = tones.iter().flatten();
        let sum: f64 = parts.map(|t| f64::from(dot(x, t)).powi(2)).sum();
        sum / tones.len() as f64
    };
    // near the channel the weaker side counts: a strong neighbour on the other one is no filter; broken samples tell nothing
    let powers: Vec<[f64; 3]> = (audio.windows(N).step_by(STEP))
        .map(|x| {
            let [below, above] = inside.each_ref().map(|t| power(x, t));
            let [far_below, far_above] = outside.each_ref().map(|t| power(x, t));
            [below.min(above), far_below, far_above]
        })
        .filter(|p| p.iter().all(|p| p.is_finite()))
        .collect();
    let near: Vec<f64> = powers.iter().map(|p| p[0]).collect();
    let is_heard = heard(&near);
    [1, 2].iter().any(|side| {
        let mut ratios: Vec<f64> = (powers.iter().zip(&is_heard))
            .filter(|(_, heard)| **heard)
            .map(|(p, _)| p[0] / p[*side].max(1e-6 * p[0]))
            .collect();
        quantile(&mut ratios, 0.25) >= CUT
    })
}

/// Which of these powers over time are those of a receiver that is not muted.
fn heard(near: &[f64]) -> Vec<bool> {
    let usual = quantile(&mut near.to_vec(), 0.5);
    let least = (0.01 * usual).max(LEAST_NOISE);
    near.iter().map(|p| *p > least).collect()
}

/// Noise variance of every sample behind a filter ([`is_cut`]): as [`noise_track`](super::signal::noise_track), but from the guards that the filter does not cut
/// too much, each raised by what is missing there, and with no upper limit, because the AGC makes the noise of a pause much louder than it was under the marks.
/// No mean goes over an edge of the AGC, and just before one it is raised: the loud noise there would seem weaker, and be read as a dot.
/// `None` = the filter is so narrow that no guard is left.
pub(super) fn noise_behind(b: &[Cx], banks: &Banks) -> Option<Vec<f64>> {
    let p = guard_powers(b, banks);
    let slow = Slow::new(&p);
    let gains = gains(&near_powers(b, banks), &slow);
    let used: Vec<usize> = (0..GUARDS).filter(|k| gains[*k] <= LARGEST_GAIN).collect();
    let m = used.len();
    if m == 0 {
        return None;
    }
    let raised = |p: &[f64; GUARDS]| {
        let mut x: Vec<f64> = used.iter().map(|k| gains[*k] * p[*k]).collect();
        x.sort_by(f64::total_cmp);
        x
    };
    // low among them, so that a keyed neighbour does not count; lower when a side is missing, because all that is left may hear the neighbour
    let outer = used.iter().filter(|k| **k % 4 == 3).count();
    let place = outer as f64 + 0.1 * (m - outer).saturating_sub(1) as f64;
    let (place, factor) = if m == GUARDS {
        (place, 1.05)
    } else {
        (0.5 * place, 1.18)
    };
    let (low, part) = (place as usize, place.fract());
    let level = |r: Range<usize>| {
        let x = raised(&slow.mean(r));
        factor * (x[low] * (1.0 - part) + x[(low + 1).min(m - 1)] * part)
    };
    let edges = edges(p.len(), level, |at, old| at_start(b, at, old));
    let levels: Vec<f64> = (0..p.len())
        .map(|i| {
            let mut r = around(i, p.len());
            let next = edges.partition_point(|e| e.at <= i);
            if let Some(e) = next.checked_sub(1).and_then(|n| edges.get(n)) {
                r.start = r.start.max(e.at);
            }
            let mut rise_db = 0.0;
            if let Some(e) = edges.get(next).filter(|e| e.at < r.end) {
                // less and less for the steps before, and nothing for the one whose mean ends at the edge
                rise_db = e.rise_db * (i + HALF + 1 - e.at) as f64 / HALF as f64;
                r.end = e.at;
            }
            level(r) * 10f64.powf(rise_db / 10.0)
        })
        .collect();
    let least = (0.01 * quantile(&mut levels.clone(), 0.3)).max(LEAST_NOISE);
    // the second smallest of m exponential values has 1/m + 1/(m - 1) of their mean
    let second = 1.0 / m as f64 + if m > 1 { 1.0 / (m - 1) as f64 } else { 0.0 };
    let mut out = Vec::with_capacity(p.len() * GUARD_STEP);
    for (level, now) in levels.iter().zip(&p) {
        let slow = level.max(least);
        let sudden = raised(now)[usize::from(m > 1)] / second;
        let level = if sudden > 4.0 * slow { sudden } else { slow };
        out.extend([level; GUARD_STEP]);
    }
    out.truncate(b.len());
    Some(out)
}

/// The steps within [`HALF`] of the step `i` of `n`.
fn around(i: usize, n: usize) -> Range<usize> {
    i.saturating_sub(HALF)..(i + HALF + 1).min(n)
}

/// The slow level of every guard: a mean over time, without impulses. What an impulse is tells the median of the same time, because the
/// AGC changes the usual level.
struct Slow {
    /// The sums of the powers up to every step.
    sums: Vec<[f64; GUARDS]>,
}

impl Slow {
    fn new(p: &[[f64; GUARDS]]) -> Slow {
        let mut sums = vec![[0f64; GUARDS]; p.len() + 1];
        for k in 0..GUARDS {
            let x: Vec<f64> = p.iter().map(|p| p[k]).collect();
            let mut window = Sorted::new(&x);
            for (i, x) in x.iter().enumerate() {
                window.move_to(around(i, p.len()));
                // the median of an exponential distribution of mean 1 is ln 2
                sums[i + 1][k] = sums[i][k] + x.min(8.0 * window.x[window.x.len() / 2] / LN_2);
            }
        }
        Slow { sums }
    }

    /// Number of steps.
    fn len(&self) -> usize {
        self.sums.len() - 1
    }

    /// The means over these steps (at least one).
    fn mean(&self, r: Range<usize>) -> [f64; GUARDS] {
        let (from, to) = (&self.sums[r.start], &self.sums[r.end]);
        std::array::from_fn(|k| (to[k] - from[k]) / r.len() as f64)
    }
}

/// A moment at which the AGC takes the noise back.
struct Edge {
    /// The first step of the new level.
    at: usize,
    /// How much louder than the mean of the steps before it the noise is in the last one of them (dB, [`RISE_DB`]).
    rise_db: f64,
}

/// The place of the edge that the guards have found at the step `at`, after noise of the variance `old`. Beside a strong station they hear the start and the end of
/// its marks above the noise, and a short first mark seems to belong to the pause. But the AGC answers the start of a mark and not its end: where the channel falls
/// silent after a steady tone, the edge lies near the start of that tone, as soon as the guards do not hear it any more.
fn at_start(b: &[Cx], at: usize, old: f64) -> usize {
    let power = |z: &Cx| z.re * z.re + z.im * z.im;
    let least = old / QUIET;
    let near = at.saturating_sub(HALF) * GUARD_STEP..(at + HALF / 3) * GUARD_STEP;
    // the first silence, and the last sample of the tone before it
    let is_quiet = |i: &usize| {
        let part = b.get(*i..*i + SHORTEST);
        part.is_some_and(|x| x.iter().map(power).sum::<f64>() < least * SHORTEST as f64)
    };
    let Some(silence) = near.clone().find(is_quiet) else {
        return at;
    };
    let Some(end) = (near.start..silence + SHORTEST).rfind(|i| power(&b[*i]) >= least) else {
        return at;
    };
    // a sample of a tone has the phase of those after it
    let is_steady = |i: &usize| {
        let next = &b[i + 1..(i + 4).min(b.len())];
        let (re, im) = next
            .iter()
            .fold((0.0, 0.0), |s, z| (s.0 + z.re, s.1 + z.im));
        let along = b[*i].re * re + b[*i].im * im;
        let across = b[*i].im * re - b[*i].re * im;
        let size = (re * re + im * im) / next.len() as f64;
        along > 0.5 * size && across.abs() < 0.5 * along
    };
    let length = (0..end).rev().take_while(is_steady).count();
    if length < SHORTEST {
        return at;
    }
    at.min((end - length) / GUARD_STEP + 2)
}

/// The edges ([`EDGE`]) of the noise `level` in `n` steps; `place(at, old)` puts one right ([`at_start`]).
fn edges(
    n: usize,
    level: impl Fn(Range<usize>) -> f64,
    place: impl Fn(usize, f64) -> usize,
) -> Vec<Edge> {
    let fall = |i: usize| {
        let [old, new] =
            [i.saturating_sub(HALF)..i, i..(i + HALF).min(n)].map(|r| level(r).max(LEAST_NOISE));
        old / new
    };
    // a mean of less than half the time tells nothing
    let is_known = |i: usize| i >= HALF / 2 && n - i >= HALF / 2;
    let falls: Vec<f64> = (0..n)
        .map(|i| if is_known(i) { fall(i) } else { 0.0 })
        .collect();
    let is_edge = |i: &usize| {
        let (before, after) = (&falls[i.saturating_sub(HALF)..*i], &falls[i + 1..]);
        let after = &after[..HALF.min(after.len())];
        falls[*i] >= EDGE
            && before.iter().all(|x| *x < falls[*i])
            && after.iter().all(|x| *x <= falls[*i])
    };
    // the mean before a moment stays high for a while after the edge: the edge itself is where two levels, one on either side, tell the noise best
    let border = |i: usize| {
        let (from, to) = (i.saturating_sub(HALF), (i + HALF).min(n));
        let cost = |r: Range<usize>| r.len() as f64 * level(r).max(LEAST_NOISE).ln();
        let fit = |s: &usize| cost(from..*s) + cost(*s..to);
        let near = (from + HALF / 3)..=(to - HALF / 3);
        near.min_by(|a, b| fit(a).total_cmp(&fit(b))).unwrap_or(i)
    };
    let right = |at: usize| match at {
        0 => 0,
        at => place(at, level(at.saturating_sub(HALF)..at)),
    };
    let mut places: Vec<usize> = (0..n).filter(is_edge).map(|i| right(border(i))).collect();
    places.sort_unstable();
    places.dedup();
    let edge = |at| Edge {
        at,
        rise_db: (5.0 * fall(at).log10()).clamp(0.0, RISE_DB),
    };
    places.into_iter().map(edge).collect()
}

/// How many times stronger the noise at the tone is than that at every guard. The tones near that of the station tell it at the times when the station
/// leaves them alone: the first quarter in time.
fn gains(near: &[[f64; NEAR]], slow: &Slow) -> [f64; GUARDS] {
    // a narrow filter, or one beside the station, may end among them
    let levels: [f64; NEAR] =
        std::array::from_fn(|t| quantile(&mut near.iter().map(|p| p[t]).collect::<Vec<_>>(), 0.3));
    let top = levels.iter().copied().fold(0.0, f64::max);
    let inside: Vec<usize> = (0..NEAR).filter(|t| levels[*t] >= 0.5 * top).collect();
    let near: Vec<f64> = (near.iter())
        .map(|p| inside.iter().map(|t| p[*t]).sum::<f64>() / inside.len() as f64)
        .collect();
    let is_heard = heard(&near);
    let slow: Vec<[f64; GUARDS]> = (0..slow.len())
        .map(|i| slow.mean(around(i, slow.len())))
        .collect();
    let gains: [f64; GUARDS] = std::array::from_fn(|k| {
        let mut ratios: Vec<f64> = (near.iter().zip(&is_heard).enumerate())
            .filter(|(_, (_, heard))| **heard)
            .map(|(i, (near, _))| {
                let at = ((i + 1) * LEVEL_STEP / GUARD_STEP).min(slow.len() - 1);
                near / slow[at][k].max(LEAST_NOISE)
            })
            .collect();
        let flat = if k % 4 == 3 { OUTERMOST } else { 1.0 };
        quantile(&mut ratios, 0.25) / (QUARTER * flat)
    });
    // when most guards seem equally weak, the filter leaves them alone, and a strong station is heard near its tone all the time
    let least = gains.iter().copied().fold(f64::MAX, f64::min);
    let alike: Vec<f64> = (gains.iter().copied())
        .filter(|g| *g <= ALIKE * least)
        .collect();
    let whole = if alike.len() >= GUARDS / 2 {
        alike.iter().sum::<f64>() / alike.len() as f64
    } else {
        1.0
    };
    gains.map(|g| if g <= ALIKE * whole { 1.0 } else { g / whole })
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::signal::{baseband, noise_level, noise_track, rotate};
    use super::super::tests::{audio, keyed, reader, sound};
    use super::super::{net::tests::network, Noise, Reading, SecondConfig, SecondReader};
    use super::*;
    use cw_core::consts::VOCAB;
    use cw_core::token::BLANK;

    /// The sound through a filter that lets through `lo` to `hi` Hz (513 taps, Blackman window).
    pub fn filtered(x: &[f32], lo: f64, hi: f64) -> Vec<f32> {
        const HALF: usize = 256;
        let rate = f64::from(FS);
        let low_pass = |hz: f64, m: f64| match m {
            0.0 => 2.0 * hz / rate,
            m => (2.0 * PI * hz / rate * m).sin() / (PI * m),
        };
        let taps: Vec<f32> = (0..=2 * HALF)
            .map(|j| {
                let m = j as f64 - HALF as f64;
                let turn = PI * m / HALF as f64;
                let window = 0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos();
                ((low_pass(hi, m) - low_pass(lo, m)) * window) as f32
            })
            .collect();
        let padded = [vec![0.0; HALF], x.to_vec(), vec![0.0; HALF]].concat();
        padded.windows(taps.len()).map(|x| dot(x, &taps)).collect()
    }

    /// The sound after an AGC that is quick (2 ms) when it gets louder and slow (200 ms) when it gets weaker.
    pub fn levelled(x: &[f32]) -> Vec<f32> {
        let [up, down] = [0.002, 0.2].map(|s| 1.0 - (-1.0 / (s * f64::from(FS))).exp());
        let mut level = 0f64;
        x.iter()
            .map(|x| {
                let now = f64::from(x.abs());
                level += (now - level) * if now > level { up } else { down };
                (f64::from(*x) * 0.1 / level.max(1e-4)) as f32
            })
            .collect()
    }

    fn db(x: f64) -> f64 {
        10.0 * x.log10()
    }

    fn mean_db(v: &[f64]) -> f64 {
        v.iter().map(|v| db(*v)).sum::<f64>() / v.len() as f64
    }

    #[test]
    fn a_filter_that_ends_near_the_channel_is_found() {
        let noise = cw_testkit::noise(0.1, 64_000, 5);
        // as wide as the tracks of an IQ recording, and wider
        for (lo, hi) in [(250.0, 950.0), (300.0, 2700.0)] {
            let x = filtered(&noise, lo, hi);
            assert!(!SecondReader::is_behind_filter(&x, 600.0), "{lo} {hi}");
        }
        // 500 Hz, 400 Hz beside the station, 250 and 100 Hz
        for (lo, hi) in [
            (350.0, 850.0),
            (500.0, 900.0),
            (475.0, 725.0),
            (550.0, 650.0),
        ] {
            let x = filtered(&noise, lo, hi);
            assert!(SecondReader::is_behind_filter(&x, 600.0), "{lo} {hi}");
            // as much silence (a receiver that is muted while the operator sends), or broken samples in every third window, change nothing
            let muted = [vec![0.0; 60_000], x.clone()].concat();
            assert!(is_cut(&muted, 600.0), "{lo} {hi}");
            let mut broken = x;
            (broken.iter_mut().skip(100).step_by(3 * 512)).for_each(|x| *x = f32::NAN);
            assert!(is_cut(&broken, 600.0), "{lo} {hi}");
        }
        // a station is no filter, however strong it is, nor is a neighbour on one side
        for sigma in [0.1, 0.01, 0.001] {
            let ours = audio("CQ TEST K1ABC", sigma);
            assert!(!is_cut(&ours, 600.0), "{sigma}");
            let (key, _) = keyed("TEST DL2XYZ DL2XYZ TEST", 21);
            for hz in [660.0, 510.0, 710.0] {
                let tone = cw_testkit::tone(hz, 0.3, ours.len());
                let on = |i: usize| key.get(i / 16).copied().unwrap_or(false);
                let both: Vec<f32> = (ours.iter().zip(&tone).enumerate())
                    .map(|(i, (x, t))| x + if on(i) { *t } else { 0.0 })
                    .collect();
                assert!(!is_cut(&both, 600.0), "{sigma} {hz}");
            }
        }
        assert!(!is_cut(&vec![0.0; 64_000], 600.0) && !is_cut(&[0.1; 100], 600.0));
    }

    #[test]
    fn the_noise_behind_a_filter_is_that_at_the_tone() {
        let banks = Banks::new(15.0);
        let noise = cw_testkit::noise(0.1, 160_000, 6);
        let b = baseband(&noise, 600.0);
        let flat = mean_db(&noise_track(&b, noise_level(&b, &banks), &banks));
        for (lo, hi) in [
            (350.0, 850.0),
            (400.0, 800.0),
            (500.0, 900.0),
            (475.0, 725.0),
            (500.0, 700.0),
            (525.0, 675.0),
        ] {
            let b = baseband(&filtered(&noise, lo, hi), 600.0);
            let v = noise_behind(&b, &banks).unwrap();
            assert_eq!(v.len(), b.len());
            let level = mean_db(&v);
            assert!((level - flat).abs() < 1.0, "{lo} {hi}: {level} {flat}");
        }
        // 100 Hz: there is nothing beside the station
        let b = baseband(&filtered(&noise, 550.0, 650.0), 600.0);
        assert!(noise_behind(&b, &banks).is_none());
    }

    #[test]
    fn a_neighbour_on_the_only_side_that_is_left_does_not_count_as_noise() {
        let banks = Banks::new(15.0);
        let noise = cw_testkit::noise(0.02, 80_000, 7);
        // half of the time a strong station 190 Hz above ours
        let tone = cw_testkit::tone(790.0, 0.2, noise.len());
        let on = |i: usize| i / 4000 % 2 == 1;
        let both: Vec<f32> = (noise.iter().zip(&tone).enumerate())
            .map(|(i, (n, t))| n + if on(i) { *t } else { 0.0 })
            .collect();
        let level = |x: &[f32]| {
            let b = baseband(&filtered(x, 520.0, 900.0), 600.0);
            noise_behind(&b, &banks).unwrap()
        };
        let (alone, both) = (level(&noise), level(&both));
        // in the middle of its long marks
        for i in (0..alone.len()).filter(|i| i % 500 == 375) {
            let more = db(both[i]) - db(alone[i]);
            assert!(more.abs() < 4.0, "{i}: {more}");
        }
    }

    #[test]
    fn the_noise_follows_the_gain_of_the_receiver() {
        let banks = Banks::new(15.0);
        let noise = cw_testkit::noise(0.01, 80_000, 8);
        // the gain rises by 30 dB in the middle
        let gain = |i: usize| if i < 40_000 { 1.0 } else { 31.6 };
        let x: Vec<f32> = (noise.iter().enumerate())
            .map(|(i, x)| x * gain(i))
            .collect();
        let b = baseband(&filtered(&x, 475.0, 725.0), 600.0);
        let v = noise_behind(&b, &banks).unwrap();
        let rise = mean_db(&v[2700..4800]) - mean_db(&v[200..2300]);
        assert!((rise - 30.0).abs() < 1.0, "{rise}");
    }

    #[test]
    fn the_loud_noise_of_a_pause_ends_with_it() {
        let banks = Banks::new(15.0);
        let noise = cw_testkit::noise(0.01, 80_000, 10);
        // a station begins in the middle, and the AGC takes the gain back by 20 dB at once
        let gain = |i: usize| if i < 40_000 { 10.0 } else { 1.0 };
        let x: Vec<f32> = (noise.iter().enumerate())
            .map(|(i, x)| x * gain(i))
            .collect();
        let b = baseband(&filtered(&x, 475.0, 725.0), 600.0);
        let v = noise_behind(&b, &banks).unwrap();
        // 60 ms on either side, but for the 16 ms that a window of the guards takes
        let [before, after] = [&v[2462..2492], &v[2508..2538]].map(mean_db);
        assert!((before - mean_db(&v[1000..2200])).abs() < 3.0, "{before}");
        assert!((after - mean_db(&v[2800..4000])).abs() < 3.0, "{after}");
        assert!(before - after > 15.0, "{before} {after}");
    }

    #[test]
    fn the_noise_of_a_pause_is_known_while_it_rises() {
        let banks = Banks::new(15.0);
        let noise = filtered(&cw_testkit::noise(0.01, 560_000, 11), 475.0, 725.0);
        let levels = |gain: &dyn Fn(usize) -> f64| {
            let x: Vec<f32> = (noise.iter().enumerate())
                .map(|(i, x)| (f64::from(*x) * gain(i)) as f32)
                .collect();
            noise_behind(&baseband(&x, 600.0), &banks).unwrap()
        };
        let flat = mean_db(&levels(&|_| 1.0));
        // a station takes the gain back for 0.2 s, and in the pause of 0.5 s after it the noise rises by 43 dB a second
        let gain = |i: usize| (((i % 5600) as f64 / 1600.0 - 1.0).max(0.0)).exp();
        let v = levels(&gain);
        // how much too high the noise is from `from` to `to` (s) after the start of the station
        let error = |from: f64, to: f64| {
            let of: Vec<f64> = (v.iter().enumerate())
                .map(|(i, v)| (i * 16 + 8, db(*v) - flat))
                .filter(|(i, _)| (from..to).contains(&((i % 5600) as f64 / 8000.0)))
                .map(|(i, v)| v - 2.0 * db(gain(i)))
                .collect();
            of.iter().sum::<f64>() / of.len() as f64
        };
        for k in 1..14 {
            let from = f64::from(k) * 0.05;
            let db = error(from, from + 0.05);
            assert!(db.abs() < 2.5, "{from:.2}: {db}");
        }
    }

    #[test]
    fn a_station_behind_a_filter_is_read_and_its_noise_is_not() {
        let r = reader(SecondConfig::default(), &[]);
        let read = |x: &[f32]| {
            let clip = r.prepare(x, 600.0).unwrap();
            assert!(clip.is_readable());
            r.read(&clip, &[], "", None).unwrap().text
        };
        for (lo, hi) in [(500.0, 900.0), (475.0, 725.0), (500.0, 700.0)] {
            for sigma in [0.05, 0.002] {
                let x = levelled(&filtered(&audio("CQ TEST K1ABC", sigma), lo, hi));
                assert_eq!(read(&x), "CQ TEST K1ABC", "{lo} {hi} {sigma}");
            }
            let noise = levelled(&filtered(&cw_testkit::noise(0.1, 64_000, 9), lo, hi));
            assert_eq!(read(&noise), "", "{lo} {hi}");
        }
        // behind 100 Hz nothing is read
        let x = levelled(&filtered(&audio("CQ TEST K1ABC", 0.05), 550.0, 650.0));
        let clip = r.prepare(&x, 600.0).unwrap();
        assert!(!clip.is_readable());
        assert_eq!(r.read(&clip, &[], "", None).unwrap(), Reading::default());
    }

    /// The sound of a text at 24 WPM with a pause of `pause_s` before it and after it, as a receiver with this filter gives it.
    fn received(text: &str, pause_s: f64, noise: (f64, u64), [lo, hi]: [f64; 2]) -> Vec<f32> {
        let pause = vec![false; (pause_s * FB) as usize - 500];
        let key = [&pause[..], &keyed(text, 25).0, &pause].concat();
        levelled(&filtered(&sound(&key, noise.0, noise.1), lo, hi))
    }

    #[test]
    fn a_strong_station_keeps_its_short_first_mark() {
        let r = reader(SecondConfig::default(), &[]);
        for seed in 401..406 {
            let x = received("E5NW TEST", 2.0, (0.005, seed), [475.0, 725.0]);
            let clip = r.prepare(&x, 600.0).unwrap();
            let text = r.read(&clip, &[], "", None).unwrap().text;
            assert_eq!(text, "E5NW TEST", "{seed}");
            // the dot lasts from 2 s to 2.05 s: its second half and the silence after it have the same noise, far below that of the pause
            let Noise::Behind(v) = &clip.noise else {
                panic!("no filter");
            };
            let [pause, dot, silence] = [800..990, 1013..1025, 1030..1090].map(|r| mean_db(&v[r]));
            assert!(
                pause > dot + 12.0 && dot < silence + 6.0,
                "{pause} {dot} {silence}"
            );
        }
    }

    #[test]
    fn what_the_loud_noise_of_a_pause_has_written_is_dropped() {
        let r = reader(SecondConfig::default(), &[]);
        for filter in [[475.0, 725.0], [500.0, 700.0]] {
            for sigma in [0.02, 0.01] {
                let x = received("CQ TEST K1ABC", 3.0, (sigma, 314), filter);
                let clip = r.prepare(&x, 600.0).unwrap();
                let text = r.read(&clip, &[], "", None).unwrap().text;
                assert_eq!(text, "CQ TEST K1ABC", "{filter:?} {sigma}");
            }
        }
    }

    #[test]
    fn the_noise_before_a_callsign_is_not_the_start_of_another_one() {
        // the network writes "E5NW", each sign when the next one begins, and hears any sign easily in the noise before it
        let (text, frames) = ("E5NW", [63, 101, 126, 163]);
        let out: Vec<(usize, &str)> = (frames.into_iter().zip(0..))
            .map(|(frame, i)| (frame, &text[i..=i]))
            .collect();
        let mut rows = network(400, &out, 0.999);
        for row in rows.chunks_mut(VOCAB).take(62) {
            row.fill(-6.0);
            row[usize::from(BLANK)] = -0.13;
        }
        let read = |x: &[f32], cut: f64| {
            let cfg = SecondConfig {
                cut,
                ..SecondConfig::default()
            };
            let r = reader(cfg, &["AE5NW"]);
            let clip = r.prepare(x, 600.0).unwrap();
            r.read(&clip, &rows, "", None).unwrap().text
        };
        let flat = audio(text, 0.02);
        let behind = levelled(&filtered(&flat, 475.0, 725.0));
        // a lost start that costs so much needs the voice of the network
        assert_eq!(read(&flat, 16.0), "AE5NW");
        assert_eq!(read(&behind, 16.0), "E5NW");
        assert_eq!(read(&behind, 4.6), "AE5NW");
    }

    #[test]
    fn a_channel_of_silence_has_the_least_noise() {
        let banks = Banks::new(15.0);
        for n in [1, 40, 2000] {
            let v = noise_behind(&rotate(&vec![Cx::default(); n], |_| 1.0), &banks).unwrap();
            assert_eq!(v, vec![LEAST_NOISE; n]);
        }
        assert!(noise_behind(&[], &banks).is_some_and(|v| v.is_empty()));
    }
}
