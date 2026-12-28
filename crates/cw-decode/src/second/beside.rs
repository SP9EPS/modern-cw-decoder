//! Whether another station sends at the same time close to ours (SPEC §35, "Obca stacja obok"): the reading would mix the two.

use super::signal::{rotate, Bank, Cx};

/// Length of the window (samples), and from one window to the next.
const LEN: usize = 256;
const NEXT: usize = 64;
/// The tone of the station is looked for in steps of 1 Hz, so many on either side, in the windows within 2 s.
const SEARCH: usize = 12;
const AROUND: usize = 16;
/// Step between the tones of the spectrum (Hz), and the ones between which another station is looked for (7.5 to 35 Hz): farther away the channel
/// filter and the noise at our tone take care of it. The spectrum goes on to 75 Hz, to tell a station there from its edge below 35 Hz.
const STEP: f64 = 2.5;
const NEAREST: usize = 3;
const CLOSE: usize = 14;
const FARTHEST: usize = 30;
/// Another station is a peak of the power on one side: no tone within so many steps has more, and the strongest one up to 75 Hz has at most four
/// times as much.
const BESIDE: usize = 2;
const HIDDEN: f64 = 0.25;
/// Our station sends in a window with more than this share of its usual power (and so many times the noise), and is silent in one with less
/// than the second share.
const SENDS: f64 = 0.25;
const OVER_NOISE: f64 = 6.0;
const SILENT: f64 = 0.1;
/// The usual power of the station: that of the window at this share of all, from the weakest up.
const USUAL: f64 = 0.85;
/// The power on one side only, compared with that of the station: at least this much while it sends ...
const LEAST: f64 = 0.05;
/// ... in so many of its windows (two stations that take turns share only those at their borders) ...
const OFTEN: f64 = 0.3;
/// ... and at least this much while it is silent.
const LEAST_SILENT: f64 = 0.5;
/// Both sums stand above the noise by this many times its spread. The noise on one side less that on the other spreads by twice its level times the
/// root of the number of windows, which overlap.
const SPREADS: f64 = 4.0;

/// A window: the power of our station, and the difference between the two sides at every tone.
type Window = (f64, [f64; FARTHEST + 1]);

/// The tables for [`Side::is_there`].
pub(super) struct Side {
    near: Bank,
    wide: Bank,
}

impl Side {
    pub fn new() -> Side {
        let row = |n: usize, step: f64| (0..=n).map(|k| k as f64 * step).collect::<Vec<f64>>();
        Side {
            near: Bank::new(LEN, &row(SEARCH, 1.0)),
            wide: Bank::new(LEN, &row(FARTHEST, STEP)),
        }
    }

    /// Whether another station sends in the samples `part` of the clip `b` while ours does; `offset_hz` = where the tone of ours is, `noise` = the
    /// noise variance.
    ///
    /// The spectrum of a keyed tone is the same above it and below it, whatever the hand and the fading. What there is on one side only is another
    /// station, or the chirp of ours. A chirp is over when ours is silent, and stations that take turns do not send while ours does.
    pub fn is_there(&self, b: &[Cx], part: [usize; 2], offset_hz: f64, noise: f64) -> bool {
        let windows = self.windows(&self.still(&rotate(b, |_| offset_hz)), noise);
        let mut powers: Vec<f64> = windows.iter().map(|w| w.0).collect();
        powers.sort_unstable_by(f64::total_cmp);
        let Some(usual) = powers.get((USUAL * powers.len() as f64) as usize) else {
            return false;
        };
        let least = (SENDS * usual).max(OVER_NOISE * noise);
        let [from, to] = part.map(|at| at.div_ceil(NEXT).min(windows.len()));
        let of_part = windows.get(from..to).unwrap_or_default();
        let sends: Vec<&Window> = of_part.iter().filter(|w| w.0 > least).collect();
        // a short part may have no silence of its own
        let silent = |all: &[Window]| -> Vec<Window> {
            (all.iter().filter(|w| w.0 < SILENT * usual).copied()).collect()
        };
        let mut silence = silent(of_part);
        if silence.len() < 2 {
            silence = silent(&windows);
        }
        if sends.len() < 3 || silence.len() < 2 {
            return false;
        }
        let spread = |n: usize| SPREADS * 2.0 * noise * (n as f64).sqrt();
        let least_sending =
            (LEAST * sends.iter().map(|w| w.0).sum::<f64>()).max(spread(sends.len()));
        let least_silent =
            (LEAST_SILENT * silence.iter().map(|w| w.0).sum::<f64>()).max(spread(silence.len()));
        let sides: Vec<f64> = (0..=FARTHEST)
            .map(|k| sends.iter().map(|w| w.1[k]).sum())
            .collect();
        let most = sides[NEAREST..].iter().fold(0f64, |x, y| x.max(y.abs()));
        (NEAREST..=CLOSE).any(|k| {
            let (other, side) = (sides[k].abs(), sides[k].signum());
            let around = &sides[(k - BESIDE).max(NEAREST)..=k + BESIDE];
            let both = sends.iter().filter(|w| side * w.1[k] > LEAST * w.0).count();
            other >= least_sending
                && other >= HIDDEN * most
                && around.iter().all(|x| side * x <= other)
                && both as f64 >= OFTEN * sends.len() as f64
                && silence.iter().map(|w| side * w.1[k]).sum::<f64>() >= least_silent
        })
    }

    /// The windows of a clip with the tone of the station at zero, without the noise.
    fn windows(&self, b: &[Cx], noise: f64) -> Vec<Window> {
        (0..b.len().div_ceil(NEXT))
            .map(|i| {
                let (mut ours, mut sides) = (0f64, [0f64; FARTHEST + 1]);
                self.wide.power(b, i * NEXT, |k, plus, minus| {
                    let [plus, minus] = [plus, minus].map(|p| (f64::from(p) - noise).max(0.0));
                    if k <= 1 {
                        ours = ours.max(plus).max(minus);
                    }
                    if let Some(x) = sides.get_mut(k) {
                        *x = plus - minus;
                    }
                });
                (ours, sides)
            })
            .collect()
    }

    /// The clip with the tone of the station at zero all the time: one that drifts would be stronger on one side.
    fn still(&self, b: &[Cx]) -> Vec<Cx> {
        const TONES: usize = 2 * SEARCH + 1;
        // the powers of all windows up to this one
        let mut sums = vec![[0f64; TONES]];
        for i in 0..b.len().div_ceil(NEXT) {
            let mut sum = sums[i];
            self.near.power(b, i * NEXT, |k, plus, minus| {
                if k <= SEARCH {
                    sum[SEARCH + k] += f64::from(plus);
                    if k > 0 {
                        sum[SEARCH - k] += f64::from(minus);
                    }
                }
            });
            sums.push(sum);
        }
        let n = sums.len() - 1;
        let tones: Vec<f64> = (0..n)
            .map(|i| {
                let (from, to) = (
                    &sums[i.saturating_sub(AROUND)],
                    &sums[(i + AROUND + 1).min(n)],
                );
                let p = |k: usize| to[k] - from[k];
                let k = (0..TONES)
                    .max_by(|x, y| p(*x).total_cmp(&p(*y)))
                    .unwrap_or(SEARCH);
                let mut hz = k as f64 - SEARCH as f64;
                if k > 0 && k + 1 < TONES {
                    let (x, y, z) = (p(k - 1), p(k), p(k + 1));
                    let den = x - 2.0 * y + z;
                    if den < 0.0 {
                        hz += (0.5 * (x - z) / den).clamp(-0.5, 0.5);
                    }
                }
                hz
            })
            .collect();
        rotate(b, |m| {
            let (i, part) = (m / NEXT, (m % NEXT) as f64 / NEXT as f64);
            let next = tones[(i + 1).min(n - 1)];
            tones[i] + part * (next - tones[i])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::signal::tests::{noise, tone};
    use super::super::tests::{keyed, keyed_by_hand};
    use super::*;
    use std::f64::consts::PI;

    const NOISE: f64 = 0.001;
    const LONG: &str = "CQ TEST DE K1ABC K1ABC TEST";

    /// Noise of the variance [`NOISE`].
    fn hiss(n: usize, seed: u64) -> Vec<Cx> {
        noise((NOISE / 2.0).sqrt(), n, seed)
    }

    /// A key, down or up at every sample of the channel, from the second `from_s` on in a clip of 16 s.
    fn at(key: &[bool], from_s: f64) -> Vec<bool> {
        let from = (from_s * 500.0) as usize;
        (0..8000)
            .map(|i| i >= from && key.get(i - from).copied().unwrap_or(false))
            .collect()
    }

    /// Adds a station to the clip: its tone (Hz) at a sample `n` that is `since` samples after its key went down, and its amplitude.
    fn add(b: &mut [Cx], key: &[bool], amplitude: f64, hz: impl Fn(usize, usize) -> f64) {
        let (mut turns, mut since) = (0f64, 0);
        for (n, (z, on)) in b.iter_mut().zip(key).enumerate() {
            since = if *on { since + 1 } else { 0 };
            turns += hz(n, since) / 500.0;
            if *on {
                z.re += amplitude * (2.0 * PI * turns).cos();
                z.im += amplitude * (2.0 * PI * turns).sin();
            }
        }
    }

    fn is_there(b: &[Cx]) -> bool {
        Side::new().is_there(b, [0, b.len()], 0.0, NOISE)
    }

    fn ours() -> (Vec<bool>, Vec<Cx>) {
        (at(&keyed(LONG, 25).0, 1.5), hiss(8000, 5))
    }

    #[test]
    fn another_station_at_the_same_time_is_noticed() {
        let theirs = at(&keyed("UR 5NN 5NN QTH LONDON NAME JOHN", 21).0, 0.7);
        for hz in [-34.0, -25.0, -15.0, 12.0, 20.0, 30.0] {
            for amplitude in [0.1, 0.3, 0.5] {
                let (key, mut b) = ours();
                add(&mut b, &key, 0.3, |_, _| 0.0);
                assert!(!is_there(&b));
                add(&mut b, &theirs, amplitude, |_, _| hz);
                assert!(is_there(&b), "{hz} Hz, {amplitude}");
            }
        }
    }

    #[test]
    fn a_station_alone_is_not_taken_for_two() {
        let by_hand = at(&keyed_by_hand(LONG).0, 1.5);
        let (key, _) = ours();
        for key in [key, by_hand] {
            for amplitude in [0.05, 0.3, 3.0] {
                // steady, drifting by 1 Hz a second, with a chirp of 25 Hz, and one that fades
                let hz: [&dyn Fn(usize, usize) -> f64; 3] =
                    [&|_, _| 1.3, &|n, _| n as f64 / 500.0 - 8.0, &|_, since| {
                        25.0 * (-(since as f64) / 6.0).exp()
                    }];
                for (i, hz) in hz.iter().enumerate() {
                    let mut b = hiss(8000, 7);
                    add(&mut b, &key, amplitude, hz);
                    assert!(!is_there(&b), "{i}, {amplitude}");
                    for (n, z) in b.iter_mut().enumerate() {
                        let fade = 0.55 + 0.45 * (n as f64 / 400.0).sin();
                        (z.re, z.im) = (z.re * fade, z.im * fade);
                    }
                    assert!(!is_there(&b), "{i}, {amplitude}, fading");
                }
            }
        }
    }

    #[test]
    fn a_weak_station_in_noise_is_not_taken_for_two() {
        // the noise is as strong as the station in the windows, and now and then stronger on one side
        let side = Side::new();
        for seed in 0..60 {
            let (key, _) = ours();
            let mut b = hiss(8000, seed);
            // -14 and -12 dB in 2500 Hz
            let amplitude = [0.014, 0.018][seed as usize % 2];
            add(&mut b, &key, amplitude, |_, _| 0.0);
            for part in [[750, 2250], [2250, 3750], [3750, 5250]] {
                assert!(!side.is_there(&b, part, 0.0, NOISE), "{seed}, {part:?}");
            }
        }
    }

    #[test]
    fn stations_that_take_turns_or_are_far_away_do_not_count() {
        // theirs begins 0.4 s after the end of ours and is much stronger: a few windows have both
        let mut b = hiss(8000, 9);
        let key = at(&keyed("CQ CQ K1ABC", 25).0, 0.0);
        let their_key = keyed("DL1XYZ DL1XYZ", 25).0;
        let end = key.iter().rposition(|on| *on).unwrap_or(0);
        let start = their_key.iter().position(|on| *on).unwrap_or(0);
        let theirs = at(&their_key[start..], end as f64 / 500.0 + 0.4);
        add(&mut b, &key, 0.3, |_, _| 0.0);
        add(&mut b, &theirs, 1.2, |_, _| 30.0);
        assert!(!is_there(&b));
        for hz in [-60.0, 45.0, 100.0] {
            let (key, mut b) = ours();
            add(&mut b, &key, 0.3, |_, _| 0.0);
            add(&mut b, &key[300..], 0.5, |_, _| hz);
            assert!(!is_there(&b), "{hz} Hz");
        }
    }

    #[test]
    fn it_counts_only_where_it_sends_in_the_part() {
        let (key, mut b) = ours();
        add(&mut b, &key, 0.3, |_, _| 0.0);
        // from 9 s to 13 s
        let theirs: Vec<bool> = at(&keyed("QTH LONDON NAME JOHN", 25).0, 8.0)
            .into_iter()
            .enumerate()
            .map(|(i, on)| on && (4500..6500).contains(&i))
            .collect();
        add(&mut b, &theirs, 0.3, |_, _| 20.0);
        let side = Side::new();
        let there = |from, to| side.is_there(&b, [from, to], 0.0, NOISE);
        // before it, from 0.8 s before its start on, all the time, and after it
        assert!(!there(2500, 4000));
        assert!(there(4100, 5600));
        assert!(there(4800, 6300));
        assert!(!there(6800, 8000));
    }

    #[test]
    fn a_third_station_farther_away_does_not_hide_it() {
        let second = at(&keyed("UR 5NN 5NN QTH LONDON NAME JOHN", 21).0, 0.7);
        let third = at(&keyed("TEST DE DL1XYZ DL1XYZ TEST", 28).0, 1.1);
        for hz in [45.0, 60.0, 72.0] {
            let (key, mut b) = ours();
            add(&mut b, &key, 0.3, |_, _| 0.0);
            add(&mut b, &second, 0.3, |_, _| 20.0);
            // almost three times the power of the second one; from four times on it does
            add(&mut b, &third, 0.5, |_, _| hz);
            assert!(is_there(&b), "{hz} Hz");
        }
    }

    #[test]
    fn what_a_station_past_the_limit_leaves_below_it_does_not_count() {
        // its keying alone puts more than a tenth of its power at 35 Hz and nearer
        for (hz, wpm) in [(37.5, 25), (38.0, 25), (42.0, 21), (42.0, 28), (45.0, 25)] {
            let theirs = at(&keyed("UR 5NN 5NN QTH LONDON NAME JOHN", wpm).0, 0.7);
            for amplitude in [0.3, 0.5, 0.8] {
                let (key, mut b) = ours();
                add(&mut b, &key, 0.3, |_, _| 0.0);
                add(&mut b, &theirs, amplitude, |_, _| hz);
                assert!(!is_there(&b), "{hz} Hz, {amplitude}");
            }
        }
    }

    #[test]
    fn nothing_noise_and_a_tone_without_keying_are_no_other_station() {
        assert!(!is_there(&[]));
        assert!(!is_there(&hiss(100, 1)));
        assert!(!is_there(&hiss(8000, 1)));
        assert!(!is_there(&vec![Cx::default(); 8000]));
        assert!(!is_there(
            &(0..8000).map(|i| tone(0.0, i)).collect::<Vec<_>>()
        ));
    }
}
