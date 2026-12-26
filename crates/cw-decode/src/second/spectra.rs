//! Tones in the channel: carriers are taken out, the tone of the station is followed, stronger tones nearby count as noise
//! (SPEC §35, "Kanał").

use super::batch::{ln_i0_f64, ln_near};
use super::config::SecondConfig;
use super::level::local_level;
use super::signal::{largest, moving_mean, rotate, sinc, Bank, Cx, FB, HOP};
use std::ops::Range;

/// Grid of the tone offsets (Hz) and its points on either side of the middle (±75 Hz).
const STEP: f64 = 0.5;
const HALF: usize = 150;
const POINTS: usize = 2 * HALF + 1;
/// Length of the window (samples), and the power of a tone of amplitude 1 in it.
const LEN: usize = 64;
const GAIN: f64 = LEN as f64 * 2.0 / 3.0;
/// Frames in which a tone without keying is steady (2 s), and between two looks.
const SPAN: usize = 125;
const NEXT: usize = SPAN / 2;
/// A steady tone does not fall below this share of its power.
const STEADY: f32 = 0.35;

/// Grid points between two tones that are measured: the power between them follows from theirs, as the window is short.
const COARSE: usize = 5;
/// Measured tones that a value is made of, and those beyond the grid on either side: the grid may move by 17.5 Hz.
const TAPS: usize = 8;
const BEYOND: usize = 7 + TAPS / 2;
/// Measured tones on either side of the middle.
const SIDE: usize = HALF / COARSE + BEYOND;
const TONES: usize = 2 * SIDE + 1;

/// The tables for the spectra.
pub(super) fn tones() -> Bank {
    let grid: Vec<f64> = (0..=SIDE).map(|k| (k * COARSE) as f64 * STEP).collect();
    Bank::new(LEN, &grid)
}

/// Power of the channel in windows of 128 ms every 16 ms at tones 2.5 Hz apart.
#[derive(Clone, Debug)]
pub(super) struct Tones {
    samples: usize,
    p: Vec<[f32; TONES]>,
}

impl Tones {
    pub fn new(b: &[Cx], tones: &Bank) -> Tones {
        let p = (0..b.len().div_ceil(HOP))
            .map(|i| {
                let mut p = [0f32; TONES];
                tones.power(b, i * HOP, |k, plus, minus| {
                    if k <= SIDE {
                        (p[SIDE + k], p[SIDE - k]) = (plus, minus);
                    }
                });
                p
            })
            .collect();
        Tones {
            samples: b.len(),
            p,
        }
    }

    /// The spectra on the grid around the offset `f` (Hz, at most 17 on either side).
    pub fn around(&self, f: f64) -> Spectra {
        // the place of the first grid point among the measured tones
        let x = f / STEP / COARSE as f64 + (SIDE - HALF / COARSE) as f64;
        // the grid points with the same distance to the next measured tone
        let parts: [(usize, [f32; TAPS]); COARSE] = std::array::from_fn(|r| {
            let x = x + r as f64 / COARSE as f64;
            let below = x.floor();
            (below as usize - (TAPS / 2 - 1), kernel(x - below))
        });
        let frames = self.p.len();
        let mut p = vec![0f32; frames * POINTS];
        const ROW: usize = POINTS / COARSE + 1;
        for (c, p) in self.p.iter().zip(p.as_chunks_mut::<POINTS>().0) {
            for (r, (first, h)) in parts.iter().enumerate() {
                let mut sum = [0f32; ROW];
                for (h, c) in h.iter().zip(c[*first..].windows(ROW)) {
                    for (sum, c) in sum.iter_mut().zip(c) {
                        *sum += h * c;
                    }
                }
                for (p, sum) in p[r..].iter_mut().step_by(COARSE).zip(sum) {
                    *p = if sum > 0.0 { sum } else { 0.0 };
                }
            }
        }
        Spectra {
            samples: self.samples,
            frames,
            p,
        }
    }
}

/// The weights of the measured tones for a value `x` (0..1) of their distance above the one before it.
fn kernel(x: f64) -> [f32; TAPS] {
    const BETA: f64 = 8.0;
    let half = (TAPS / 2) as f64;
    let h: [f64; TAPS] = std::array::from_fn(|t| {
        let t = t as f64 - (half - 1.0) - x;
        let window = (1.0 - (t / half).powi(2)).max(0.0).sqrt();
        sinc(t) * ln_i0_f64(BETA * window).exp()
    });
    let sum: f64 = h.iter().sum();
    h.map(|h| (h / sum) as f32)
}

/// Power of the channel in windows of 128 ms every 16 ms on the grid of tone offsets.
pub(super) struct Spectra {
    samples: usize,
    frames: usize,
    p: Vec<f32>,
}

impl Spectra {
    /// The powers of a frame.
    fn frame(&self, i: usize) -> &[f32] {
        &self.p[i * POINTS..(i + 1) * POINTS]
    }

    /// The offset (in steps) of the peak near the grid point `k` of the power summed over some frames, from the parabola
    /// through its neighbours.
    fn peak(&self, frames: Range<usize>, k: usize) -> f64 {
        if k == 0 || k + 1 >= POINTS {
            return 0.0;
        }
        let sum = |j: usize| -> f64 { frames.clone().map(|i| f64::from(self.frame(i)[j])).sum() };
        let (x, c, y) = (sum(k - 1), sum(k), sum(k + 1));
        let den = x - 2.0 * c + y;
        if den < 0.0 {
            (0.5 * (x - y) / den).clamp(-0.5, 0.5)
        } else {
            0.0
        }
    }

    /// Offset of the tone (Hz) for every sample: the best path through the spectra in which a change of the tone costs
    /// `tone_jump`, so that it leaves the middle only for clear evidence. `v` = noise variance of every sample.
    pub fn path(&self, v: &[f64], cfg: &SecondConfig) -> Vec<f64> {
        /// The slope of a stronger tone is no tone: grid points on either side that are compared (16 Hz).
        const NEAR: usize = 32;
        const STATES: usize = POINTS - 2 * NEAR;
        const MIDDLE: usize = HALF - NEAR;
        let mut out = vec![0f64; self.samples];
        // the windows overlap
        let weight = (HOP as f64 / GAIN) as f32;
        // the same floor as for the marks: a strong signal is never exact
        let tops: Vec<f64> = (0..self.frames)
            .map(|i| f64::from(largest(&self.frame(i)[NEAR..NEAR + STATES])) / GAIN)
            .collect();
        let floor = local_level(&tops, 0.0);
        let cost = cfg.tone_jump as f32;
        let mut score = [-cost; STATES];
        score[MIDDLE] = 0.0;
        let best_of = |score: &[f32]| {
            (0..STATES)
                .max_by(|&x, &y| score[x].total_cmp(&score[y]))
                .unwrap_or(MIDDLE)
        };
        let mut from = vec![0u16; self.frames * STATES];
        let mut near = [0f32; STATES];
        for (i, from) in from.as_chunks_mut::<STATES>().0.iter_mut().enumerate() {
            let p = self.frame(i);
            largest_of(p, 2 * NEAR + 1, &mut near);
            let v = (1.0 / v[(i * HOP).min(v.len() - 1)].max(cfg.rho * floor[i])) as f32;
            let best = best_of(&score);
            // the best score loses nothing at the next frame, so the numbers stay small
            let top = score[best];
            let states = score.iter_mut().zip(from).zip(&p[NEAR..]).zip(&near);
            for (k, (((score, from), x), near)) in states.enumerate() {
                let s = x * v;
                let evidence = weight * (s - ln_near(if s > 1.0 { s } else { 1.0 }) - 2.5);
                let peak = s >= 1.0 && *x >= 0.5 * near && evidence > 0.0;
                let stay = *score - top;
                let jump = -cost > stay;
                *score = if jump { -cost } else { stay } + if peak { evidence } else { 0.0 };
                *from = if jump { best } else { k } as u16;
            }
        }
        let mut path = vec![MIDDLE; self.frames];
        let mut k = best_of(&score);
        for i in (0..self.frames).rev() {
            path[i] = k;
            k = usize::from(from[i * STATES + k]);
        }
        // the exact tone of every stretch: the peak of its summed power
        let mut a = 0;
        for part in path.chunk_by(|x, y| x == y) {
            let e = a + part.len();
            if part[0] != MIDDLE {
                let k = part[0] + NEAR;
                let f = (k as f64 - HALF as f64 + self.peak(a..e, k)) * STEP;
                out[a * HOP..(e * HOP).min(self.samples)].fill(f);
            }
            a = e;
        }
        out
    }

    /// The noise variance `v` with the share `qrm` of the power of another, stronger tone 10 to 75 Hz away: a mark on our tone
    /// must not be made of the edges and side lobes of that one. Stretches of the path `off` out of the range `tone_half` around
    /// the given tone or around the common one (`common` Hz from the given one) belong to other stations; there our tone is the
    /// common one again.
    pub fn other_tones(
        &self,
        v: &[f64],
        off: &mut [f64],
        common: f64,
        cfg: &SecondConfig,
    ) -> Vec<f64> {
        const OWN: usize = 8; // 4 Hz
        const GAP: usize = 20; // 10 Hz
        let theirs: Vec<bool> = off
            .iter_mut()
            .map(|o| {
                let x = *o != 0.0 && (*o + common).abs().max(o.abs()) > cfg.tone_half + 0.5;
                if x {
                    *o = 0.0;
                }
                x
            })
            .collect();
        let extra: Vec<f64> = (0..self.frames)
            .map(|i| {
                let (p, j) = (self.frame(i), i * HOP);
                let k = (HALF as f64 + off[j] / STEP).round() as usize;
                let ours = f64::from(largest(&p[k - OWN..=k + OWN]));
                let other = f64::from(largest(&p[..k - GAP]).max(largest(&p[k + GAP + 1..])));
                if (other > 1.5 * ours || theirs[j]) && other > 12.0 * v[j] {
                    cfg.qrm * other / GAIN
                } else {
                    0.0
                }
            })
            .collect();
        v.iter()
            .enumerate()
            .map(|(n, x)| {
                let i = n / HOP;
                x + extra[i.saturating_sub(4)..(i + 5).min(extra.len())]
                    .iter()
                    .copied()
                    .fold(0.0, f64::max)
            })
            .collect()
    }
}

/// The channel without its strongest `most` tones that are not keyed (carriers, somebody tuning): for 2 s their power does not
/// fall below a third of its height, while keying has a letter gap at least. Each is taken out from where it comes to where it
/// goes. `noise` = noise level of the channel. `None` when there is no such tone. The powers are those of what is left.
pub(super) fn without_carriers(
    b: &[Cx],
    most: usize,
    noise: f64,
    bank: &Bank,
) -> (Option<Vec<Cx>>, Tones) {
    let mut out: Option<Vec<Cx>> = None;
    let mut tones = Tones::new(b, bank);
    if b.len() < (SPAN + 1) * HOP {
        return (None, tones);
    }
    for _ in 0..most {
        let b = out.as_deref().unwrap_or(b);
        let sp = tones.around(0.0);
        // the last look ends with the clip
        let last = sp.frames - SPAN;
        let mut spans: Vec<usize> = (0..=last / NEXT).map(|i| i * NEXT).collect();
        if !last.is_multiple_of(NEXT) {
            spans.push(last);
        }
        let steady: Vec<Vec<f32>> = spans.iter().map(|&a| steady_tones(&sp, a, noise)).collect();
        let best = (0..spans.len())
            .flat_map(|i| (0..POINTS).map(move |k| (i, k)))
            .max_by(|x, y| steady[x.0][x.1].total_cmp(&steady[y.0][y.1]))
            .filter(|x| steady[x.0][x.1] > 0.0);
        let Some((i, k)) = best else {
            break;
        };
        let f = (k as f64 - HALF as f64 + sp.peak(spans[i]..spans[i] + SPAN, k)) * STEP;
        // it is taken out where it is steady, and before and after that as long as it is there
        let near = k.saturating_sub(3)..(k + 4).min(POINTS);
        let mut parts: Vec<Range<usize>> = Vec::new();
        for (s, &a) in steady.iter().zip(&spans) {
            let least = STEADY * largest(&s[near.clone()]);
            if least <= 0.0 {
                continue;
            }
            let there = |i: &usize| largest(&sp.frame(*i)[near.clone()]) > least;
            let from = (0..a).rev().take_while(there).last().unwrap_or(a);
            let to = a + SPAN + (a + SPAN..sp.frames).take_while(there).count();
            match parts.last_mut() {
                Some(p) if from <= p.end => *p = p.start.min(from)..p.end.max(to),
                _ => parts.push(from..to),
            }
        }
        let mut next = b.to_vec();
        for part in parts {
            let next = &mut next[part.start * HOP..(part.end * HOP).min(b.len())];
            let mean = moving_mean(&rotate(next, |_| f), (0.4 * FB) as usize);
            for (x, carrier) in next.iter_mut().zip(rotate(&mean, |_| -f)) {
                x.re -= carrier.re;
                x.im -= carrier.im;
            }
        }
        tones = Tones::new(&next, bank);
        out = Some(next);
    }
    (out, tones)
}

/// For every place the largest of the `w` values from it on; `x` has `w - 1` values more than `out`.
fn largest_of(x: &[f32], w: usize, out: &mut [f32]) {
    // the largest one from the start of a stretch of w values, and up to its end
    let mut up = x.to_vec();
    let mut down = x.to_vec();
    for i in 1..x.len() {
        if !i.is_multiple_of(w) {
            up[i] = up[i].max(up[i - 1]);
        }
        let i = x.len() - 1 - i;
        if !(i + 1).is_multiple_of(w) {
            down[i] = down[i].max(down[i + 1]);
        }
    }
    for ((out, down), up) in out.iter_mut().zip(&down).zip(&up[w - 1..]) {
        *out = down.max(*up);
    }
}

/// For every grid point the lowest power (the tenth part of the frames aside) of a tone that is steady in the span that starts
/// at the frame `a`, 0 when it is not.
fn steady_tones(sp: &Spectra, a: usize, noise: f64) -> Vec<f32> {
    const ASIDE: usize = SPAN / 10;
    let least = (10.0 * noise) as f32;
    // most grid points are often as low as the noise
    let mut low = [0u32; POINTS];
    for i in a..a + SPAN {
        for (n, p) in low.iter_mut().zip(sp.frame(i)) {
            *n += u32::from(*p <= least);
        }
    }
    let mut x = [0f32; SPAN];
    (0..POINTS)
        .map(|k| {
            if low[k] as usize > ASIDE {
                return 0.0;
            }
            for (i, x) in x.iter_mut().enumerate() {
                *x = sp.frame(a + i)[k];
            }
            x.sort_unstable_by(f32::total_cmp);
            let (low, high) = (x[ASIDE], x[SPAN - 1 - ASIDE]);
            if low > STEADY * high {
                low
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::signal::tests::{noise, tone};
    use super::super::signal::{noise_level, Banks};
    use super::*;

    fn spectra(b: &[Cx]) -> Spectra {
        Tones::new(b, &tones()).around(0.0)
    }

    /// Dots of 40 ms with letter gaps at `f` Hz, amplitude 0.3.
    fn keyed(f: f64, n: usize) -> Vec<Cx> {
        (0..n)
            .map(|i| {
                let on = (i / 20) % 10 < 7 && (i / 20) % 2 == 0;
                let z = tone(f, i);
                let a = if on { 0.3 } else { 0.0 };
                Cx {
                    re: a * z.re,
                    im: a * z.im,
                }
            })
            .collect()
    }

    fn sum(x: &[Cx], y: &[Cx]) -> Vec<Cx> {
        x.iter()
            .zip(y)
            .map(|(x, y)| Cx {
                re: x.re + y.re,
                im: x.im + y.im,
            })
            .collect()
    }

    #[test]
    fn a_tone_without_keying_is_taken_out() {
        // no whole number of looks fits into the clip
        let n = 4400;
        let ours = sum(&keyed(0.0, n), &noise(0.006, n, 3));
        let (bank, banks) = (tones(), Banks::new(15.0));
        // on all the time, or only from 1.4 s to 6.3 s
        for (on, limit) in [(0..n, 0.003), (700..3150, 0.003)] {
            let carrier: Vec<Cx> = (0..n)
                .map(|i| {
                    if on.contains(&i) {
                        tone(-37.3, i)
                    } else {
                        Cx::default()
                    }
                })
                .collect();
            let both = sum(&ours, &carrier);
            let (left, powers) = without_carriers(&both, 3, noise_level(&both, &banks), &bank);
            let left = left.unwrap();
            assert_eq!(powers.p, Tones::new(&left, &bank).p);
            let err = |x: &[Cx], at: Range<usize>| -> f64 {
                let len = at.len() as f64;
                x[at.clone()]
                    .iter()
                    .zip(&ours[at])
                    .map(|(a, b)| (a.re - b.re).powi(2) + (a.im - b.im).powi(2))
                    .sum::<f64>()
                    / len
            };
            assert!((err(&both, on.clone()) - 1.0).abs() < 1e-9);
            assert!(err(&left, 0..n) < limit, "{on:?} {}", err(&left, 0..n));
            // also at its ends, but for one step between two spectra
            for at in [on.start..on.start + 100, on.end - 100..on.end] {
                let off = err(&left, at.clone());
                assert!(off < HOP as f64 / 100.0, "{at:?} {off}");
            }
        }
        // keying is no carrier, and a clip shorter than the look at it is left alone
        let both = sum(&ours, &(0..n).map(|i| tone(-37.3, i)).collect::<Vec<_>>());
        let none =
            |b: &[Cx], most: usize, noise: f64| without_carriers(b, most, noise, &bank).0.is_none();
        assert!(none(&ours, 3, noise_level(&ours, &banks)));
        assert!(none(&both[..900], 3, 1e-4) && none(&both, 0, 1e-4) && none(&[], 3, 1e-4));
    }

    #[test]
    fn the_powers_between_the_measured_tones_follow_from_them() {
        let b = sum(&keyed(3.2, 2000), &noise(0.05, 2000, 9));
        let measured = Tones::new(&b, &tones());
        for offset in [0.0, 8.7, -13.1, 17.0, -17.0] {
            let sp = measured.around(offset);
            for (k, frame) in [(0, 40), (77, 90), (150, 91), (151, 120), (300, 200)] {
                let f = (k as f64 - HALF as f64) * STEP + offset;
                let mut exact = 0.0;
                Bank::new(LEN, &[f.abs()]).power(&b, frame * HOP, |j, plus, minus| {
                    if j == 0 {
                        exact = if f < 0.0 { minus } else { plus };
                    }
                });
                let near = sp.frame(frame)[k];
                assert!(
                    (near - exact).abs() < 2e-3 * exact + 1e-4,
                    "{f} {near} {exact}"
                );
            }
        }
    }

    #[test]
    fn the_largest_in_a_window_is_found() {
        let x: Vec<f32> = (0..60).map(|k| ((k * 37) % 23) as f32).collect();
        for w in [1, 2, 7, 13] {
            let mut out = vec![0f32; x.len() + 1 - w];
            largest_of(&x, w, &mut out);
            for (i, y) in out.iter().enumerate() {
                let most = x[i..i + w].iter().copied().fold(0.0, f32::max);
                assert!((y - most).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn the_path_follows_a_station_that_changes_its_tone() {
        // 4 s at our tone, then 4 s 23.7 Hz higher
        let mut b = keyed(0.0, 4000);
        b[2000..].copy_from_slice(&keyed(23.7, 4000)[2000..]);
        let b = sum(&b, &noise(0.02, 4000, 4));
        let sp = spectra(&b);
        let off = sp.path(&vec![8e-4; 4000], &SecondConfig::default());
        assert!(off[..1900].iter().all(|f| f.abs() < 1e-9));
        assert!(off[2100..].iter().all(|f| (f - 23.7).abs() < 0.2));
        // noise alone does not move it
        let b = noise(0.02, 4000, 5);
        let off = spectra(&b).path(&vec![8e-4; 4000], &SecondConfig::default());
        assert!(off.iter().all(|f| f.abs() < 1e-9));
    }

    #[test]
    fn a_tone_out_of_the_range_of_our_own_belongs_to_another_station() {
        let b = vec![Cx { re: 1.0, im: 0.0 }; 200];
        let (sp, v) = (spectra(&b), vec![1.0; b.len()]);
        let cfg = SecondConfig::default();
        // our station is 10 Hz above the given tone
        for (tone, ours) in [(-30.0, true), (-44.0, false), (24.0, true), (30.0, false)] {
            let mut off = vec![tone; b.len()];
            sp.other_tones(&v, &mut off, 10.0, &cfg);
            let want = if ours { tone } else { 0.0 };
            assert!(off.iter().all(|o| (o - want).abs() < 1e-9));
        }
    }

    #[test]
    fn a_stronger_tone_nearby_counts_as_noise() {
        let b = sum(&keyed(0.0, 2000), &keyed(45.0, 2000));
        let other: Vec<Cx> = b
            .iter()
            .zip(keyed(45.0, 2000))
            .map(|(x, y)| Cx {
                re: x.re + 2.0 * y.re,
                im: x.im + 2.0 * y.im,
            })
            .collect();
        let v = vec![1e-6; 2000];
        let noise = |b: &[Cx]| -> Vec<f64> {
            spectra(b).other_tones(&v, &mut vec![0.0; 2000], 0.0, &SecondConfig::default())
        };
        // as strong as ours: nothing; three times the amplitude (0.9 for half of the time): a good part of its power
        let largest = |x: Vec<f64>| x.into_iter().fold(0.0, f64::max);
        assert!(largest(noise(&b)) < 1e-5);
        let most = largest(noise(&other));
        assert!((0.05..0.41).contains(&most), "{most}");
    }
}
