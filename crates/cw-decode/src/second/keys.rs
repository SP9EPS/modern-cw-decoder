//! Two stations close to each other: the keys of both are estimated together, and the other one is taken out of the sound (SPEC §35, "Obca stacja
//! obok"; T67.56).

use super::signal::{Bank, Cx, FB};
use std::f64::consts::PI;

/// The spectrum: windows of 1.5 s every 0.5 s of the channel at half its rate, tones of up to 120 Hz in steps of 0.5 Hz.
const HALVED: usize = 2;
const WINDOW: usize = 374;
const WINDOW_NEXT: usize = 125;
const STEP: f64 = 0.5;
const REACH: usize = 240;
/// Ours is the strongest tone within so many Hz of the one that it is known to have, the other one the strongest at this distance from it (Hz).
const OURS: f64 = 6.0;
/// The same for a tone that was found in the part before.
const HELD: f64 = 2.5;
const NEAREST: f64 = 7.5;
const FARTHEST: f64 = 110.0;
/// ... but one that is so far away is not taken out: the filter of the channel and the noise at our tone take care of it.
const TOO_FAR: f64 = 60.0;
/// Both stand out of what is around them (2 to 9 Hz away) so many times: a station whose tone slides after every key-down looks like two, but their
/// tones are blurred (up to 9 times in 1720 scenes with one station, a third of which slide), ...
const CLEAR: f64 = 10.0;
/// ... or so many times when they were found in the part before; ...
const HELD_CLEAR: f64 = 4.0;
/// the power of the other one is this much of ours, ...
const RATIO: [f64; 2] = [0.01, 30.0];
/// ... nothing that is farther than this (Hz) from both and between them is stronger than both, ...
const ASIDE: f64 = 1.5;
/// ... each has so many times the power of its reflection at the other one, within 2 Hz, ...
const ONE_SIDED: f64 = 3.0;
/// ... and for so much of the time of the one that sends less both send (blocks of 0.4 s).
const TOGETHER: f64 = 0.25;
const BLOCK: usize = 200;
/// The fewest blocks of which that share is taken.
const FEWEST: usize = 4;
/// Both keys are down for this share of the time of the one that is down less, and for so many samples.
const BOTH_DOWN: f64 = 0.06;
const BOTH_LEAST: f64 = 15.0;
/// What the key of the one does within this many samples of a change of the other's key tells that it is one station: the key is down at the beginnings
/// of the characters' elements of the other one so much more often than at their ends, or less often.
const TIED: f64 = 0.4;
const TIED_WITHIN: usize = 8;
/// The chance that a key changes from one sample to the next one.
const CHANGE: f64 = 0.025;
/// Lengths of the means over which the phase and the level of both are found again and again (samples).
const FIRST: usize = 71;
const ROUNDS: [usize; 4] = [61, 41, 31, 25];
/// What is left of a station beside its estimate, as a share of its power.
const LEFT: f64 = 0.035;
/// Samples at an end of the channel for which the levels are less exact.
pub(super) const EDGE: usize = 256;
/// How strongly the level of the round before holds where nobody sends.
const HOLD: f64 = 0.02;

/// The tones of both stations in the channel (Hz from its middle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pair {
    pub ours: f64,
    pub other: f64,
}

/// `x` times `y`, and `x` times the conjugate of `y`.
fn times(x: Cx, y: Cx) -> Cx {
    Cx {
        re: x.re * y.re - x.im * y.im,
        im: x.re * y.im + x.im * y.re,
    }
}

fn times_conj(x: Cx, y: Cx) -> Cx {
    Cx {
        re: x.re * y.re + x.im * y.im,
        im: x.im * y.re - x.re * y.im,
    }
}

fn scaled(x: Cx, by: f64) -> Cx {
    Cx {
        re: x.re * by,
        im: x.im * by,
    }
}

fn plus(x: Cx, y: Cx) -> Cx {
    Cx {
        re: x.re + y.re,
        im: x.im + y.im,
    }
}

fn minus(x: Cx, y: Cx) -> Cx {
    Cx {
        re: x.re - y.re,
        im: x.im - y.im,
    }
}

fn power(x: Cx) -> f64 {
    x.re * x.re + x.im * x.im
}

/// A tone of `hz` at every one of `n` samples of the channel.
fn oscillator(hz: f64, n: usize) -> Vec<Cx> {
    /// Samples for which the tone goes on from an exact phase.
    const TURN: usize = 32;
    let at = |i: usize| {
        let (im, re) = (2.0 * PI * ((hz * i as f64 / FB) % 1.0)).sin_cos();
        Cx { re, im }
    };
    let within: [Cx; TURN] = std::array::from_fn(at);
    (0..n.div_ceil(TURN))
        .flat_map(|k| {
            let from = at(k * TURN);
            within.map(|z| times(from, z))
        })
        .take(n)
        .collect()
}

/// The tables for the spectrum.
pub(super) struct Tones(Bank);

impl Tones {
    pub fn new() -> Tones {
        let hz = |k: usize| k as f64 * STEP * HALVED as f64;
        Tones(Bank::new(WINDOW, &(0..=REACH).map(hz).collect::<Vec<_>>()))
    }

    /// The mean power in the channel at the tones up to [`REACH`] steps on either side.
    fn spectrum(&self, b: &[Cx]) -> Spectrum {
        let half: Vec<Cx> = (b.as_chunks::<HALVED>().0.iter())
            .map(|x| x.iter().fold(Cx::default(), |s, z| plus(s, *z)))
            .collect();
        let mut powers = vec![0.0; 2 * REACH + 1];
        for middle in (0..=half.len().saturating_sub(WINDOW)).step_by(WINDOW_NEXT) {
            self.0
                .power_within::<{ WINDOW / 2 }>(&half, middle + WINDOW / 2, |k, above, below| {
                    if k <= REACH {
                        powers[REACH + k] += f64::from(above);
                        if k > 0 {
                            powers[REACH - k] += f64::from(below);
                        }
                    }
                });
        }
        Spectrum(powers)
    }
}

/// The power at the tones up to [`REACH`] steps on either side of the middle of the channel.
struct Spectrum(Vec<f64>);

impl Spectrum {
    fn at(&self, hz: f64) -> f64 {
        let k = (hz / STEP + REACH as f64).round();
        self.0.get(k.max(0.0) as usize).copied().unwrap_or(0.0)
    }

    /// The strongest tone of those that `may` be it, between the steps too.
    fn peak(&self, may: impl Fn(f64) -> bool) -> Option<f64> {
        let hz = |k: usize| (k as f64 - REACH as f64) * STEP;
        let k = (1..self.0.len() - 1)
            .filter(|k| may(hz(*k)))
            .max_by(|x, y| self.0[*x].total_cmp(&self.0[*y]))?;
        let [x, y, z] = [k - 1, k, k + 1].map(|k| self.0[k].max(1e-300).ln());
        let bend = x - 2.0 * y + z;
        let off = if bend < 0.0 {
            (0.5 * (x - z) / bend).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        Some(hz(k) + STEP * off)
    }

    /// What a tone has more than its reflection at `middle`, no less than a hundredth of it.
    fn one_sided(&self, middle: f64) -> Spectrum {
        let of = |(k, p): (usize, &f64)| {
            let hz = (k as f64 - REACH as f64) * STEP;
            (p - self.at(2.0 * middle - hz)).max(0.01 * p)
        };
        Spectrum(self.0.iter().enumerate().map(of).collect())
    }

    /// How many times a tone stands out of what is around it.
    fn clear(&self, tone: f64) -> f64 {
        let mut around: Vec<f64> = (4..18)
            .flat_map(|k| [tone + k as f64 * STEP, tone - k as f64 * STEP])
            .map(|hz| self.at(hz))
            .collect();
        around.sort_by(f64::total_cmp);
        self.at(tone) / around[around.len() / 2].max(1e-300)
    }

    /// The power within 2 Hz of a tone.
    fn band(&self, tone: f64) -> f64 {
        (-4..=4).map(|k| self.at(tone + f64::from(k) * STEP)).sum()
    }
}

/// In which blocks the station at this tone sends.
fn sends(b: &[Cx], hz: f64, noise: f64) -> Vec<bool> {
    let turn = oscillator(hz, b.len());
    let powers: Vec<f64> = (b
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(turn.as_chunks::<BLOCK>().0))
    .map(|(b, t)| {
        let sum = b
            .iter()
            .zip(t)
            .fold(Cx::default(), |s, (x, t)| plus(s, times_conj(*x, *t)));
        power(scaled(sum, 1.0 / BLOCK as f64))
    })
    .collect();
    let mut sorted = powers.clone();
    sorted.sort_by(f64::total_cmp);
    let usual = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
    let least = (0.2 * usual).max(6.0 * noise / BLOCK as f64);
    powers.iter().map(|p| *p > least).collect()
}

/// The tones of ours and of another station in the channel `b` with the noise variance `noise`; `None` when it is not clear that there are two that
/// send at the same time, in the samples `part` when it is given. `near` = about where they are (Hz), as far as it is known.
pub(super) fn pair(
    tables: &Tones,
    b: &[Cx],
    near: [Option<f64>; 2],
    part: Option<[usize; 2]>,
    noise: f64,
) -> Option<Pair> {
    if b.len() < 2 * BLOCK {
        return None;
    }
    let s = tables.spectrum(b);
    let around = near[0].unwrap_or(0.0);
    // a tone that was found before is the same
    let reach = if near[1].is_some() { HELD } else { OURS };
    let ours = s.peak(|hz| (hz - around).abs() <= reach)?;
    let is_other = |hz: f64| (NEAREST..=FARTHEST).contains(&(hz - ours).abs());
    // the keying of ours is the same above it and below it: what is on one side only is another station
    let side = s.one_sided(ours);
    let held = (near[1].and_then(|at| side.peak(|hz| (hz - at).abs() <= HELD && is_other(hz))))
        .filter(|hz| s.clear(*hz) >= HELD_CLEAR);
    let clear = if held.is_some() { HELD_CLEAR } else { CLEAR };
    let other = held.or_else(|| side.peak(is_other))?;
    if (other - ours).abs() > TOO_FAR {
        return None;
    }
    // slow and even dots have sidebands as sharp as a station, and between two of them is the station that they belong to
    let between = s.peak(|hz| {
        (hz - ours).abs().min((hz - other).abs()) > ASIDE && (hz - ours) * (hz - other) < 0.0
    })?;
    let ratio = s.at(other) / s.at(ours).max(1e-300);
    let mut sending = [ours, other].map(|hz| sends(b, hz, noise));
    if let Some(part) = part {
        let [from, to] = part.map(|n| (n / BLOCK).min(sending[0].len()));
        sending = sending.map(|x| x[from.min(to)..to].to_vec());
    }
    let both = sending[0].iter().zip(&sending[1]);
    let both = both.filter(|(a, b)| **a && **b).count();
    let less = sending.map(|x| x.iter().filter(|x| **x).count());
    let less = less[0].min(less[1]).max(FEWEST);
    let is_clear = s.clear(ours).min(s.clear(other)) >= clear
        && s.at(between) < s.at(ours).max(s.at(other))
        && (RATIO[0]..=RATIO[1]).contains(&ratio)
        && both as f64 >= TOGETHER * less as f64
        && s.band(other) > ONE_SIDED * s.band(2.0 * ours - other)
        && s.band(ours) > ONE_SIDED * s.band(2.0 * other - ours);
    is_clear.then_some(Pair { ours, other })
}

/// The mean of the `n` samples around every one (`n` odd), twice; the first and the last sample go on beyond the ends.
fn blur(x: &mut Vec<Cx>, n: usize) {
    let r = n / 2;
    for _ in 0..2 {
        let len = x.len();
        let at = |i: isize| x[i.clamp(0, len as isize - 1) as usize];
        let mut sum = Cx::default();
        for i in -(r as isize)..=r as isize {
            sum = plus(sum, at(i));
        }
        let mut out = Vec::with_capacity(len);
        for i in 0..len as isize {
            out.push(scaled(sum, 1.0 / n as f64));
            let (new, old) = (at(i + r as isize + 1), at(i - r as isize));
            sum.re += new.re - old.re;
            sum.im += new.im - old.im;
        }
        *x = out;
    }
}

/// The chances of the four states of the two keys at every sample (none, ours, the other, both), from their likelihoods, forward and back.
fn smooth(like: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let (p, q) = (CHANGE, 1.0 - CHANGE);
    let next = |x: [f64; 4]| -> [f64; 4] {
        std::array::from_fn(|k| q * q * x[k] + p * q * (x[k ^ 1] + x[k ^ 2]) + p * p * x[k ^ 3])
    };
    let norm = |x: [f64; 4]| x.map(|v| v / x.iter().sum::<f64>());
    let mut out = Vec::with_capacity(like.len());
    let mut before = [0.25; 4];
    for l in like {
        let n = next(before);
        before = norm(std::array::from_fn(|k| n[k] * l[k]));
        out.push(before);
    }
    let mut after = [1.0; 4];
    for (row, l) in out.iter_mut().zip(like).rev() {
        *row = norm(std::array::from_fn(|k| row[k] * after[k]));
        after = next(norm(std::array::from_fn(|k| l[k] * after[k])));
    }
    out
}

/// The channel `b` without what the other station has sent; `None` when the two do not send together in the samples `part`. The first [`EDGE`]
/// samples are less exact.
pub(super) fn without(b: &[Cx], tones: Pair, noise: f64, part: [usize; 2]) -> Option<Vec<Cx>> {
    let turns = [tones.ours, tones.other].map(|hz| oscillator(hz, b.len()));
    // the level and phase of a station, slowly changing: first what there is at its tone
    let [mut x, mut y] = [0, 1].map(|i| {
        let mut z: Vec<Cx> = (b.iter().zip(&turns[i]))
            .map(|(b, t)| scaled(times_conj(*b, *t), 1.7))
            .collect();
        blur(&mut z, FIRST);
        z
    });
    let mut last = Vec::new();
    for length in ROUNDS {
        let now = |z: &[Cx], i: usize| -> Vec<Cx> {
            (z.iter().zip(&turns[i]))
                .map(|(z, t)| times(*z, *t))
                .collect()
        };
        let (a, c) = (now(&x, 0), now(&y, 1));
        let like: Vec<[f64; 4]> = (0..b.len())
            .map(|i| {
                let left = minus(b[i], a[i]);
                let d = [b[i], left, minus(b[i], c[i]), minus(left, c[i])].map(power);
                let least = d.iter().copied().fold(f64::INFINITY, f64::min);
                let scale = (noise + LEFT * (power(a[i]) + power(c[i]))).max(1e-300);
                d.map(|d| ((least - d) / scale).max(-40.0).exp())
            })
            .collect();
        let states = smooth(&like);
        // least squares around every sample; only where both send the one tells about the other
        let update = |z: &[Cx], i: usize, theirs: &[Cx]| -> Vec<Cx> {
            let mut sum: Vec<Cx> = (0..b.len())
                .map(|n| {
                    let (own, both) = (states[n][1 + i] + states[n][3], states[n][3]);
                    let seen = minus(scaled(b[n], own), scaled(theirs[n], both));
                    times_conj(seen, turns[i][n])
                })
                .collect();
            // the chance of the key goes along as the real part of another mean
            let mut own: Vec<Cx> = (states.iter())
                .map(|s| Cx {
                    re: s[1 + i] + s[3],
                    im: 0.0,
                })
                .collect();
            blur(&mut sum, length);
            blur(&mut own, length);
            (sum.iter().zip(&own).zip(z))
                .map(|((s, w), z)| {
                    let by = 1.0 / (w.re + HOLD);
                    Cx {
                        re: (s.re + HOLD * z.re) * by,
                        im: (s.im + HOLD * z.im) * by,
                    }
                })
                .collect()
        };
        (x, y) = (update(&x, 0, &c), update(&y, 1, &a));
        last = states;
    }
    if !is_together(&x, &y, &last, part) || are_tied(&last) {
        return None;
    }
    let rest = (0..b.len())
        .map(|i| {
            minus(
                b[i],
                scaled(times(y[i], turns[1][i]), last[i][2] + last[i][3]),
            )
        })
        .collect();
    Some(rest)
}

/// Whether the key of the one follows that of the other: two tones of one station (sidebands, a tone that slides after every key-down).
fn are_tied(states: &[[f64; 4]]) -> bool {
    let key = |s: &[f64; 4], k: usize| s[1 + k] + s[3];
    [[0, 1], [1, 0]].iter().any(|[a, b]| {
        // how often the key `b` is down before and after the key `a` goes down, and the same for its going up
        let (mut near, mut changes) = ([[0.0; 2]; 2], [0.0; 2]);
        for n in TIED_WITHIN..states.len().saturating_sub(TIED_WITHIN) {
            let change = key(&states[n], *a) - key(&states[n - 1], *a);
            let i = usize::from(change < 0.0);
            changes[i] += change.abs();
            for (sum, at) in near[i].iter_mut().zip([n - TIED_WITHIN, n + TIED_WITHIN]) {
                *sum += change.abs() * key(&states[at], *b);
            }
        }
        let share = |i: usize, side: usize| near[i][side] / changes[i].max(1e-9);
        (0..2).any(|side| (share(0, side) - share(1, side)).abs() > TIED)
    })
}

/// Whether both keys are down together in the samples `part` for as long as those of two stations that do not care about each other: `x` and `y` =
/// the levels of ours and of the other one. Stations that take turns are never both there, and where one is silent its level is small.
fn is_together(x: &[Cx], y: &[Cx], states: &[[f64; 4]], [from, to]: [usize; 2]) -> bool {
    let levels = [x, y].map(|z| {
        let mut p: Vec<f64> = z.iter().map(|z| power(*z)).collect();
        let mut sorted = p.clone();
        sorted.sort_by(f64::total_cmp);
        let usual = sorted
            .get(p.len() * 17 / 20)
            .copied()
            .unwrap_or(0.0)
            .max(1e-300);
        p.iter_mut().for_each(|p| *p = (*p / usual).min(1.0));
        p
    });
    let (mut ours, mut other, mut both) = (0.0, 0.0, 0.0);
    for i in from..to.min(states.len()) {
        let (p, q, s) = (levels[0][i], levels[1][i], states[i]);
        ours += p * (s[1] + s[3]);
        other += q * (s[2] + s[3]);
        both += p.min(q) * s[3];
    }
    both >= BOTH_DOWN * ours.min(other) && both >= BOTH_LEAST
}

#[cfg(test)]
mod tests {
    use super::super::signal::tests::{noise, tone};
    use super::super::tests::{keyed, keyed_by_hand};
    use super::*;

    const NOISE: f64 = 0.001;
    /// The amplitude of ours.
    const LEVEL: f64 = 0.3;
    const TEXT: &str = "CQ TEST DE K1ABC K1ABC TEST";
    const THEIRS: &str = "UR 5NN 5NN QTH LONDON NAME JOHN JOHN";

    /// 16 s of a key from the second `from_s` on, at this tone (Hz).
    fn station(key: &[bool], from_s: f64, hz: f64, level: f64) -> Vec<Cx> {
        let from = (from_s * FB) as usize;
        let is_down = |i: usize| i >= from && key.get(i - from).copied().unwrap_or(false);
        (0..8000)
            .map(|i| scaled(tone(hz, i), if is_down(i) { level } else { 0.0 }))
            .collect()
    }

    fn sum(x: &[Cx], y: &[Cx]) -> Vec<Cx> {
        x.iter().zip(y).map(|(x, y)| plus(*x, *y)).collect()
    }

    fn hiss() -> Vec<Cx> {
        noise((NOISE / 2.0).sqrt(), 8000, 5)
    }

    /// The pair that is found, when ours was at the middle of the channel to begin with.
    fn found(b: &[Cx], part: Option<[usize; 2]>) -> Option<Pair> {
        pair(&Tones::new(), b, [Some(0.0), None], part, NOISE)
    }

    #[test]
    fn the_other_station_is_taken_out_and_ours_is_left() {
        for (ours, by_hand) in [(keyed(TEXT, 25).0, false), (keyed_by_hand(TEXT).0, true)] {
            let ours = sum(&station(&ours, 1.0, 0.4, LEVEL), &hiss());
            for hz in [-55.0f64, -35.0, -20.0, -9.0, 10.0, 15.0, 25.0, 45.0] {
                for level in [0.12, 0.3, 0.6] {
                    // so close to each other the weaker one is lost in the keying of the other one: it is not clear that there are two
                    if hz.abs() < 18.0 && level != LEVEL {
                        continue;
                    }
                    let other = station(&keyed(THEIRS, 21).0, 0.5, hz, level);
                    let b = sum(&ours, &other);
                    let tones = found(&b, None).unwrap_or_else(|| panic!("{hz} Hz, {level}"));
                    let of = format!("{hz} Hz, {level}, by hand: {by_hand}, {tones:?}");
                    assert!((tones.ours - 0.4).abs() < 0.3, "{of}");
                    assert!((tones.other - hz).abs() < 0.3, "{of}");
                    let rest = without(&b, tones, NOISE, [0, 8000]).expect(&of);
                    let inside = EDGE..8000 - EDGE;
                    let powers =
                        |x: &[Cx]| x[inside.clone()].iter().map(|z| power(*z)).sum::<f64>();
                    let left: Vec<Cx> =
                        rest.iter().zip(&ours).map(|(x, y)| minus(*x, *y)).collect();
                    let share = powers(&left) / powers(&other);
                    assert!(share < 0.02, "{share}: {of}");
                }
            }
        }
    }

    #[test]
    fn a_station_alone_is_no_pair() {
        for key in [keyed(TEXT, 25).0, keyed_by_hand(TEXT).0] {
            for from_s in [0.5, 1.0, 1.7] {
                let b = sum(&station(&key, from_s, 0.4, LEVEL), &hiss());
                assert_eq!(found(&b, None), None);
            }
        }
        assert_eq!(found(&hiss(), None), None);
    }

    #[test]
    fn the_sidebands_of_slow_dots_are_no_pair() {
        for text in ["5NN 2346 5NN 2346", "5NN HI 5555 SEE HIS"] {
            let b = sum(&station(&keyed(text, 12).0, 1.0, 8.0, LEVEL), &hiss());
            // ours is not where it was expected: the strongest tone near that is a sideband
            for near in [0.0, 1.0, 3.0, 8.0] {
                assert_eq!(
                    pair(&Tones::new(), &b, [Some(near), None], None, NOISE),
                    None
                );
            }
            // two of them for sure
            for hz in [[3.0, 13.0], [13.0, 3.0]] {
                let tones = Pair {
                    ours: hz[0],
                    other: hz[1],
                };
                assert!(without(&b, tones, NOISE, [0, 8000]).is_none(), "{hz:?}");
            }
        }
    }

    #[test]
    fn a_station_whose_tone_slides_after_every_key_down_is_no_pair() {
        for (slides_hz, tau_s) in [(55.0, 0.02), (-55.0, 0.036), (-25.0, 0.02), (40.0, 0.012)] {
            let (key, mut turns, mut down) = (keyed(TEXT, 25).0, 0f64, 0usize);
            let at = |i: usize| i >= 500 && key.get(i - 500).copied().unwrap_or(false);
            let b: Vec<Cx> = (0..8000)
                .map(|i| {
                    down = if at(i) { down + 1 } else { 0 };
                    turns += slides_hz * (-(down as f64) / FB / tau_s).exp() / FB;
                    let (im, re) = (2.0 * PI * turns).sin_cos();
                    scaled(Cx { re, im }, if at(i) { LEVEL } else { 0.0 })
                })
                .collect();
            let b = sum(&b, &hiss());
            let rest = found(&b, None).and_then(|tones| without(&b, tones, NOISE, [0, 8000]));
            assert!(rest.is_none(), "{slides_hz} Hz, {tau_s} s");
        }
    }

    #[test]
    fn keys_that_go_together_are_tied() {
        let states = |down: &dyn Fn(usize) -> [bool; 2]| -> Vec<[f64; 4]> {
            let state = |n: usize| usize::from(down(n)[0]) + 2 * usize::from(down(n)[1]);
            (0..2000)
                .map(|n| std::array::from_fn(|k| if k == state(n) { 1.0 } else { 0.0 }))
                .collect()
        };
        let key = |n: usize, every: usize| n % every < every / 2;
        assert!(!are_tied(&states(&|n| [key(n, 74), key(n, 53)])));
        assert!(!are_tied(&states(&|n| [key(n, 74), false])));
        // the same key; the other one just before it; the other one instead of it
        assert!(are_tied(&states(&|n| [key(n, 74), key(n, 74)])));
        assert!(are_tied(&states(&|n| [key(n + 74 - 12, 74), n % 74 < 12])));
        assert!(are_tied(&states(&|n| [key(n, 74), !key(n, 74)])));
        assert!(!are_tied(&[]));
    }

    #[test]
    fn one_that_is_too_close_or_too_far_away_is_no_pair() {
        let ours = sum(&station(&keyed(TEXT, 25).0, 1.0, 0.0, LEVEL), &hiss());
        for hz in [-66.0, 4.0, 64.0, 90.0] {
            let other = station(&keyed(THEIRS, 21).0, 0.5, hz, 2.0 * LEVEL);
            assert_eq!(found(&sum(&ours, &other), None), None, "{hz} Hz");
        }
    }

    #[test]
    fn stations_that_take_turns_keep_what_they_have_sent() {
        let ours = station(&keyed("CQ TEST K1ABC", 25).0, 0.0, 0.0, LEVEL);
        for (hz, level) in [(-25.0, 0.15), (15.0, 0.3), (30.0, 0.5)] {
            let caller = station(&keyed("DL2XYZ 5NN", 21).0, 9.0, hz, level);
            let b = sum(&sum(&ours, &caller), &hiss());
            let rest = found(&b, None).and_then(|tones| without(&b, tones, NOISE, [0, 8000]));
            assert!(rest.is_none(), "{hz} Hz");
            // the same when it is taken for sure that there are two
            let tones = Pair {
                ours: 0.0,
                other: hz,
            };
            assert!(without(&b, tones, NOISE, [0, 8000]).is_none(), "{hz} Hz");
        }
    }

    #[test]
    fn both_have_to_send_in_the_part() {
        let ours = station(&keyed(TEXT, 25).0, 1.0, 0.0, LEVEL);
        let other = station(&keyed("5NN 5NN", 21).0, 0.5, 25.0, LEVEL);
        let b = sum(&sum(&ours, &other), &hiss());
        assert!(found(&b, None).is_some() && found(&b, Some([0, 2500])).is_some());
        assert_eq!(found(&b, Some([5000, 8000])), None);
        let tones = found(&b, None).unwrap();
        assert!(without(&b, tones, NOISE, [5000, 8000]).is_none());
    }

    #[test]
    fn silence_and_short_sounds_are_no_pair() {
        for n in [0, 1, 200, 399, 400, 747, 800] {
            let b = vec![Cx::default(); n];
            assert_eq!(found(&b, None), None);
            assert_eq!(found(&hiss()[..n], Some([0, n])), None);
        }
        let tones = Pair {
            ours: 0.0,
            other: 20.0,
        };
        assert!(without(&vec![Cx::default(); 500], tones, 0.0, [0, 500]).is_none());
    }

    #[test]
    fn the_chances_of_the_keys_are_smooth_and_add_up() {
        // one sample that looks like the other key does not make it one
        let like = |k: usize| std::array::from_fn(|i| if i == k { 1.0 } else { 0.1 });
        let mut rows = vec![like(1); 60];
        rows[30] = like(3);
        let states = smooth(&rows);
        assert!(states
            .iter()
            .all(|s| (s.iter().sum::<f64>() - 1.0).abs() < 1e-9));
        assert!(states[30][1] > 0.8, "{:?}", states[30]);
        rows[40..].fill(like(3));
        assert!(smooth(&rows)[50][3] > 0.9);
    }
}
