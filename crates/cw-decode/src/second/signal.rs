//! The channel around the tone of a station: baseband, noise, tone offset, filters (SPEC §35, "Kanał").

use cw_core::consts::{BB_DECIM, FS, FS_BB};
use std::f64::consts::PI;

/// Samples of the channel per second.
pub(super) const FB: f64 = FS_BB as f64;
/// Samples between two frames of spectra, levels and output of the network (16 ms).
pub(super) const HOP: usize = 8;
/// The least noise power: that of digital silence.
pub(super) const LEAST_NOISE: f64 = 1e-14;

/// A complex sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Cx {
    pub re: f64,
    pub im: f64,
}

/// The largest value, 0 when there is none.
pub(super) fn largest(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |top, x| if *x > top { *x } else { top })
}

/// `sin(pi x) / (pi x)`.
pub(super) fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// The real and imaginary parts of a signal with `margin` zeros on either side, for a filter.
struct Parts {
    margin: usize,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Parts {
    fn new(n: usize, margin: usize) -> Parts {
        Parts {
            margin,
            re: vec![0.0; n + 2 * margin],
            im: vec![0.0; n + 2 * margin],
        }
    }

    /// The signal through a filter with `margin` taps on either side of the middle one, at every `step`-th sample.
    fn filtered(&self, h: &[f32], step: usize) -> Vec<Cx> {
        let n = self.re.len() - 2 * self.margin;
        (0..n.div_ceil(step))
            .map(|k| {
                let part = k * step..k * step + h.len();
                Cx {
                    re: f64::from(dot(&self.re[part.clone()], h)),
                    im: f64::from(dot(&self.im[part], h)),
                }
            })
            .collect()
    }
}

/// The sum of the products.
#[inline]
pub(super) fn dot(x: &[f32], y: &[f32]) -> f32 {
    const N: usize = 8;
    let ((x, x_rest), (y, y_rest)) = (x.as_chunks::<N>(), y.as_chunks::<N>());
    let mut sum = [0f32; N];
    for (x, y) in x.iter().zip(y) {
        for j in 0..N {
            sum[j] += x[j] * y[j];
        }
    }
    let rest: f32 = x_rest.iter().zip(y_rest).map(|(x, y)| x * y).sum();
    sum.iter().sum::<f32>() + rest
}

/// The channel of ±200 Hz around `tone_hz` from audio at 8 kHz, 500 samples a second, without delay. A sample that is no number
/// counts as silence.
pub(super) fn baseband(audio: &[f32], tone_hz: f64) -> Vec<Cx> {
    const HALF: usize = 128;
    /// Samples for which the tone is turned on from an exact phase.
    const BLOCK: usize = 64;
    let fc = 200.0 / f64::from(FS);
    let h: Vec<f64> = (0..=2 * HALF)
        .map(|j| {
            let window = 0.54 - 0.46 * (PI * j as f64 / HALF as f64).cos();
            sinc(2.0 * fc * (j as f64 - HALF as f64)) * window
        })
        .collect();
    let sum: f64 = h.iter().sum();
    let h: Vec<f32> = h.iter().map(|h| (h / sum) as f32).collect();
    let turned = |n: usize| {
        let (s, c) = (2.0 * PI * ((tone_hz * n as f64 / f64::from(FS)) % 1.0)).sin_cos();
        (c as f32, -s as f32)
    };
    let within: [(f32, f32); BLOCK] = std::array::from_fn(turned);
    let mut mixed = Parts::new(audio.len(), HALF);
    let out = mixed.re[HALF..].chunks_mut(BLOCK);
    let out = out.zip(mixed.im[HALF..].chunks_mut(BLOCK));
    for (k, (audio, (re, im))) in audio.chunks(BLOCK).zip(out).enumerate() {
        let (c, s) = turned(k * BLOCK);
        for (((x, t), re), im) in audio.iter().zip(&within).zip(re).zip(im) {
            let x = if x.is_finite() { *x } else { 0.0 };
            *re = x * (c * t.0 - s * t.1);
            *im = x * (c * t.1 + s * t.0);
        }
    }
    mixed.filtered(&h, BB_DECIM)
}

/// Tones in a [`Bank`] that are counted together.
const LANES: usize = 8;

/// Powers at a row of tones in a Hann window: white noise of variance v gives v, a tone of amplitude 1 gives 2 n / 3 for a window of
/// n samples.
pub(super) struct Bank {
    /// Half of the window (samples).
    half: usize,
    /// The window times the cosines and times the sines, for every group of tones and every sample of the second half.
    table: Vec<[[f32; LANES]; 2]>,
    /// Sum of the squares of the window.
    squares: f32,
}

impl Bank {
    /// `n` = length of the window (samples, an even number), `tones` in Hz.
    pub fn new(n: usize, tones: &[f64]) -> Bank {
        let window = |m: usize| 0.5 + 0.5 * (PI * (2 * m + 1) as f64 / n as f64).cos();
        let half = n / 2;
        let table = tones
            .chunks(LANES)
            .flat_map(|part| (0..half).map(move |m| (part, m)))
            .map(|(part, m)| {
                let mut x = [[0f32; LANES]; 2];
                for (j, f) in part.iter().enumerate() {
                    let (s, c) = (2.0 * PI * f * (m as f64 + 0.5) / FB).sin_cos();
                    (x[0][j], x[1][j]) = ((window(m) * c) as f32, (window(m) * s) as f32);
                }
                x
            })
            .collect();
        Bank {
            half,
            table,
            squares: (0..half).map(|m| 2.0 * window(m).powi(2)).sum::<f64>() as f32,
        }
    }

    /// The powers in the window around sample `c`: `out(k, at the tone k, at its negative)` for every tone (and for zeros that
    /// fill up the last group).
    #[inline]
    pub fn power(&self, b: &[Cx], c: usize, out: impl FnMut(usize, f32, f32)) {
        self.power_within::<128>(b, c, out);
    }

    /// [`Bank::power`] for windows of up to twice `HALF` samples: that many are set to zero every time, so no more than it takes.
    #[inline]
    pub fn power_within<const HALF: usize>(
        &self,
        b: &[Cx],
        c: usize,
        mut out: impl FnMut(usize, f32, f32),
    ) {
        // samples at the same distance from the middle have the same cosine and opposite sines
        let mut z = [[0f32; 4]; HALF];
        let z = &mut z[..self.half];
        let both =
            |y: Cx, x: Cx| [y.re + x.re, y.im + x.im, y.re - x.re, y.im - x.im].map(|v| v as f32);
        let after = b.get(c..c + self.half);
        let before = c.checked_sub(self.half).and_then(|from| b.get(from..c));
        if let (Some(after), Some(before)) = (after, before) {
            for ((z, y), x) in z.iter_mut().zip(after).zip(before.iter().rev()) {
                *z = both(*y, *x);
            }
        } else {
            for (m, z) in z.iter_mut().enumerate() {
                let y = b.get(c + m).copied().unwrap_or_default();
                let x = (c.checked_sub(m + 1)).and_then(|i| b.get(i)).copied();
                *z = both(y, x.unwrap_or_default());
            }
        }
        for (group, table) in self.table.chunks_exact(self.half).enumerate() {
            let sum = sums(z, table);
            for j in 0..LANES {
                let [a, b, c, d] = [sum[0][j], sum[1][j], sum[2][j], sum[3][j]];
                let plus = (a + d) * (a + d) + (b - c) * (b - c);
                let minus = (a - d) * (a - d) + (b + c) * (b + c);
                out(group * LANES + j, plus / self.squares, minus / self.squares);
            }
        }
    }
}

/// The sums of [`Bank::power`] for one group of tones; a function of its own, because the compiler then takes the tones together.
#[inline(never)]
fn sums(z: &[[f32; 4]], table: &[[[f32; LANES]; 2]]) -> [[f32; LANES]; 4] {
    let mut sum = [[0f32; LANES]; 4];
    for ([re, im, d_re, d_im], [cos, sin]) in z.iter().zip(table) {
        for j in 0..LANES {
            sum[0][j] += cos[j] * re;
            sum[1][j] += cos[j] * im;
            sum[2][j] += sin[j] * d_re;
            sum[3][j] += sin[j] * d_im;
        }
    }
    sum
}

/// The tables for all windows of the channel.
pub(super) struct Banks {
    /// For [`noise_level`], [`noise_track`], [`tone_offset`].
    level: Bank,
    track: Bank,
    offset: Bank,
    /// Tones of `offset`: this many steps of [`OFFSET_STEP`] on either side.
    search: usize,
}

/// Step of the search for the tone (Hz).
const OFFSET_STEP: f64 = 0.5;
/// Tones for the noise level on either side.
const LEVEL_TONES: usize = 18;

impl Banks {
    /// `search` = range in which the tone is looked for (Hz, on either side).
    pub fn new(search: f64) -> Banks {
        let row = |n: usize, f: &dyn Fn(usize) -> f64| (0..n).map(f).collect::<Vec<f64>>();
        let search = (search / OFFSET_STEP) as usize;
        Banks {
            level: Bank::new(64, &row(LEVEL_TONES, &|k| (k + 5) as f64 * 7.8125)),
            track: Bank::new(16, &row(4, &|k| (k + 3) as f64 * 31.25)),
            offset: Bank::new(256, &row(search + 1, &|k| k as f64 * OFFSET_STEP)),
            search,
        }
    }
}

/// The channel with the tone offset `f(sample)` (Hz) removed.
pub(super) fn rotate(b: &[Cx], f: impl Fn(usize) -> f64) -> Vec<Cx> {
    let mut turns = 0f64;
    b.iter()
        .enumerate()
        .map(|(i, z)| {
            let (s, c) = (-2.0 * PI * turns).sin_cos();
            turns = (turns + f(i) / FB) % 1.0;
            Cx {
                re: z.re * c - z.im * s,
                im: z.re * s + z.im * c,
            }
        })
        .collect()
}

/// Low-pass filter with the edge `fc` Hz, without delay (101 taps, Hamming window).
pub(super) fn low_pass(b: &[Cx], fc: f64) -> Vec<Cx> {
    const HALF: usize = 50;
    let h: Vec<f32> = (0..=2 * HALF)
        .map(|k| {
            let j = k as f64 - HALF as f64;
            let window = 0.54 + 0.46 * (PI * j / HALF as f64).cos();
            (2.0 * fc / FB * sinc(2.0 * fc / FB * j) * window) as f32
        })
        .collect();
    let mut x = Parts::new(b.len(), HALF);
    for (i, z) in b.iter().enumerate() {
        (x.re[HALF + i], x.im[HALF + i]) = (z.re as f32, z.im as f32);
    }
    x.filtered(&h, 1)
}

/// Mean of the samples within `r` of every sample.
pub(super) fn moving_mean(b: &[Cx], r: usize) -> Vec<Cx> {
    let mut sum = vec![Cx::default(); b.len() + 1];
    for (i, z) in b.iter().enumerate() {
        sum[i + 1] = Cx {
            re: sum[i].re + z.re,
            im: sum[i].im + z.im,
        };
    }
    (0..b.len())
        .map(|i| {
            let (a, e) = (i.saturating_sub(r), (i + r + 1).min(b.len()));
            let n = (e - a) as f64;
            Cx {
                re: (sum[e].re - sum[a].re) / n,
                im: (sum[e].im - sum[a].im) / n,
            }
        })
        .collect()
}

/// Samples from one window of [`noise_level`] and [`near_powers`] to the next.
pub(super) const LEVEL_STEP: usize = 32;
/// Tones near the one of the station: 39 to 62 Hz above it and below.
pub(super) const NEAR: usize = 8;

/// The powers at these tones, for every window.
pub(super) fn near_powers(b: &[Cx], banks: &Banks) -> Vec<[f64; NEAR]> {
    (1..=b.len() / LEVEL_STEP)
        .map(|i| {
            let mut p = [0f64; NEAR];
            banks.level.power(b, i * LEVEL_STEP, |k, plus, minus| {
                if k < NEAR / 2 {
                    (p[k], p[k + NEAR / 2]) = (f64::from(plus), f64::from(minus));
                }
            });
            p
        })
        .collect()
}

/// The guards beside the channel: 93.75, 125, 156.25 and 187.5 Hz above the tone, then below it.
pub(super) const GUARDS: usize = 8;
/// Samples from one of their windows to the next.
pub(super) const GUARD_STEP: usize = 4;

/// The powers at the guards, for every window.
pub(super) fn guard_powers(b: &[Cx], banks: &Banks) -> Vec<[f64; GUARDS]> {
    (0..b.len().div_ceil(GUARD_STEP))
        .map(|i| {
            let mut p = [0f64; GUARDS];
            let centre = i * GUARD_STEP + GUARD_STEP / 2;
            banks.track.power(b, centre, |k, plus, minus| {
                if k < GUARDS / 2 {
                    (p[k], p[k + GUARDS / 2]) = (f64::from(plus), f64::from(minus));
                }
            });
            p
        })
        .collect()
}

/// Noise variance of a sample: the 30th percentile in time of the power 39 to 172 Hz away, the median over the frequencies.
/// Digital silence (a receiver that is muted) is no noise and does not count.
pub(super) fn noise_level(b: &[Cx], banks: &Banks) -> f64 {
    /// The 30th percentile of an exponential distribution of mean 1.
    const QUANTILE: f64 = 0.3567;
    let windows = b.len() / LEVEL_STEP;
    if windows == 0 {
        return LEAST_NOISE;
    }
    // a row over time for every tone, above and below ours
    let mut p = vec![0f32; 2 * LEVEL_TONES * windows];
    for i in 0..windows {
        banks
            .level
            .power(b, (i + 1) * LEVEL_STEP, |k, plus, minus| {
                if k < LEVEL_TONES {
                    (p[2 * k * windows + i], p[(2 * k + 1) * windows + i]) = (plus, minus);
                }
            });
    }
    let mut levels: Vec<f64> = p
        .chunks_exact_mut(windows)
        .map(|p| {
            let silent = p.iter().filter(|x| f64::from(**x) <= LEAST_NOISE).count();
            let nth = silent + (0.3 * (windows - silent).saturating_sub(1) as f64) as usize;
            let (_, x, _) = p.select_nth_unstable_by(nth.min(windows - 1), f32::total_cmp);
            f64::from(*x) / QUANTILE
        })
        .collect();
    levels.sort_by(f64::total_cmp);
    levels[levels.len() / 2].max(LEAST_NOISE)
}

/// Noise variance of every sample: a slow level (0.3 s; low among eight frequencies beside the channel, so that a few keyed
/// neighbours do not count), raised at once where nearly all of them rise together (an impulse). `v0` = [`noise_level`].
pub(super) fn noise_track(b: &[Cx], v0: f64, banks: &Banks) -> Vec<f64> {
    let p = guard_powers(b, banks);
    let n = p.len();
    let mut sums = vec![[0f64; GUARDS]; n + 1];
    for i in 0..n {
        for k in 0..GUARDS {
            // impulses are handled below, not here
            sums[i + 1][k] = sums[i][k] + p[i][k].min(8.0 * v0);
        }
    }
    let half = (0.15 * FB / GUARD_STEP as f64) as usize;
    let mut out = Vec::with_capacity(n * GUARD_STEP);
    for (i, now) in p.iter().enumerate() {
        let (a, e) = (i.saturating_sub(half), (i + half + 1).min(n));
        let mut mean = [0f64; GUARDS];
        for k in 0..GUARDS {
            mean[k] = (sums[e][k] - sums[a][k]) / (e - a) as f64;
        }
        mean.sort_by(f64::total_cmp);
        let slow = ((mean[2] + mean[3]) / 2.0 * 1.05).clamp(0.1 * v0, 8.0 * v0);
        let mut now = *now;
        now.sort_by(f64::total_cmp);
        // the second smallest of eight exponential values has 1/8 + 1/7 of their mean
        let sudden = now[1] / (1.0 / 8.0 + 1.0 / 7.0);
        let level = if sudden > 4.0 * slow { sudden } else { slow };
        out.extend([level; GUARD_STEP]);
    }
    out.truncate(b.len());
    out
}

/// Tone offset (Hz, within the range of `banks`): the peak of the sum of the squared power, which favours frames with the key down.
pub(super) fn tone_offset(b: &[Cx], banks: &Banks) -> f64 {
    const STEP: f64 = OFFSET_STEP;
    let middle = banks.search;
    let mut sums = vec![0f64; 2 * middle + 1];
    for i in 0..b.len() / 64 {
        banks.offset.power(b, i * 64 + 64, |k, plus, minus| {
            if k <= middle {
                sums[middle - k] += f64::from(minus).powi(2);
                if k > 0 {
                    sums[middle + k] += f64::from(plus).powi(2);
                }
            }
        });
    }
    let sums: Vec<(f64, f64)> = sums
        .iter()
        .enumerate()
        .map(|(k, sum)| ((k as f64 - middle as f64) * STEP, *sum))
        .collect();
    let mut best = 0;
    for (i, x) in sums.iter().enumerate() {
        if x.1 > sums[best].1 {
            best = i;
        }
    }
    let (f, top) = sums[best];
    if top <= 0.0 {
        return 0.0;
    }
    if best > 0 && best + 1 < sums.len() {
        let (x, c, y) = (sums[best - 1].1.ln(), top.ln(), sums[best + 1].1.ln());
        let den = x - 2.0 * c + y;
        // powers too small for a number have no parabola
        if den.is_finite() && den.abs() > 1e-12 {
            return f + STEP * (0.5 * (x - y) / den).clamp(-1.0, 1.0);
        }
    }
    f
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A tone of amplitude 1 at `f` Hz in the channel.
    pub fn tone(f: f64, i: usize) -> Cx {
        let (s, c) = (2.0 * PI * f * i as f64 / FB).sin_cos();
        Cx { re: c, im: s }
    }

    /// White noise of the given standard deviation per component.
    pub fn noise(sigma: f64, n: usize, seed: u64) -> Vec<Cx> {
        let x = cw_testkit::noise(sigma, 2 * n, seed);
        let (pairs, _) = x.as_chunks::<2>();
        pairs
            .iter()
            .map(|[re, im]| Cx {
                re: f64::from(*re),
                im: f64::from(*im),
            })
            .collect()
    }

    #[test]
    fn the_powers_are_the_plain_sums_to_the_last_bit() {
        let b = noise(0.3, 700, 11);
        let tones: Vec<f64> = (0..13).map(|k| 2.5 * k as f64).collect();
        for n in [64, 256] {
            let (bank, half) = (Bank::new(n, &tones), n / 2);
            // windows that begin before the clip, lie in it, and end after it
            for c in [0, 1, half - 1, half, 300, 700 - half, 701 - half, 699, 900] {
                let at = |i: Option<usize>| i.and_then(|i| b.get(i)).copied().unwrap_or_default();
                let mut got = Vec::new();
                bank.power(&b, c, |k, plus, minus| got.push((k, plus, minus)));
                assert_eq!(got.len(), 16);
                for (k, plus, minus) in got {
                    let mut sum = [0f32; 4];
                    for m in 0..half {
                        let (y, x) = (at(Some(c + m)), at(c.checked_sub(m + 1)));
                        let [cos, sin] = bank.table[k / LANES * half + m].map(|t| t[k % LANES]);
                        sum[0] += cos * (y.re + x.re) as f32;
                        sum[1] += cos * (y.im + x.im) as f32;
                        sum[2] += sin * (y.re - x.re) as f32;
                        sum[3] += sin * (y.im - x.im) as f32;
                    }
                    let [p, q, r, s] = sum;
                    let want = [
                        (p + s) * (p + s) + (q - r) * (q - r),
                        (p - s) * (p - s) + (q + r) * (q + r),
                    ];
                    let want = want.map(|x| (x / bank.squares).to_bits());
                    assert_eq!([plus, minus].map(f32::to_bits), want, "{n}, {c}, {k}");
                }
            }
        }
    }

    #[test]
    fn a_tone_in_the_audio_stands_still_in_the_channel() {
        let audio = cw_testkit::tone(605.0, 0.5, 16_000);
        let b = baseband(&audio, 600.0);
        assert_eq!(b.len(), 1000);
        // half of the amplitude goes to the negative frequency
        for z in &b[20..980] {
            assert!(((z.re * z.re + z.im * z.im).sqrt() - 0.25).abs() < 1e-3);
        }
        assert!((tone_offset(&b, &Banks::new(15.0)) - 5.0).abs() < 0.02);
        let still = rotate(&b, |_| 5.0);
        assert!((still[100].re - still[900].re).abs() < 1e-3);
        // broken samples are silence
        let mut broken = audio.clone();
        (broken[8000], broken[8001]) = (f32::NAN, f32::INFINITY);
        assert!(baseband(&broken, 600.0)
            .iter()
            .all(|z| z.re.is_finite() && z.im.is_finite()));
        assert!(baseband(&[], 600.0).is_empty());
        // the squared power of a tone so faint is 0 at some offsets
        for a in [1e-20, 1e-22, 5e-24, 1e-26] {
            let faint: Vec<Cx> = b
                .iter()
                .map(|z| Cx {
                    re: a * z.re,
                    im: a * z.im,
                })
                .collect();
            assert!(tone_offset(&faint, &Banks::new(15.0)).abs() <= 15.0, "{a}");
        }
    }

    #[test]
    fn the_power_of_noise_and_of_a_tone_are_as_defined() {
        let banks = Banks::new(15.0);
        // the powers at 20, 60 and -20 Hz of a tone of 20 Hz, in the middle and at the edge of the signal
        let b: Vec<Cx> = (0..200).map(|i| tone(20.0, i)).collect();
        let power = |c: usize| {
            let mut p = Vec::new();
            Bank::new(64, &[20.0, 60.0]).power(&b, c, |k, plus, minus| p.push((k, plus, minus)));
            (p[0].1, p[1].1, p[0].2)
        };
        let (own, far, below) = power(100);
        assert!((own - 2.0 * 64.0 / 3.0).abs() < 1e-3 && far < 0.1 && below < 0.1);
        assert!((power(0).0 / own - 0.25).abs() < 0.01 && power(1000).0 == 0.0);
        let b = noise(0.1, 60_000, 1);
        let v = noise_level(&b, &banks);
        assert!((v / 0.02 - 1.0).abs() < 0.05, "{v}");
        let track = noise_track(&b, v, &banks);
        let mean = track.iter().sum::<f64>() / track.len() as f64;
        assert!(track.len() == b.len() && (mean / 0.02 - 1.0).abs() < 0.15);
        // where the receiver is muted there is no noise to measure, however long that lasts
        for muted in [0.4, 0.95] {
            let mut b = b.clone();
            let n = (muted * b.len() as f64) as usize;
            b[1000..1000 + n].fill(Cx::default());
            let v = noise_level(&b, &banks);
            assert!((v / 0.02 - 1.0).abs() < 0.15, "{muted}: {v}");
            assert!(noise_track(&b, v, &banks).iter().all(|x| *x > 0.09 * v));
        }
        // digital silence has a level, too
        let silence = vec![Cx::default(); 1000];
        for b in [&silence[..], &[]] {
            assert!((noise_level(b, &banks) / LEAST_NOISE - 1.0).abs() < 1e-9);
        }
        assert!(tone_offset(&silence, &banks).abs() < 1e-9);
        assert!(noise_track(&[], 1.0, &banks).is_empty());
    }

    #[test]
    fn the_filter_takes_every_step_and_counts_the_end_as_silence() {
        for n in [0, 1, 7, 8, 9, 100] {
            let mut x = Parts::new(n, 2);
            for i in 0..n {
                (x.re[2 + i], x.im[2 + i]) = (i as f32, 1.0);
            }
            let y = x.filtered(&[0.0, 0.0, 1.0, 0.0, 1.0], 3);
            assert_eq!(y.len(), n.div_ceil(3));
            for (k, y) in y.iter().enumerate() {
                let next = if 3 * k + 2 < n { 3 * k + 2 } else { 0 };
                assert!((y.re - (3 * k + next) as f64).abs() < 1e-6);
                assert!((y.im - if next > 0 { 2.0 } else { 1.0 }).abs() < 1e-6);
            }
        }
        // a sum over any number of values
        let x: Vec<f32> = (0..37).map(|k| k as f32).collect();
        for n in 0..x.len() {
            let sum = x[..n].iter().map(|x| x * x).sum::<f32>();
            assert!((dot(&x[..n], &x[..n]) - sum).abs() < 1e-3, "{n}");
        }
    }

    #[test]
    fn an_impulse_raises_the_noise_at_once() {
        let mut b = noise(0.1, 2000, 2);
        b[1000] = Cx { re: 5.0, im: 0.0 };
        let banks = Banks::new(15.0);
        let v = noise_track(&b, noise_level(&b, &banks), &banks);
        assert!(v[1000] > 20.0 * v[950] && v[1000] > 20.0 * v[1050]);
    }

    #[test]
    fn the_filters_keep_the_middle_and_have_no_delay() {
        let b: Vec<Cx> = (0..1000).map(|i| tone(10.0, i)).collect();
        let y = low_pass(&b, 50.0);
        assert!((y[500].re - b[500].re).abs() < 0.01 && (y[500].im - b[500].im).abs() < 0.01);
        let far: Vec<Cx> = (0..1000).map(|i| tone(80.0, i)).collect();
        assert!(low_pass(&far, 50.0)[500].re.abs() < 0.01);
        // the mean over whole periods of a tone is nothing, that of a constant is the constant
        let y = moving_mean(&far, 12);
        assert!(y[500].re.abs() < 0.01);
        let y = moving_mean(&[Cx { re: 2.0, im: 1.0 }; 5], 2);
        assert!(y
            .iter()
            .all(|z| (z.re - 2.0).abs() < 1e-12 && (z.im - 1.0).abs() < 1e-12));
    }
}
