//! Farnsworth timing for the replay of the Learn area (M49, T49.20): the silent gaps between the characters and between the words are
//! made longer, the characters themselves are not touched (same speed, same pitch, the same samples bit for bit).
//!
//! The boundaries come from the key track of the decoder (`EngineEvent::KeyRun`, the stretches where the key is down): [`plan`] turns the
//! stretches into a list of [`Gap`]s, each with the number of samples to add. A gap shorter than two dots is inside a character and is
//! left alone; two to five dots is the gap between characters; five to twelve dots is the gap between words. When the boundaries are not
//! sure (too few stretches, a dot that is not a dot, a gap that is a pause in the transmission) there is no gap in the plan and the sound is
//! played as it is.
//!
//! [`Farnsworth`] is the stream that applies a plan: it takes source samples in order ([`Farnsworth::push_at`], blocks of any size) and gives
//! out the same samples, except that a planned gap comes out longer. The inside of the gap (the noise between two characters) is stretched
//! with [`crate::Stretcher`] to the new length and joined to the original sound with a 10 ms equal-power cross-fade at both edges, so there is no
//! click. A gap is held back until all of it has arrived, so the output depends on the samples and the plan only, never on the block sizes.
//! [`Farnsworth::to_source`] says which source sample is heard at a place of the output (the text follows the sound by it). Pure arithmetic:
//! the program and the page (through `cw-web`) run this one code.

use crate::{Stretcher, RATE};
use std::f64::consts::FRAC_PI_2;

/// A gap shorter than this many dots is inside a character: not stretched.
pub const ELEMENT_MAX_UNITS: f64 = 2.0;
/// A gap up to this many dots is the gap between two characters; longer is the gap between two words.
pub const CHAR_MAX_UNITS: f64 = 5.0;
/// A gap longer than this many dots is a pause in the transmission, not a gap between words: not stretched.
pub const WORD_MAX_UNITS: f64 = 12.0;
/// The longest gap that is stretched, seconds.
pub const MAX_GAP_S: f64 = 2.5;
/// The shortest gap that is stretched, samples (the two cross-fades need room).
pub const MIN_GAP: u64 = 200;
/// The cross-fade at each edge of a stretched gap, samples (10 ms).
pub const FADE: usize = 80;
/// The fewest key stretches in the window that sets the dot of a gap; with fewer the gap is not sure.
pub const MIN_RUNS: usize = 12;
/// The shortest dot taken for a dot, seconds (about 100 WPM).
pub const UNIT_MIN_S: f64 = 0.012;
/// The longest dot taken for a dot, seconds (about 3 WPM).
pub const UNIT_MAX_S: f64 = 0.4;
/// The largest factor accepted (the stretcher goes down to a speed of 0.2).
pub const MAX_FACTOR: f64 = 4.0;
/// The factors the Learn area offers: 1 (off), 1.5, 2 and 3.
pub const FACTORS: [f64; 4] = [1.0, 1.5, 2.0, 3.0];
/// The most gaps kept in a plan (the newest).
pub const MAX_GAPS: usize = 4000;
/// How many pieces of the map from the output to the source are kept.
const MAX_SEGS: usize = 1024;

/// A silent gap between two key-down stretches, in source samples, and how much is added to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The first sample of the gap (the sample after the key went up).
    pub start: u64,
    /// The sample after the gap (where the key goes down again).
    pub end: u64,
    /// The samples added to the gap.
    pub extra: u64,
}

/// The factor brought into `1..=MAX_FACTOR` (a value that is nonsense is 1: no stretch).
fn clamp_factor(f: f64) -> f64 {
    if f.is_finite() {
        f.clamp(1.0, MAX_FACTOR)
    } else {
        1.0
    }
}

/// The dot at run `i` of `lens`: the median of the shorter half of the stretches from 8 before to 9 after it; `None` when they are too few
/// or the dot is not a dot.
fn local_unit(lens: &[f64], i: usize) -> Option<f64> {
    let lo = i.saturating_sub(8);
    let hi = (i + 10).min(lens.len());
    if hi - lo < MIN_RUNS {
        return None;
    }
    let mut w: Vec<f64> = lens[lo..hi].to_vec();
    w.sort_by(|a, b| a.total_cmp(b));
    let lower = &w[..w.len() / 2];
    let unit = lower[lower.len() / 2];
    (unit.is_finite() && (UNIT_MIN_S..=UNIT_MAX_S).contains(&unit)).then_some(unit)
}

/// The plan for the key stretches `runs` (`(start, end)` in seconds of the stream, in order): the gaps between characters grow by
/// `char_factor` and the gaps between words by `word_factor` (1 leaves them alone; both are brought into `1..=MAX_FACTOR`).
/// The newest [`MAX_GAPS`] gaps are kept. Gaps whose boundaries are not sure are not in the plan.
pub fn plan(runs: &[(f64, f64)], char_factor: f64, word_factor: f64) -> Vec<Gap> {
    let (cf, wf) = (clamp_factor(char_factor), clamp_factor(word_factor));
    if runs.len() < MIN_RUNS || (cf <= 1.0 && wf <= 1.0) {
        return Vec::new();
    }
    let lens: Vec<f64> = runs.iter().map(|r| r.1 - r.0).collect();
    let rate = f64::from(RATE);
    let mut out: Vec<Gap> = Vec::new();
    for i in 0..runs.len() - 1 {
        let (a, b) = (runs[i].1, runs[i + 1].0);
        if !(a.is_finite() && b.is_finite() && a >= 0.0 && b > a) {
            continue;
        }
        let Some(unit) = local_unit(&lens, i) else {
            continue;
        };
        let g = b - a;
        let ratio = g / unit;
        let factor = if !(ELEMENT_MAX_UNITS..=WORD_MAX_UNITS).contains(&ratio)
            || ratio < ELEMENT_MAX_UNITS
            || g > MAX_GAP_S
        {
            continue;
        } else if ratio < CHAR_MAX_UNITS {
            cf
        } else {
            wf
        };
        let (start, end) = ((a * rate).round() as u64, (b * rate).round() as u64);
        if end < start + MIN_GAP || out.last().is_some_and(|p| p.end > start) {
            continue;
        }
        let extra = ((factor - 1.0) * (end - start) as f64).round() as u64;
        if extra > 0 {
            out.push(Gap { start, end, extra });
        }
    }
    if out.len() > MAX_GAPS {
        out.drain(..out.len() - MAX_GAPS);
    }
    out
}

/// The sound of a gap `g` made `extra` samples longer: the noise stretched to the new length, cross-faded to the original at both ends.
pub fn render_gap(g: &[f32], extra: usize) -> Vec<f32> {
    let gl = g.len();
    let t = gl + extra;
    if gl == 0 || extra == 0 {
        return g.to_vec();
    }
    let mut st = Stretcher::new(gl as f64 / t as f64, 0);
    let mut y = Vec::with_capacity(t + 4 * crate::WIN);
    st.push(g, &mut y);
    st.finish(&mut y);
    y.resize(t, 0.0);
    let f = FADE.min(gl / 2);
    for i in 0..f {
        let (s, c) = (FRAC_PI_2 * (i as f64 + 0.5) / f as f64).sin_cos();
        y[i] = (c * f64::from(g[i]) + s * f64::from(y[i])) as f32;
        let (iy, ig) = (t - f + i, gl - f + i);
        y[iy] = (c * f64::from(y[iy]) + s * f64::from(g[ig])) as f32;
    }
    y
}

/// One piece of the map from the output to the source.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
    /// The first output sample of the piece.
    fo: u64,
    /// The source sample it belongs to.
    src: u64,
    /// The source stands still along the piece (the added sound of a gap).
    flat: bool,
}

/// A place where the map from the output to the source changes (see [`Farnsworth::marks`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// The output sample.
    pub fo: f64,
    /// The source sample heard there.
    pub src: f64,
    /// The source stands still from here on (inside the added sound of a gap), else it moves with the output.
    pub flat: bool,
}

/// The stream that lengthens the planned gaps.
#[derive(Debug, Default)]
pub struct Farnsworth {
    plan: Vec<Gap>,
    /// The number of the next source sample expected (`None` before the first).
    next_in: Option<u64>,
    /// The gap that is being collected and what has arrived of it.
    hold: Option<(Gap, Vec<f32>)>,
    /// The output samples given so far.
    out_len: u64,
    segs: Vec<Seg>,
}

impl Farnsworth {
    /// A stream with an empty plan: it passes the sound as it is.
    pub fn new() -> Self {
        Farnsworth::default()
    }

    /// Replaces the plan (sorted gaps). A gap that is being collected is finished as it was planned; gaps before the place of the stream
    /// are ignored.
    pub fn set_plan(&mut self, plan: Vec<Gap>) {
        self.plan = plan;
    }

    /// The output samples given so far.
    pub fn out_len(&self) -> u64 {
        self.out_len
    }

    /// The number of the next source sample the stream expects.
    pub fn next_source(&self) -> Option<u64> {
        self.next_in
    }

    /// Takes source samples `input`, the first of them number `src`, and appends the output that is ready to `out`. A `src` that is not the
    /// one after the last sample (a new place, the wrap of a loop) begins a new run: a gap that was being collected is given as it is.
    pub fn push_at(&mut self, src: u64, input: &[f32], out: &mut Vec<f32>) {
        if self.next_in != Some(src) {
            self.flush(out);
            self.segs.push(Seg {
                fo: self.out_len,
                src,
                flat: false,
            });
            if self.segs.len() > MAX_SEGS {
                self.segs.drain(..self.segs.len() - MAX_SEGS);
            }
        }
        let n = input.len();
        let mut i = 0;
        while i < n {
            let cur = src + i as u64;
            if let Some((g, buf)) = self.hold.as_mut() {
                let take = ((g.end - cur) as usize).min(n - i);
                buf.extend_from_slice(&input[i..i + take]);
                i += take;
                if buf.len() as u64 == g.end - g.start {
                    if let Some((g, buf)) = self.hold.take() {
                        self.give_gap(&g, &buf, out);
                    }
                }
                continue;
            }
            let k = self.plan.partition_point(|g| g.start < cur);
            match self.plan.get(k).copied() {
                Some(g) if g.start < src + n as u64 && g.end > g.start => {
                    let upto = (g.start - cur) as usize;
                    out.extend_from_slice(&input[i..i + upto]);
                    self.out_len += upto as u64;
                    i += upto;
                    self.hold = Some((g, Vec::with_capacity((g.end - g.start) as usize)));
                }
                _ => {
                    out.extend_from_slice(&input[i..]);
                    self.out_len += (n - i) as u64;
                    i = n;
                }
            }
        }
        self.next_in = Some(src + n as u64);
    }

    /// Gives out a gap that was being collected as it came (the stream ends or jumps): not stretched.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if let Some((_, buf)) = self.hold.take() {
            out.extend_from_slice(&buf);
            self.out_len += buf.len() as u64;
        }
    }

    /// Gives out a complete gap, longer by its `extra`, and notes how the output maps to the source along it.
    fn give_gap(&mut self, g: &Gap, buf: &[f32], out: &mut Vec<f32>) {
        let half = (buf.len() / 2) as u64;
        self.segs.push(Seg {
            fo: self.out_len + half,
            src: g.start + half,
            flat: true,
        });
        self.segs.push(Seg {
            fo: self.out_len + half + g.extra,
            src: g.start + half,
            flat: false,
        });
        if self.segs.len() > MAX_SEGS {
            self.segs.drain(..self.segs.len() - MAX_SEGS);
        }
        let made = render_gap(buf, g.extra as usize);
        self.out_len += made.len() as u64;
        out.extend_from_slice(&made);
    }

    /// The source sample that is heard at output sample `fo` (a real number; a place after the last sample goes on at the speed of the
    /// source, a place before the oldest piece kept is the start of that piece).
    pub fn to_source(&self, fo: f64) -> f64 {
        let Some(first) = self.segs.first() else {
            return fo.max(0.0);
        };
        let idx = self.segs.partition_point(|s| (s.fo as f64) <= fo);
        if idx == 0 {
            return first.src as f64;
        }
        let s = &self.segs[idx - 1];
        if s.flat {
            s.src as f64
        } else {
            s.src as f64 + fo - s.fo as f64
        }
    }

    /// The places between `from` and `to` (output samples) where the map to the source changes, the first one at `from` itself.
    pub fn marks(&self, from: f64, to: f64) -> Vec<Mark> {
        let mut v = vec![Mark {
            fo: from,
            src: self.to_source(from),
            flat: self
                .segs
                .iter()
                .rev()
                .find(|s| (s.fo as f64) <= from)
                .is_some_and(|s| s.flat),
        }];
        for s in &self.segs {
            let fo = s.fo as f64;
            if fo > from && fo < to {
                v.push(Mark {
                    fo,
                    src: s.src as f64,
                    flat: s.flat,
                });
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs of `n` dots of `u` seconds with the gaps `gaps` (seconds) between them, from 1 s.
    fn runs_with(u: f64, gaps: &[f64]) -> Vec<(f64, f64)> {
        let mut t = 1.0;
        let mut v = Vec::new();
        for g in gaps {
            v.push((t, t + u));
            t += u + g;
        }
        v.push((t, t + u));
        v
    }

    fn signal(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| ((i * 7919 % 211) as f32 / 211.0 - 0.5) * 0.4)
            .collect()
    }

    #[test]
    fn the_plan_has_the_gaps_between_characters_and_words_and_not_those_inside() {
        let u = 0.06;
        // 1 u inside a character, 3 u between characters, 7 u between words, 20 u a pause
        let mut gaps = vec![u, 3.0 * u, u, 3.0 * u, 7.0 * u, u, 3.0 * u];
        gaps.extend([u, 3.0 * u, u, 3.0 * u, 20.0 * u, u, 3.0 * u, u]);
        // the stretches at the ends of a list have too few neighbours: the lead and the tail are plain dots
        let mut gaps_all = vec![u; 6];
        gaps_all.extend(gaps);
        gaps_all.extend(vec![u; 6]);
        let gaps = gaps_all;
        let runs = runs_with(u, &gaps);
        let p = plan(&runs, 2.0, 3.0);
        let lens: Vec<(u64, u64)> = p.iter().map(|g| (g.end - g.start, g.extra)).collect();
        let at = |x: f64| (x * 8000.0).round() as u64;
        // the gaps of 1 u and of 20 u are not there; every 3 u gap doubles, the 7 u gap triples
        assert!(
            lens.iter()
                .all(|&(g, _)| g > at(2.5 * u) && g < at(8.0 * u)),
            "{lens:?}"
        );
        assert!(lens.iter().any(|&(g, e)| g == at(3.0 * u) && e == g));
        assert!(lens.iter().any(|&(g, e)| g == at(7.0 * u) && e == 2 * g));
        assert_eq!(
            lens.len(),
            gaps.iter().filter(|&&g| g > 2.5 * u && g < 8.0 * u).count()
        );
    }

    #[test]
    fn a_plan_that_is_not_sure_is_empty() {
        let u = 0.06;
        let gaps = vec![3.0 * u; 5];
        assert!(
            plan(&runs_with(u, &gaps), 2.0, 2.0).is_empty(),
            "too few stretches"
        );
        let gaps = vec![3.0 * u; 20];
        let r = runs_with(u, &gaps);
        assert!(plan(&r, 1.0, 1.0).is_empty(), "factor 1");
        assert!(plan(&r, f64::NAN, 1.0).is_empty(), "nonsense factor");
        assert!(!plan(&r, 2.0, 1.0).is_empty());
        // a dot that is not a dot (1 ms)
        assert!(plan(&runs_with(0.001, &gaps), 2.0, 2.0).is_empty());
    }

    #[test]
    fn the_stream_lengthens_a_gap_and_leaves_the_rest_bit_for_bit() {
        let x = signal(8000);
        let g = Gap {
            start: 3000,
            end: 4000,
            extra: 1000,
        };
        let mut f = Farnsworth::new();
        f.set_plan(vec![g]);
        let mut y = Vec::new();
        f.push_at(0, &x, &mut y);
        assert_eq!(y.len(), 9000);
        assert_eq!(&y[..3000], &x[..3000]);
        // the rest follows the gap
        assert_eq!(&y[5000..], &x[4000..]);
        assert_eq!(f.out_len(), 9000);
        // the map: before and after the gap one to one, inside it standing at the middle
        assert!((f.to_source(100.0) - 100.0).abs() < 1e-9);
        assert!((f.to_source(6000.0) - 5000.0).abs() < 1e-9);
        assert!((f.to_source(3500.0) - 3500.0).abs() <= 1.0);
        for fo in (3500..4500).step_by(50) {
            assert!((f.to_source(fo as f64) - 3500.0).abs() <= 1.0, "{fo}");
        }
        let mut last = -1.0;
        for fo in (0..9000).step_by(37) {
            let s = f.to_source(fo as f64);
            assert!(s >= last);
            last = s;
        }
    }

    #[test]
    fn the_blocks_do_not_change_a_bit_of_the_output() {
        let x = signal(20000);
        let plan = vec![
            Gap {
                start: 2000,
                end: 2900,
                extra: 450,
            },
            Gap {
                start: 9000,
                end: 10600,
                extra: 1600,
            },
            Gap {
                start: 15000,
                end: 15400,
                extra: 800,
            },
        ];
        let run = |block: usize| {
            let mut f = Farnsworth::new();
            f.set_plan(plan.clone());
            let mut y = Vec::new();
            for (k, b) in x.chunks(block).enumerate() {
                f.push_at((k * block) as u64, b, &mut y);
            }
            y
        };
        let a = run(4096);
        assert_eq!(a.len(), 20000 + 450 + 1600 + 800);
        for b in [1, 7, 400, 999] {
            assert_eq!(a, run(b), "block {b}");
        }
    }

    #[test]
    fn a_stream_that_starts_inside_a_gap_or_is_cut_in_it_is_played_as_it_is() {
        let x = signal(6000);
        let g = Gap {
            start: 2000,
            end: 3000,
            extra: 500,
        };
        // starts inside the gap
        let mut f = Farnsworth::new();
        f.set_plan(vec![g]);
        let mut y = Vec::new();
        f.push_at(2500, &x[2500..], &mut y);
        assert_eq!(y, x[2500..].to_vec());
        // cut inside the gap, then flushed
        let mut f = Farnsworth::new();
        f.set_plan(vec![g]);
        let mut y = Vec::new();
        f.push_at(0, &x[..2600], &mut y);
        f.flush(&mut y);
        assert_eq!(y, x[..2600].to_vec());
        // a jump back (the wrap of a loop) gives the held part as it is and begins again
        let mut f = Farnsworth::new();
        f.set_plan(vec![g]);
        let mut y = Vec::new();
        f.push_at(0, &x[..2600], &mut y);
        f.push_at(0, &x[..2000], &mut y);
        assert_eq!(&y[..2600], &x[..2600]);
        // no plan, no change
        let mut f = Farnsworth::new();
        let mut y = Vec::new();
        f.push_at(0, &x, &mut y);
        assert_eq!(y, x);
    }

    #[test]
    fn the_edges_of_a_stretched_gap_have_no_click() {
        // a key-up gap of low noise between two tone bursts
        let tone = |n: usize, p: usize| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    0.5 * ((2.0 * std::f64::consts::PI * 600.0 * (p + i) as f64 / 8000.0).sin()
                        as f32)
                })
                .collect()
        };
        let noise = |n: usize| -> Vec<f32> { signal(n).iter().map(|v| v * 0.05).collect() };
        let mut x = tone(2000, 0);
        x.extend(noise(1200));
        x.extend(tone(2000, 3200));
        let g = Gap {
            start: 2000,
            end: 3200,
            extra: 2400,
        };
        let mut f = Farnsworth::new();
        f.set_plan(vec![g]);
        let mut y = Vec::new();
        f.push_at(0, &x, &mut y);
        let jump = |v: &[f32], c: usize| {
            (c - 16..c + 16)
                .map(|i| (v[i] - v[i - 1]).abs())
                .fold(0.0f32, f32::max)
        };
        let (a, b) = (jump(&y, 2000), jump(&x, 2000));
        assert!(a <= 2.0 * b, "{a} {b}");
        let (a, b) = (jump(&y, 2000 + 3600), jump(&x, 3200));
        assert!(a <= 2.0 * b, "{a} {b}");
    }

    #[test]
    fn marks_tell_where_the_source_stands_still() {
        let x = signal(8000);
        let mut f = Farnsworth::new();
        f.set_plan(vec![Gap {
            start: 3000,
            end: 4000,
            extra: 1000,
        }]);
        let mut y = Vec::new();
        f.push_at(0, &x, &mut y);
        let m = f.marks(2000.0, 7000.0);
        assert_eq!(m.first().map(|m| (m.fo, m.flat)), Some((2000.0, false)));
        assert!(m.iter().any(|m| m.flat && (m.fo - 3500.0).abs() < 1.0));
        assert!(m
            .iter()
            .any(|m| !m.flat && (m.fo - 4500.0).abs() < 1.0 && (m.src - 3500.0).abs() < 1.0));
    }
}
