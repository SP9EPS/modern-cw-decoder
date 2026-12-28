//! Paths without a text: only the marks and gaps of the key, at every speed (SPEC §35, "Drogi bez tekstu"). They say where the
//! marks are, which operator it is, and which edges of the key are worth a look with a text.

use super::batch::{largest_sum, last_place, NOTHING};
use super::config::SecondConfig;
use super::evidence::Evidence;
use super::fist::{breaks, next_speeds, Durations, Elements, Lengths, DOT_S};
use super::signal::FB;
use super::tracks::Track;

/// `ln P` of the elements when nothing is known about the text: a mark is a dot or a dash, and what follows it is a gap inside a
/// character, a letter gap, a word gap or a break.
#[derive(Clone, Copy)]
pub(super) struct Prior {
    pub dot: f32,
    pub dash: f32,
    pub intra: f32,
    letter: f32,
    word: f32,
    over: f32,
    /// The start of a transmission.
    start: f32,
}

/// The speeds at which something is possible at every step.
struct Moments {
    first: Vec<u32>,
    speeds: Vec<u8>,
}

impl Moments {
    fn new(steps: usize) -> Moments {
        let mut first = Vec::with_capacity(steps + 2);
        first.push(0);
        Moments {
            first,
            speeds: Vec::new(),
        }
    }

    /// Ends the speeds of a step.
    fn end(&mut self) {
        self.first.push(self.speeds.len() as u32);
    }

    #[inline]
    fn at(&self, t: usize) -> &[u8] {
        &self.speeds[self.first[t] as usize..self.first[t + 1] as usize]
    }
}

/// The best scores of all edges of the key.
pub(super) struct Forward {
    /// The key goes down, the key goes up.
    down: Track,
    up: Track,
    /// Silence at every step after a break or from the start on; it never falls.
    silence: Vec<f32>,
    /// The best score with an element that ends at a step, by step and speed: a dot, a dash, a gap inside a character, a letter
    /// gap, a word gap.
    ends: Vec<[f32; 5]>,
    /// Which of these are only upper bounds of gaps that make no difference here, by bits.
    bounds: Vec<u8>,
    /// The score of the best path (0 = noise alone).
    pub total: f32,
    /// Its last edge and speed when the clip ends before the break after it does.
    last: Option<(usize, usize)>,
}

/// The edges of the key on all paths that are not much worse than the best one, and the best that can follow each of them.
pub(super) struct Region {
    pub prior: Prior,
    forward: Forward,
    /// How much worse (nats) a path through every step may be.
    margin: Vec<f32>,
    downs: Moments,
    ups: Moments,
    /// The best that can follow when the key goes down, when it goes up inside a character, and at the end of one.
    after_down: Track,
    after_part: Track,
    after_end: Track,
    after_silence: Vec<f32>,
}

impl Region {
    /// The speeds at which the key may go down at `t`, the slowest first.
    #[inline]
    pub fn downs(&self, t: usize) -> &[u8] {
        self.downs.at(t)
    }

    /// The speeds at which it may go up.
    #[inline]
    pub fn ups(&self, t: usize) -> &[u8] {
        self.ups.at(t)
    }

    /// The best that can follow when the key goes down at `t`; `NOTHING` when that is not possible, as with the others.
    #[inline(always)]
    pub fn after_down(&self, speed: usize, t: usize) -> f32 {
        self.after_down.get(speed, t)
    }

    /// The same when it goes up inside a character.
    #[inline(always)]
    pub fn after_part(&self, speed: usize, t: usize) -> f32 {
        self.after_part.get(speed, t)
    }

    /// The same when it goes up at the end of a character.
    #[inline(always)]
    pub fn after_end(&self, speed: usize, t: usize) -> f32 {
        self.after_end.get(speed, t)
    }

    /// The best that can follow silence at `t`.
    #[inline(always)]
    pub fn after_silence(&self, t: usize) -> f32 {
        self.after_silence[t]
    }

    /// `ln P` of the marks with the lengths `x` that end at `t` with the bounds `most` of their evidence, `NOTHING` where no mark
    /// is possible. `prior` = that of the kind of the mark.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn marks(
        &self,
        ev: &Evidence,
        speed: usize,
        t: usize,
        x: &Lengths,
        prior: f32,
        most: &[f32],
        out: &mut [f32],
    ) {
        let after = self.after_part(speed, t).max(self.after_end(speed, t));
        let need = self.forward.total - self.margin[t] - after - prior;
        let marks = self.forward.down.window(speed, t, x).iter();
        let marks = marks.zip(ev.marks(t, x)).zip(&x.ln_p).zip(most);
        for (out, (((before, e), p), most)) in out.iter_mut().zip(marks) {
            let possible = before + e + p >= need;
            *out = if possible { most + p } else { NOTHING };
        }
    }

    /// `ln P` of the gaps inside a character with the lengths `x` that end at `t`, `NOTHING` where no gap is possible.
    #[inline]
    pub fn gaps(&self, speed: usize, t: usize, x: &Lengths, out: &mut [f32]) {
        let need =
            self.forward.total - self.margin[t] - self.after_down(speed, t) - self.prior.intra;
        let before = self.forward.up.window(speed, t, x);
        for ((out, before), p) in out.iter_mut().zip(before).zip(&x.ln_p) {
            *out = if before + p >= need { *p } else { NOTHING };
        }
    }
}

/// The largest sum of three values at the same place.
#[inline(always)]
fn largest_of_three(a: &[f32], b: &[f32], c: &[f32]) -> f32 {
    const N: usize = 8;
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<N>(), b.as_chunks::<N>());
    let (c, c_rest) = c.as_chunks::<N>();
    let mut top = [NOTHING; N];
    for ((a, b), c) in a.iter().zip(b).zip(c) {
        for j in 0..N {
            top[j] = larger(a[j] + (b[j] + c[j]), top[j]);
        }
    }
    let rest = a_rest.iter().zip(b_rest).zip(c_rest);
    let rest = rest.map(|((a, b), c)| a + (b + c));
    top.into_iter().chain(rest).fold(NOTHING, larger)
}

/// Raises every score to the sum of `by` and `plus` where that is more.
#[inline(always)]
fn raise(score: &mut [f32], by: &[f32], plus: f32) {
    for (score, by) in score.iter_mut().zip(by) {
        let s = by + plus;
        *score = if s > *score { s } else { *score };
    }
}

/// The same for two values at every place.
#[inline(always)]
fn raise_by_two(score: &mut [f32], a: &[f32], b: &[f32], plus: f32) {
    for ((score, a), b) in score.iter_mut().zip(a).zip(b) {
        let s = a + b + plus;
        *score = if s > *score { s } else { *score };
    }
}

/// The larger one of two numbers.
#[inline(always)]
fn larger(x: f32, y: f32) -> f32 {
    if x > y {
        x
    } else {
        y
    }
}

/// `ln(e^a + e^b)`.
#[inline(always)]
fn ln_sum(a: f32, b: f32) -> f32 {
    let (a, b) = if a > b { (a, b) } else { (b, a) };
    if a - b > 20.0 {
        a
    } else {
        a + (b - a).exp().ln_1p()
    }
}

/// e^x for x <= 0, within 1 % down to -6 and within 20 % down to -15, 0 for a very small one.
#[inline(always)]
fn exp_near(x: f32) -> f32 {
    // (1 + x/64 + (x/64)²/2)^64
    let y = x * (1.0 / 64.0);
    let y = if y > -1.0 { y } else { -1.0 };
    let y = 1.0 + y * (1.0 + 0.5 * y);
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    let y = y * y;
    if y > 1e-12 {
        y
    } else {
        0.0
    }
}

/// The range that holds all values above 0.
#[inline(always)]
fn used(x: &[f32]) -> (usize, usize) {
    const N: usize = 16;
    // whole blocks without any first
    let empty = |x: &[f32; N]| !x.iter().fold(false, |any, x| any | (*x > 0.0));
    let blocks = x.as_chunks::<N>().0.iter();
    let skip = blocks.take_while(|x| empty(x)).count() * N;
    let first = x[skip..].iter().position(|x| *x > 0.0);
    let Some(first) = first.map(|i| i + skip) else {
        return (x.len(), x.len());
    };
    let blocks = x.as_rchunks::<N>().1.iter().rev();
    let keep = x.len() - blocks.take_while(|x| empty(x)).count() * N;
    let end = x[..keep].iter().rposition(|x| *x > 0.0);
    (first, end.map_or(first, |i| i + 1))
}

/// The largest value, `NOTHING` without one.
#[inline(always)]
fn largest(x: &[f32]) -> f32 {
    const N: usize = 16;
    let (x, rest) = x.as_chunks::<N>();
    let mut top = [NOTHING; N];
    for x in x {
        for j in 0..N {
            top[j] = larger(x[j], top[j]);
        }
    }
    top.iter().chain(rest).copied().fold(NOTHING, larger)
}

/// The chances of the lengths of an element, that of the longest one first.
struct Chances {
    longest: usize,
    p: Vec<f32>,
}

impl Chances {
    /// The lengths up to `most` (steps), all with the chance `ln P = prior` besides their own.
    fn new(x: &Lengths, prior: f32, most: usize) -> Chances {
        let longer = x.longest().saturating_sub(most).min(x.ln_p.len());
        let chance = |p: &f32| -> f32 {
            let p = (p + prior).exp();
            if p > 1e-9 {
                p
            } else {
                0.0
            }
        };
        Chances {
            longest: x.longest() - longer,
            p: x.ln_p[longer..].iter().map(chance).collect(),
        }
    }

    /// The sum over all lengths of the products of `a`, `b` and the chance of the length; both rows end with the length 1, and
    /// `b` has no values outside the range `used`.
    #[inline(always)]
    fn sum(&self, a: &[f32], b: &[f32], used: (usize, usize)) -> f32 {
        const N: usize = 8;
        // the place of the longest one, which may lie before the start of the rows
        let at = a.len() as isize - self.longest as isize;
        let first = (used.0 as isize).max(at);
        let end = (used.1 as isize).min(at + self.p.len() as isize);
        if first >= end {
            return 0.0;
        }
        let p = &self.p[(first - at) as usize..(end - at) as usize];
        let (a, b) = (
            &a[first as usize..end as usize],
            &b[first as usize..end as usize],
        );
        let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<N>(), b.as_chunks::<N>());
        let (p, p_rest) = p.as_chunks::<N>();
        let mut sum = [0f32; N];
        for ((a, b), p) in a.iter().zip(b).zip(p) {
            for j in 0..N {
                sum[j] += a[j] * b[j] * p[j];
            }
        }
        let rest = a_rest.iter().zip(b_rest).zip(p_rest);
        let rest: f32 = rest.map(|((a, b), p)| a * b * p).sum();
        sum.iter().sum::<f32>() + rest
    }
}

/// The keying of one operator at some speeds.
pub(super) struct Keying<'a> {
    ev: &'a Evidence,
    wpms: &'a [f64],
    lengths: &'a [Durations],
    /// Cost of a step of the speed between two characters, and of any change of it between two words.
    tempo: f32,
    leap: f32,
    prior: Prior,
    /// Shortest break at every speed (steps).
    rest: Vec<usize>,
    /// The longest element (steps).
    longest: usize,
}

impl<'a> Keying<'a> {
    /// `tempo` = cost of a step of the speed between two characters (nats).
    pub fn new(
        ev: &'a Evidence,
        wpms: &'a [f64],
        lengths: &'a [Durations],
        tempo: f64,
        cfg: &SecondConfig,
    ) -> Keying<'a> {
        let longest = |d: &Durations| {
            let gap = d.word.longest().max(d.letter.longest());
            gap.max(d.dash.longest())
        };
        Keying {
            ev,
            wpms,
            lengths,
            tempo: tempo as f32,
            leap: cfg.leap as f32,
            prior: Prior {
                dot: -0.6,
                dash: -0.8,
                intra: -0.41,
                letter: -1.3,
                word: -2.8,
                over: -3.1,
                start: -(cfg.start_cost + (wpms.len() as f64).ln()) as f32,
            },
            rest: breaks(wpms, ev.h, cfg),
            longest: lengths.iter().map(longest).max().unwrap_or(1),
        }
    }

    /// Cost of a change from the speed `a` to `b` between two characters.
    #[inline(always)]
    fn change(&self, a: usize, b: usize) -> f32 {
        self.tempo * a.abs_diff(b) as f32
    }

    fn track(&self) -> Track {
        Track::new(self.wpms.len(), self.ev.steps + 1, self.longest)
    }

    /// The best scores of all edges, without those that are more than `dead` (nats) below the best one so far.
    pub fn forward(&self, dead: f64) -> Forward {
        let (steps, speeds, prior) = (self.ev.steps, self.wpms.len(), &self.prior);
        let dead = dead as f32;
        let (mut down, mut up) = (self.track(), self.track());
        let mut silence = vec![0f32; steps + 1];
        let mut ends = vec![[NOTHING; 5]; speeds * (steps + 1)];
        // the last step at which the key went down and up, by speed: after the longest element nothing ends any more
        let (mut last_down, mut last_up) = (vec![None; speeds], vec![None; speeds]);
        let open = |last: Option<usize>, t: usize, x: &Lengths| -> bool {
            last.is_some_and(|last| t <= last + x.longest())
        };
        let mut words = vec![NOTHING; speeds];
        // A gap is no better than the best end of a mark so far with the likeliest length. Most gaps between words, whose windows
        // are the longest, are ruled out by this without a look at each length.
        let mut bounds = vec![0u8; speeds * (steps + 1)];
        let mut best_up = vec![NOTHING; speeds * (steps + 1)];
        let likeliest = |x: &Lengths| x.ln_p.iter().copied().fold(NOTHING, larger);
        let likeliest: Vec<[f32; 2]> = self
            .lengths
            .iter()
            .map(|l| [likeliest(&l.letter), likeliest(&l.word)])
            .collect();
        let mut top = 0f32;
        for t in 0..=steps {
            let ends = &mut ends[t * speeds..(t + 1) * speeds];
            let bounds = &mut bounds[t * speeds..(t + 1) * speeds];
            let mut quiet = if t > 0 { silence[t - 1] } else { 0.0 };
            for (v, &rest) in self.rest.iter().enumerate() {
                if t >= rest {
                    quiet = quiet.max(up.get(v, t - rest) + prior.over);
                }
            }
            silence[t] = quiet;
            top = top.max(quiet);

            // the key goes up
            for (v, l) in self.lengths.iter().enumerate() {
                if !open(last_down[v], t, &l.dash) && !open(last_down[v], t, &l.dot) {
                    continue;
                }
                let mark = |x| largest_of_three(down.window(v, t, x), self.ev.marks(t, x), &x.ln_p);
                let (dot, dash) = (mark(&l.dot) + prior.dot, mark(&l.dash) + prior.dash);
                let s = dot.max(dash);
                if s > top - dead {
                    top = top.max(s);
                    up.set(v, t, s);
                    (ends[v][0], ends[v][1]) = (dot, dash);
                    last_up[v] = Some(t);
                }
            }

            for v in 0..speeds {
                let before = if t > 0 {
                    best_up[(t - 1) * speeds + v]
                } else {
                    NOTHING
                };
                best_up[t * speeds + v] = larger(up.get(v, t), before);
            }

            // the key goes down: after a gap inside a character, after one between characters or words, after silence
            let gap = |v: usize, x: &Lengths| -> f32 {
                if open(last_up[v], t, x) {
                    largest_sum(up.window(v, t, x), &x.ln_p)
                } else {
                    NOTHING
                }
            };
            let bound = |v: usize, x: &Lengths, p: f32| -> f32 {
                match t.checked_sub(x.first) {
                    Some(t) if open(last_up[v], t + x.first, x) => best_up[t * speeds + v] + p,
                    _ => NOTHING,
                }
            };
            // what is not above this decides nothing: the key may go down after silence as well, or not at all
            let floor = (quiet + prior.start).max(top - dead);
            let mut leap = NOTHING;
            for (v, l) in self.lengths.iter().enumerate() {
                let [letter, word] = likeliest[v];
                let mut best = NOTHING;
                ends[v][3] = bound(v, &l.letter, letter) + prior.letter;
                if ends[v][3] > floor.max(leap) {
                    ends[v][3] = gap(v, &l.letter) + prior.letter;
                    best = ends[v][3];
                } else {
                    bounds[v] |= 1 << 3;
                }
                let most = bound(v, &l.word, word) + prior.word;
                ends[v][4] = most;
                if most > floor.max(leap) && (most > best || most - self.leap > floor.max(leap)) {
                    ends[v][4] = gap(v, &l.word) + prior.word;
                    best = best.max(ends[v][4]);
                    leap = leap.max(ends[v][4] - self.leap);
                } else {
                    bounds[v] |= 1 << 4;
                }
                words[v] = best;
            }
            let begin = (quiet + prior.start).max(leap);
            for (v, l) in self.lengths.iter().enumerate() {
                let mut s = gap(v, &l.intra) + prior.intra;
                ends[v][2] = s;
                for u in next_speeds(v, speeds) {
                    s = s.max(words[u] - self.change(u, v));
                }
                let s = s.max(begin);
                if s > top - dead {
                    down.set(v, t, s);
                    last_down[v] = Some(t);
                }
            }
        }
        // the clip may end before the break after the last character does
        let (mut total, mut last) = (silence[steps], None);
        for (v, &rest) in self.rest.iter().enumerate() {
            for g in 0..rest.min(steps) {
                let s = up.get(v, steps - g) + prior.over;
                if s > total {
                    (total, last) = (s, Some((steps - g, v)));
                }
            }
        }
        Forward {
            down,
            up,
            silence,
            ends,
            bounds,
            total,
            last,
        }
    }

    /// `ln` of the sum over all paths: near the limit of what can be heard no single one says much. Every step has its own
    /// scale, so that the sums need no logarithms.
    pub fn sum(&self) -> f32 {
        let (steps, speeds, prior) = (self.ev.steps, self.wpms.len(), &self.prior);
        let longest_mark = self.ev.row(0).len();
        let margin = self.longest;
        let chances: Vec<[Chances; 5]> = self
            .lengths
            .iter()
            .map(|l| {
                [
                    Chances::new(&l.dot, prior.dot, longest_mark),
                    Chances::new(&l.dash, prior.dash, longest_mark),
                    Chances::new(&l.intra, prior.intra, margin),
                    Chances::new(&l.letter, prior.letter, margin),
                    Chances::new(&l.word, prior.word, margin),
                ]
            })
            .collect();
        // any speed may follow a word at the cost of a leap; a near one often costs less, and then only the rest counts
        let change = [0, 1, 2, 3].map(|k| (-self.change(0, k)).exp());
        let leap = (-self.leap).exp();
        let near = change.map(|x| larger(x - leap, 0.0));
        // the edges over the largest one of their step, by speed, and `ln` of that one
        let row = margin + steps + 1;
        let (mut down, mut up) = (vec![0f32; speeds * row], vec![0f32; speeds * row]);
        let (mut down_scale, mut up_scale) = (vec![NOTHING; row], vec![NOTHING; row]);
        let mut silence = 0f32;
        let mut before = vec![0f32; margin.max(longest_mark)];
        let mut now = vec![0f32; speeds];
        let (mut letters, mut words) = (now.clone(), now.clone());
        // the values of a step over the largest one, which is returned
        let scaled = |now: &[f32], out: &mut [f32], i: usize| -> f32 {
            let best = now.iter().copied().fold(0.0, larger);
            if best > 0.0 {
                for (v, x) in now.iter().enumerate() {
                    let x = x / best;
                    out[v * row + i] = if x > 1e-12 { x } else { 0.0 };
                }
            }
            best
        };
        for t in 0..=steps {
            let i = margin + t;
            for (v, &rest) in self.rest.iter().enumerate() {
                if t >= rest {
                    let x = up[v * row + i - rest];
                    if x > 0.0 {
                        silence = ln_sum(silence, up_scale[i - rest] + prior.over + x.ln());
                    }
                }
            }
            // the marks that end now
            let marks = self.ev.row(t);
            let n = marks.len().min(margin);
            let (marks, at) = (&marks[marks.len() - n..], i - n);
            let scale = &down_scale[at..i];
            let top = largest_sum(marks, scale);
            if top > -1e29 {
                for ((x, a), b) in before[..n].iter_mut().zip(marks).zip(scale) {
                    *x = exp_near(a + b - top);
                }
                let range = used(&before[..n]);
                for (v, [dot, dash, ..]) in chances.iter().enumerate() {
                    let line = &down[v * row + at..v * row + i];
                    now[v] =
                        dot.sum(line, &before[..n], range) + dash.sum(line, &before[..n], range);
                }
                let best = scaled(&now, &mut up, i);
                if best > 0.0 {
                    up_scale[i] = top + best.ln();
                }
            }
            // the gaps that end now
            let at = i - margin;
            let begin = silence + prior.start;
            let scale = &up_scale[at..i];
            let top = larger(begin, largest(scale));
            for (x, a) in before[..margin].iter_mut().zip(scale) {
                *x = exp_near(a - top);
            }
            let range = used(&before[..margin]);
            let begin = exp_near(begin - top);
            let mut leaps = 0f32;
            for (v, [_, _, intra, letter, word]) in chances.iter().enumerate() {
                let line = &up[v * row + at..v * row + i];
                letters[v] = letter.sum(line, &before[..margin], range);
                words[v] = word.sum(line, &before[..margin], range);
                leaps += words[v];
                now[v] = intra.sum(line, &before[..margin], range) + begin;
            }
            for (v, now) in now.iter_mut().enumerate() {
                *now += leaps * leap;
                for u in next_speeds(v, speeds) {
                    let steps = v.abs_diff(u);
                    *now += letters[u] * change[steps] + words[u] * near[steps];
                }
            }
            let best = scaled(&now, &mut down, i);
            if best > 0.0 {
                down_scale[i] = top + best.ln();
            }
        }
        // the clip may end before the break after the last character does
        let mut total = silence;
        for (v, &rest) in self.rest.iter().enumerate() {
            for g in 0..rest.min(steps) {
                let i = margin + steps - g;
                let x = up[v * row + i];
                if x > 0.0 {
                    total = ln_sum(total, up_scale[i] + prior.over + x.ln());
                }
            }
        }
        total
    }

    /// The elements of the best path.
    pub fn path(&self, f: &Forward) -> Elements {
        let (h, speeds, prior) = (self.ev.h, self.wpms.len(), &self.prior);
        // the last transmission that is over at a step: its last edge and speed
        let last = |t: usize| -> Option<(usize, usize)> {
            let s = f.silence[t];
            if s <= 0.0 {
                return None;
            }
            let t = f.silence[..=t].partition_point(|x| *x < s);
            let ends = |v: usize, rest: usize| t >= rest && f.up.get(v, t - rest) + prior.over == s;
            let v = (0..speeds).find(|&v| ends(v, self.rest[v]))?;
            Some((t - self.rest[v], v))
        };
        let mut e = Elements::default();
        // the lengths of all elements in dots (squared weights), and in steps, for the best fit of a machine, by speed
        let mut units = vec![0f64; speeds];
        let mut taken = vec![0f64; speeds];
        let mut next = f.last.or_else(|| last(self.ev.steps));
        while let Some((end, v)) = next {
            let (l, dot) = (&self.lengths[v], self.dot(v));
            // the mark that ends here; the shortest one when some are as good
            let mark = |x: &Lengths, prior: f32| -> (f32, usize) {
                let (before, marks) = (f.down.window(v, end, x), self.ev.marks(end, x));
                let mut best = (NOTHING, 0);
                for (i, ((a, b), p)) in before.iter().zip(marks).zip(&x.ln_p).enumerate() {
                    let s = a + (b + p);
                    if s >= best.0 {
                        best = (s, i);
                    }
                }
                (best.0 + prior, x.longest() - best.1)
            };
            let (a, b) = (mark(&l.dot, prior.dot), mark(&l.dash, prior.dash));
            let (length, dash) = if a.0 >= b.0 {
                (a.1, false)
            } else {
                (b.1, true)
            };
            let t = end - length;
            e.marks.push((t * h, end * h));
            let of = if dash { &mut e.dashes } else { &mut e.dots };
            of.push(length as f64 / dot);
            let n = if dash { 3.0 } else { 1.0 };
            units[v] += n * n;
            taken[v] += n * length as f64;
            e.slowest = e.slowest.min(self.wpms[v]);
            e.fastest = e.fastest.max(self.wpms[v]);

            // what was before it
            let s = f.down.get(v, t);
            let gap = |u: usize, x: &Lengths| -> (f32, usize) {
                let before = f.up.window(u, t, x);
                let s = largest_sum(before, &x.ln_p);
                let place = last_place(before, &x.ln_p, s).unwrap_or(0);
                (s, x.longest() - place)
            };
            let (inside, length) = gap(v, &l.intra);
            if inside + prior.intra == s {
                e.intra.push(length as f64 / dot);
                units[v] += 1.0;
                taken[v] += length as f64;
                next = Some((t - length, v));
                continue;
            }
            if s == f.silence[t] + prior.start {
                next = last(t);
                continue;
            }
            let mut best = (NOTHING, 0, 0, false);
            for (u, l) in self.lengths.iter().enumerate() {
                let far = !next_speeds(v, speeds).contains(&u);
                let change = if far { -NOTHING } else { self.change(u, v) };
                let gaps = [
                    (&l.letter, prior.letter, change),
                    (&l.word, prior.word, change.min(self.leap)),
                ];
                for (k, (x, prior, cost)) in gaps.into_iter().enumerate() {
                    let (s, length) = gap(u, x);
                    let s = s + prior - cost;
                    if s > best.0 {
                        best = (s, u, length, k == 1);
                    }
                }
            }
            let (_, u, length, word) = best;
            if length == 0 || length > t {
                break;
            }
            let of = if word { &mut e.word } else { &mut e.letter };
            of.push(length as f64 / self.dot(u));
            next = Some((t - length, u));
        }
        e.marks.reverse();
        let most = (0..speeds).fold(0, |a, b| if units[b] > units[a] { b } else { a });
        if units.get(most).is_some_and(|x| *x > 0.0) {
            e.usual = self.wpms[most];
            // the speed of a machine that fits the lengths at this speed and its neighbours best
            let near = most.saturating_sub(1)..(most + 2).min(speeds);
            let sum = |x: &[f64]| x[near.clone()].iter().sum::<f64>();
            let speed = DOT_S * FB / h as f64 * sum(&units) / sum(&taken);
            let close = (speed / e.usual).ln().abs() < 0.08;
            e.speed = if close { speed } else { e.usual };
        }
        e
    }

    /// Length of a dot (steps).
    fn dot(&self, speed: usize) -> f64 {
        DOT_S / self.wpms[speed] * FB / self.ev.h as f64
    }

    /// The edges of all paths that are at most `margin` (nats, by step) worse than the best one. The scores `f` have to be those
    /// for a `dead` that is larger than all margins.
    pub fn region(&self, f: Forward, margin: Vec<f32>) -> Region {
        let (steps, speeds, prior) = (self.ev.steps, self.wpms.len(), &self.prior);
        let (mut down, mut part, mut end) = (self.track(), self.track(), self.track());
        let mut silence = vec![0f32; steps + 1];
        for t in (0..=steps).rev() {
            // an edge on no path within the margin needs no way on
            let least = f.total - margin[t];
            let ends = &f.ends[t * speeds..(t + 1) * speeds];
            // whether a gap that ends here lies on such a path, with the best that can follow it
            let near = |v: usize, k: usize, x: &Lengths, prior: f32, after: f32| -> bool {
                ends[v][k] + after > least
                    && (f.bounds[t * speeds + v] & 1 << k == 0
                        || largest_sum(f.up.window(v, t, x), &x.ln_p) + prior + after > least)
            };

            // the key goes down: all that follows is known by now
            let mut quiet = if t < steps { silence[t + 1] } else { 0.0 };
            let (mut any, mut leap) = (false, NOTHING);
            for v in 0..speeds {
                let after = down.get(v, t);
                if f.down.get(v, t) + after <= least {
                    down.set(v, t, NOTHING);
                    continue;
                }
                any = true;
                quiet = quiet.max(after + prior.start);
                leap = leap.max(after - self.leap);
            }
            silence[t] = quiet;
            if any {
                for (v, l) in self.lengths.iter().enumerate() {
                    let after = down.get(v, t);
                    let mut other = NOTHING;
                    for u in next_speeds(v, speeds) {
                        other = other.max(down.get(u, t) - self.change(u, v));
                    }
                    if ends[v][2] + after > least {
                        let x = &l.intra;
                        raise(part.window_mut(v, t, x), &x.ln_p, after + prior.intra);
                    }
                    let x = &l.letter;
                    if near(v, 3, x, prior.letter, other) {
                        raise(end.window_mut(v, t, x), &x.ln_p, other + prior.letter);
                    }
                    let other = other.max(leap);
                    let x = &l.word;
                    if near(v, 4, x, prior.word, other) {
                        raise(end.window_mut(v, t, x), &x.ln_p, other + prior.word);
                    }
                }
            }

            // the key goes up, inside a character or at the end of one
            for (v, l) in self.lengths.iter().enumerate() {
                let over = t + self.rest[v];
                let over = if over <= steps { silence[over] } else { 0.0 };
                let after_end = end.get(v, t).max(over + prior.over);
                let after = part.get(v, t).max(after_end);
                if f.up.get(v, t) + after <= least {
                    part.set(v, t, NOTHING);
                    end.set(v, t, NOTHING);
                    continue;
                }
                end.set(v, t, after_end);
                for (k, x, prior) in [(0, &l.dot, prior.dot), (1, &l.dash, prior.dash)] {
                    if ends[v][k] + after > least {
                        let marks = self.ev.marks(t, x);
                        raise_by_two(down.window_mut(v, t, x), marks, &x.ln_p, after + prior);
                    }
                }
            }
        }
        let (mut downs, mut ups) = (Moments::new(steps), Moments::new(steps));
        for (t, margin) in margin.iter().enumerate() {
            let least = f.total - margin;
            for v in 0..speeds {
                if f.down.get(v, t) + down.get(v, t) > least {
                    downs.speeds.push(v as u8);
                }
                if f.up.get(v, t) + part.get(v, t).max(end.get(v, t)) > least {
                    ups.speeds.push(v as u8);
                }
            }
            downs.end();
            ups.end();
        }
        Region {
            prior: self.prior,
            forward: f,
            margin,
            downs,
            ups,
            after_down: down,
            after_part: part,
            after_end: end,
            after_silence: silence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fist::{classes, durations, ANYBODY};
    use super::super::signal::tests::noise;
    use super::super::signal::Cx;
    use super::super::tests::keyed;
    use super::*;

    const WPMS: [f64; 5] = [20.0, 22.0, 24.0, 26.0, 28.0];

    /// Calls `f` with the keying of a channel with noise of the variance 2e-4, a tone of the amplitude 0.03 where the key is
    /// down, and lengths of anybody on a lattice of 4 ms.
    fn with_keying(key: &[bool], f: impl Fn(&Keying)) {
        with_settings(key, &SecondConfig::default(), f);
    }

    fn with_settings(key: &[bool], cfg: &SecondConfig, f: impl Fn(&Keying)) {
        let b: Vec<Cx> = key
            .iter()
            .zip(noise(0.01, key.len(), 11))
            .map(|(k, n)| Cx {
                re: n.re + if *k { 0.03 } else { 0.0 },
                im: n.im,
            })
            .collect();
        let lengths = [durations(&WPMS, &classes()[ANYBODY], 2, cfg)];
        let (v, amp) = (vec![2e-4; b.len()], vec![0.03; b.len()]);
        let ev = Evidence::new(&b, &v, &amp, 2, &lengths, cfg);
        f(&Keying::new(&ev, &WPMS, &lengths[0], 2.5, cfg));
    }

    #[test]
    fn the_marks_of_a_keyed_tone_are_found() {
        // 24 WPM: dots of 50 ms
        let (key, marks) = keyed("CQ K1ABC", 25);
        with_keying(&key, |k| {
            let f = k.forward(25.0);
            let e = k.path(&f);
            assert!(f.total > 100.0, "{}", f.total);
            assert_eq!(e.marks.len(), marks.len());
            for (x, y) in e.marks.iter().zip(&marks) {
                let near = x.0.abs_diff(y.0) <= 6 && x.1.abs_diff(y.1) <= 6;
                assert!(near, "{x:?} {y:?}");
            }
            assert_eq!(e.dots.len() + e.dashes.len(), marks.len());
            assert_eq!((e.letter.len(), e.word.len()), (5, 1));
            assert_eq!(e.intra.len(), marks.len() - 7);
            assert!(e.slowest >= 20.0 && e.fastest <= 28.0);
            let mean = e.dashes.iter().sum::<f64>() / e.dashes.len() as f64;
            assert!((mean - 3.0).abs() < 0.4, "{mean}");
            // the speed is known better than the step between two speeds
            assert!((e.usual - 24.0).abs() < 2.1 && (e.speed - 24.0).abs() < 0.7);
        });
    }

    #[test]
    fn noise_has_no_marks() {
        for key in [vec![false; 3000], Vec::new()] {
            with_keying(&key, |k| {
                let f = k.forward(25.0);
                let e = k.path(&f);
                assert!(f.total.abs() < 1e-9 && e.marks.is_empty());
                assert!(e.speed.abs() < 1e-9 && e.usual.abs() < 1e-9);
            });
        }
    }

    /// `ln` of the sum over all paths, one path at a time in double precision.
    fn exact_sum(k: &Keying) -> f64 {
        fn ln_sum(x: impl Iterator<Item = f64> + Clone) -> f64 {
            let top = x.clone().fold(-1e30, f64::max);
            top + x.map(|a| (a - top).exp()).sum::<f64>().ln()
        }
        let (steps, speeds, prior) = (k.ev.steps, k.wpms.len(), &k.prior);
        let m = k.longest;
        let mut down = vec![vec![-1e30; steps + 1 + m]; speeds];
        let mut up = down.clone();
        let mut silence = 0f64;
        for t in 0..=steps {
            let over = (0..speeds).filter(|&v| t >= k.rest[v]);
            let over = over.map(|v| up[v][m + t - k.rest[v]] + f64::from(prior.over));
            silence = ln_sum(over.chain([silence]));
            let sum = |line: &[f64], x: &Lengths, marks: Option<&[f32]>, prior: f32| {
                let line = &line[m + t - x.longest()..][..x.ln_p.len()];
                let each = line.iter().zip(&x.ln_p).enumerate();
                ln_sum(each.map(|(i, (a, p))| {
                    a + f64::from(p + prior) + marks.map_or(0.0, |x| f64::from(x[i]))
                }))
            };
            for (v, l) in k.lengths.iter().enumerate() {
                let dot = sum(&down[v], &l.dot, Some(k.ev.marks(t, &l.dot)), prior.dot);
                let dash = sum(&down[v], &l.dash, Some(k.ev.marks(t, &l.dash)), prior.dash);
                up[v][m + t] = ln_sum([dot, dash].into_iter());
            }
            let letter: Vec<f64> = (0..speeds)
                .map(|v| sum(&up[v], &k.lengths[v].letter, None, prior.letter))
                .collect();
            let word: Vec<f64> = (0..speeds)
                .map(|v| sum(&up[v], &k.lengths[v].word, None, prior.word))
                .collect();
            for v in 0..speeds {
                let mut all = vec![
                    sum(&up[v], &k.lengths[v].intra, None, prior.intra),
                    silence + f64::from(prior.start),
                ];
                for u in 0..speeds {
                    let mut cost = f64::from(k.leap);
                    if next_speeds(v, speeds).contains(&u) {
                        let change = f64::from(k.change(u, v));
                        all.push(letter[u] - change);
                        cost = cost.min(change);
                    }
                    all.push(word[u] - cost);
                }
                down[v][m + t] = ln_sum(all.into_iter());
            }
        }
        let last = (0..speeds).flat_map(|v| {
            let up = &up;
            (0..k.rest[v].min(steps)).map(move |g| up[v][m + steps - g] + f64::from(prior.over))
        });
        ln_sum(last.collect::<Vec<_>>().into_iter().chain([silence]))
    }

    #[test]
    fn the_sum_over_all_paths_is_right() {
        for (text, dot) in [("CQ K1ABC", 25), ("5NN", 21), ("", 25)] {
            let (key, _) = keyed(text, dot);
            with_keying(&key, |k| {
                let (sum, exact) = (f64::from(k.sum()), exact_sum(k));
                assert!((sum - exact).abs() < 0.3, "{text}: {sum} {exact}");
                // all of them together are worth more than the best one
                assert!(sum >= f64::from(k.forward(1e4).total) - 0.05);
            });
        }
    }

    #[test]
    fn the_gaps_that_are_left_out_decide_nothing() {
        let (key, _) = keyed("CQ K1ABC 5NN", 25);
        with_keying(&key, |k| {
            let speeds = k.wpms.len();
            for dead in [5.0, 25.0, 1e4] {
                let f = k.forward(dead);
                let (mut left_out, mut too_low, mut top) = (0, 0, 0f32);
                for t in 0..=k.ev.steps {
                    // the best score so far: the limit is `dead` below it
                    top = (0..speeds).fold(top.max(f.silence[t]), |a, v| a.max(f.up.get(v, t)));
                    let gap = |v: usize, x: &Lengths| largest_sum(f.up.window(v, t, x), &x.ln_p);
                    let all = k.lengths.iter().enumerate().map(|(v, l)| {
                        let letter = gap(v, &l.letter) + k.prior.letter;
                        (letter, gap(v, &l.word) + k.prior.word)
                    });
                    let all: Vec<(f32, f32)> = all.collect();
                    for (v, (letter, word)) in all.iter().enumerate() {
                        let i = t * speeds + v;
                        for (kind, exact) in [(3, *letter), (4, *word)] {
                            if f.bounds[i] & 1 << kind != 0 {
                                left_out += 1;
                                assert!(f.ends[i][kind] >= exact);
                            } else {
                                assert_eq!(f.ends[i][kind].to_bits(), exact.to_bits());
                            }
                        }
                        // the score when no gap is left out; it is not set when it is too low
                        let start = f.silence[t] + k.prior.start;
                        let intra = gap(v, &k.lengths[v].intra) + k.prior.intra;
                        let near = |u: usize| all[u].0.max(all[u].1) - k.change(u, v);
                        let near = next_speeds(v, speeds).map(near);
                        let far = all.iter().map(|x| x.1 - k.leap);
                        let s = near.chain(far).fold(start.max(intra), f32::max);
                        let down = f.down.get(v, t);
                        if down == NOTHING {
                            too_low += 1;
                            assert!(s <= top - dead as f32, "{dead} {t} {v}: {s} {top}");
                        } else {
                            assert_eq!(down.to_bits(), s.to_bits());
                        }
                    }
                }
                // a good part of the two gaps of every step and speed
                assert!(3 * left_out > 2 * k.ev.steps * speeds, "{left_out}");
                // the limit acts, but for the last one, which is far below all scores
                assert_eq!(too_low > 100, dead < 1e3, "{dead}: {too_low}");
            }
        });
    }

    #[test]
    fn the_region_is_the_same_when_no_gap_is_left_out() {
        let (key, _) = keyed("CQ K1ABC 5NN", 25);
        with_keying(&key, |k| {
            let (steps, speeds) = (k.ev.steps, k.wpms.len());
            // the margin differs from step to step
            let margin: Vec<f32> = (0..=steps).map(|t| 0.5 + (t * 7 % 23) as f32).collect();
            let fast = k.region(k.forward(40.0), margin.clone());
            let mut f = k.forward(40.0);
            for t in 0..=steps {
                for (v, l) in k.lengths.iter().enumerate() {
                    let gap = |x: &Lengths| largest_sum(f.up.window(v, t, x), &x.ln_p);
                    let exact = [gap(&l.letter) + k.prior.letter, gap(&l.word) + k.prior.word];
                    f.ends[t * speeds + v][3..].copy_from_slice(&exact);
                }
            }
            f.bounds.fill(0);
            let plain = k.region(f, margin);
            for t in 0..=steps {
                assert_eq!((fast.downs(t), fast.ups(t)), (plain.downs(t), plain.ups(t)));
                let silence = |r: &Region| r.after_silence[t].to_bits();
                assert_eq!(silence(&fast), silence(&plain));
                for v in 0..speeds {
                    let after = |r: &Region| {
                        [&r.after_down, &r.after_part, &r.after_end].map(|x| x.get(v, t).to_bits())
                    };
                    assert_eq!(after(&fast), after(&plain), "{t} {v}");
                }
            }
        });
    }

    #[test]
    fn the_region_holds_the_best_path_and_all_that_are_nearly_as_good() {
        let (key, marks) = keyed("CQ K1ABC", 25);
        with_keying(&key, |k| {
            let steps = k.ev.steps;
            let e = k.path(&k.forward(40.0));
            let mut edges = Vec::new();
            for margin in [15.0f32, 1.0, 0.01] {
                let r = k.region(k.forward(40.0), vec![margin; steps + 1]);
                let mut n = 0;
                for t in 0..=steps {
                    for (down, speeds) in [(true, r.downs(t)), (false, r.ups(t))] {
                        n += speeds.len();
                        for v in speeds.iter().map(|v| usize::from(*v)) {
                            let whole = if down {
                                r.forward.down.get(v, t) + r.after_down(v, t)
                            } else {
                                let after = r.after_part(v, t).max(r.after_end(v, t));
                                r.forward.up.get(v, t) + after
                            };
                            // no path is better than the best one, and all are within the margin
                            assert!(whole < r.forward.total + 0.01, "{whole}");
                            assert!(whole > r.forward.total - margin);
                        }
                    }
                }
                // the edges of the best path are among them
                for (from, to) in &e.marks {
                    assert!(!r.downs(from / 2).is_empty() && !r.ups(to / 2).is_empty());
                }
                edges.push(n);
            }
            assert!(edges[0] > edges[1] && edges[1] > edges[2] && edges[2] >= 2 * marks.len());
        });
        // in noise there is no edge that is as good as nothing
        with_keying(&vec![false; 2000], |k| {
            let r = k.region(k.forward(40.0), vec![1.0; k.ev.steps + 1]);
            assert!((0..=1000).all(|t| r.downs(t).is_empty() && r.ups(t).is_empty()));
            assert!((0..=1000).all(|t| r.after_silence(t).abs() < 1e-6));
        });
    }

    #[test]
    fn only_marks_and_gaps_within_the_margin_are_possible() {
        let (key, marks) = keyed("K", 25);
        with_keying(&key, |k| {
            let r = k.region(k.forward(40.0), vec![5.0; k.ev.steps + 1]);
            // the first dash, a gap and the dot after it, at the speed of the text
            let (v, l) = (2, &k.lengths[2]);
            let (end, next) = (marks[0].1 / 2, marks[1].0 / 2);
            let most = vec![1000.0; l.dash.ln_p.len()];
            let mut out = most.clone();
            r.marks(k.ev, v, end, &l.dash, r.prior.dash, &most, &mut out);
            let place = l.dash.longest() - (marks[0].1 - marks[0].0) / 2;
            assert!((out[place] - 1000.0 - l.dash.ln_p[place]).abs() < 1e-3);
            assert!(out[0] <= NOTHING && out[out.len() - 1] <= NOTHING);
            let mut out = vec![0.0; l.intra.ln_p.len()];
            r.gaps(v, next, &l.intra, &mut out);
            let place = l.intra.longest() - (next - end);
            assert!((out[place] - l.intra.ln_p[place]).abs() < 1e-6);
            assert!(out[0] <= NOTHING);
        });
    }

    #[test]
    fn a_change_of_the_speed_between_two_words_has_its_own_cost() {
        // "K1ABC" at 28 WPM, "TU" at 20 WPM: four steps of the speed, more than there may be between two characters
        let (first, _) = keyed("K1ABC", 21);
        let (second, _) = keyed("TU", 30);
        let mut key = first[..first.len() - 500 + 5 * 21].to_vec();
        key.extend(&second[500..]);
        // the start of a second transmission has to be dearer than that
        let total = [6.0, 1e30].map(|leap| {
            let cfg = SecondConfig {
                start_cost: 60.0,
                leap,
                ..SecondConfig::default()
            };
            let score = std::cell::Cell::new(0.0);
            with_settings(&key, &cfg, |k| {
                let f = k.forward(1e4);
                let e = k.path(&f);
                score.set(f.total);
                if leap < 1e30 {
                    assert!(e.slowest < 20.1 && e.fastest > 27.9);
                    assert_eq!(e.word.len(), 1);
                } else {
                    assert!(e.word.len() != 1 || e.fastest / e.slowest < 1.35);
                }
            });
            score.get()
        });
        assert!(total[0] > total[1] + 1.0, "{total:?}");
    }

    #[test]
    fn the_elementary_functions_are_near_enough() {
        for k in 0..=60 {
            let x = -0.1 * k as f32;
            assert!((exp_near(x) / x.exp() - 1.0).abs() < 0.01, "{x}");
        }
        assert!((exp_near(-15.0) / (-15.0f32).exp() - 1.0).abs() < 0.2);
        assert!(exp_near(-1e30).abs() < 1e-30);
        for (a, b) in [(0.0f32, 0.0f32), (5.0, 4.0), (-3.0, 7.5), (90.0, 60.0)] {
            assert!((ln_sum(a, b) - (a.max(b) + (-(a - b).abs()).exp().ln_1p())).abs() < 1e-5);
        }
        assert_eq!(used(&[0.0, 0.0, 1.0, 0.0, 2.0, 0.0]), (2, 5));
        assert_eq!(used(&[0.0; 3]), (3, 3));
        assert!(largest(&[]) == NOTHING);
        for n in [1usize, 15, 16, 17, 40] {
            for i in 0..n {
                for j in i..n {
                    let mut x = vec![0.0; n];
                    (x[i], x[j]) = (1.0, 2.0);
                    assert_eq!(used(&x), (i, j + 1));
                    assert!((largest(&x) - 2.0).abs() < 1e-9);
                }
            }
        }
        let (a, b, c) = (
            [1.0; 11],
            [2.0; 11],
            [0.0, 1.0, 5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 9.0, 0.0],
        );
        assert!((largest_of_three(&a, &b, &c) - 12.0).abs() < 1e-6);
        assert!((largest_of_three(&a[..9], &b[..9], &c[..9]) - 8.0).abs() < 1e-6);
    }
}
