//! The final pass: every hypothesis carries its own level and phase, and every node of the code tree keeps the best few
//! histories (SPEC §35, "Dowód kreski" and "Przebiegi" 3). It looks only at the edges of the key that are possible without a
//! text, and drops a hypothesis that cannot catch up with the best one any more.

use super::batch::{evaluate, ln_near, log_add, Block, Law, LANES, NOTHING};
use super::code::Code;
use super::config::{Channel, SecondConfig};
use super::evidence::Evidence;
use super::fist::{breaks, next_speeds, Durations, DOT_S};
use super::keying::Region;
use super::language::{Language, Past, Word};
use super::net::{NetVoice, Window};
use super::signal::{Cx, FB};
use super::tracks::{bits, reach, Rows, Track};
use super::SecondChar;
use cw_core::token::SPACE;

/// The level that is followed is asked for a little after the start of a mark (samples).
const AHEAD: usize = 8;

/// The text of a hypothesis: two with the same last tokens and the same word have the same future, but for what the words before tell about
/// the kind of the text; that of the better one counts.
#[derive(Clone, Copy)]
struct Text {
    history: Past,
    word: Word,
}

impl Text {
    #[inline]
    fn same(&self, x: &Text) -> bool {
        self.history == x.history && self.word.same(&x.word)
    }
}

/// Score, level (dB of the amplitude) and phase reference (a von Mises vector) of a hypothesis, its text, and the way back:
/// the hypothesis before and the length of the last element. All paths with the same text count together in the score; the best
/// one alone has the score `one` and gives everything else.
#[derive(Clone, Copy)]
struct Hypothesis {
    s: f32,
    one: f32,
    level: f32,
    kr: f32,
    ki: f32,
    text: Text,
    from: u32,
    length: u16,
    /// The score before the last element.
    before: f32,
    /// Before the first mark of a character.
    start: Start,
}

/// How a character began.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    First,
    /// After a letter gap or a word gap after a character of this speed.
    Letter(u8),
    Word(u8),
}

/// What a mark needs to know of the hypothesis before it.
#[derive(Clone, Copy)]
struct Ready {
    s: f32,
    /// What the elements of the character so far cost without a text.
    paid: f32,
    level: f32,
    amp: f32,
    kr: f32,
    ki: f32,
    k: f32,
    /// Gap before the mark (s).
    gap: f32,
    /// The nodes after a dot and after a dash.
    child: [u8; 2],
}

/// The way back from the start of a mark: the end of the mark before.
#[derive(Clone, Copy)]
struct Down {
    from: u32,
    /// What the last step added to the score.
    gain: f32,
    length: u16,
    node: u8,
    start: Start,
}

/// The way back from the end of a mark: its start.
#[derive(Clone, Copy)]
struct Up {
    from: u32,
    gain: f32,
    level: f32,
    length: u16,
    node: u8,
}

/// A finished character.
#[derive(Clone, Copy)]
struct Done {
    /// Score with the character model; evidence of the network for the character before a break, and the larger one of this and
    /// that for a letter gap. Before a word gap it may be a little larger still.
    s: f32,
    late: f32,
    most: f32,
    /// The end of its last mark.
    from: u32,
    level: f32,
    kr: f32,
    ki: f32,
    text: Text,
    /// `ln P` of a space and of an end of the text after it, and the word and the history after the space.
    space: f32,
    end: f32,
    after: Word,
    next: Past,
    /// What the network says about it before a word gap, and about the space.
    voice: Window,
    gap: Window,
}

impl Done {
    /// About the best score that it can still have: what the margins of the search are compared with.
    #[inline]
    fn top(&self) -> f32 {
        self.s + self.most
    }
}

/// A break long enough for the end of a transmission: when, the end and speed of its last character, and its last mark.
#[derive(Clone, Copy)]
struct Break {
    at: usize,
    end: usize,
    speed: usize,
    from: usize,
}

/// A possible mark: the hypothesis before it, its length, the node after it, the score before the evidence.
#[derive(Clone, Copy)]
struct Candidate {
    from: u32,
    length: u16,
    node: u8,
    s: f32,
    before: f32,
}

/// A mark of a decoded path (steps of the lattice).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stroke {
    pub from: usize,
    pub to: usize,
    pub place: Place,
}

/// Where a mark stands: inside a character, first of a character, or first of a transmission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    Inside,
    Character,
    Transmission,
}

/// Where a pass looks.
#[derive(Clone, Copy)]
pub(super) struct Room<'a> {
    /// The edges of the key that are possible, and the evidence that says so.
    pub region: &'a Region,
    pub ev: &'a Evidence,
    /// How far below the best one a hypothesis may be at every step (nats), each with the best that can follow.
    pub ahead: &'a [f32],
}

/// What a pass found: the score of the best path (0 = noise alone), its characters and its marks; and how many possible marks it
/// has weighed.
#[derive(Clone, Debug, Default)]
pub(super) struct Path {
    pub score: f64,
    pub chars: Vec<SecondChar>,
    pub strokes: Vec<Stroke>,
    pub weighed: usize,
}

/// The best hypotheses of some nodes with different texts, at most `most` for every node.
struct Slots {
    most: usize,
    used: [u8; 64],
    /// The nodes that have one.
    nodes: u64,
    x: Vec<Option<Hypothesis>>,
}

impl Slots {
    fn new(nodes: usize, most: usize) -> Slots {
        Slots {
            most,
            used: [0; 64],
            nodes: 0,
            x: vec![None; nodes * most],
        }
    }

    #[inline]
    fn clear(&mut self) {
        self.nodes = 0;
        self.used = [0; 64];
    }

    /// Adds a path with the score `s` to a node; `state` gives its level, phase and way back. Paths with the same text count
    /// together. A new text takes a free place or that of the worst one, unless its score is not better.
    #[inline]
    fn add(&mut self, node: usize, s: f32, text: &Text, state: impl FnOnce() -> Hypothesis) {
        let first = node * self.most;
        let used = usize::from(self.used[node]);
        let (mut worst, mut least) = (0, f32::INFINITY);
        for (i, x) in self.x[first..first + used].iter_mut().flatten().enumerate() {
            if x.text.same(text) {
                let sum = log_add(x.s, s);
                if s > x.one {
                    *x = Hypothesis { one: s, ..state() };
                }
                x.s = sum;
                return;
            }
            if x.s < least {
                (worst, least) = (i, x.s);
            }
        }
        if used < self.most {
            self.used[node] += 1;
            self.nodes |= 1 << node;
            worst = used;
        } else if s <= least {
            return;
        }
        self.x[first + worst] = Some(Hypothesis {
            s,
            one: s,
            ..state()
        });
    }

    /// The hypotheses of a node.
    #[inline]
    fn of(&self, node: usize) -> impl Iterator<Item = &Hypothesis> {
        let first = node * self.most;
        self.x[first..first + usize::from(self.used[node])]
            .iter()
            .flatten()
    }
}

/// Sums over the channel up to every step: samples over the noise variance, 1 / variance.
struct Sums {
    r: Vec<f64>,
    i: Vec<f64>,
    l: Vec<f64>,
}

/// Everything that is measured at the marks that end at one moment, the longest first.
struct Marks {
    longest: usize,
    shortest: usize,
    /// Correlation with the tone over the noise variance and its magnitude, sum of 1 / variance and its mean, level (dB).
    r: Vec<f32>,
    i: Vec<f32>,
    ax: Vec<f32>,
    l: Vec<f32>,
    iv: Vec<f32>,
    level: Vec<f32>,
    /// Bound of the evidence: no amplitude does better.
    most: Vec<f32>,
    /// Duration (s) and 1 / number of samples of every length.
    duration: Vec<f32>,
    share: Vec<f32>,
}

impl Marks {
    /// `h` = step of the lattice (samples).
    fn new(shortest: usize, longest: usize, h: usize) -> Marks {
        let samples = |k: usize| ((longest - k) * h) as f64;
        let zero = || vec![0f32; longest];
        Marks {
            longest,
            shortest,
            r: zero(),
            i: zero(),
            ax: zero(),
            l: zero(),
            iv: zero(),
            level: zero(),
            most: vec![NOTHING; longest],
            duration: (0..longest).map(|k| (samples(k) / FB) as f32).collect(),
            share: (0..longest).map(|k| (1.0 / samples(k)) as f32).collect(),
        }
    }

    /// Measures the marks that end at `t`.
    fn measure(&mut self, sums: &Sums, t: usize) {
        const DB: f32 = 10.0 / std::f32::consts::LN_10;
        let longest = self.longest.min(t);
        let n = (longest + 1).saturating_sub(self.shortest);
        let (from, at) = (
            t - longest,
            self.longest - longest..self.longest - longest + n,
        );
        for (out, sum) in [
            (&mut self.r, &sums.r),
            (&mut self.i, &sums.i),
            (&mut self.l, &sums.l),
        ] {
            let now = sum[t];
            for (out, before) in out[at.clone()].iter_mut().zip(&sum[from..from + n]) {
                *out = (now - before) as f32;
            }
        }
        let (r, i, l) = (
            &self.r[at.clone()],
            &self.i[at.clone()],
            &self.l[at.clone()],
        );
        let (ax, iv) = (&mut self.ax[at.clone()], &mut self.iv[at.clone()]);
        let (level, most) = (&mut self.level[at.clone()], &mut self.most[at.clone()]);
        let share = &self.share[at];
        for k in 0..n {
            let power = r[k] * r[k] + i[k] * i[k];
            ax[k] = power.sqrt();
            iv[k] = l[k] * share[k];
            most[k] = power / l[k];
            let a = most[k] / l[k];
            level[k] = DB * ln_near(if a > 1e-24 { a } else { 1e-24 });
        }
    }
}

/// The possible marks that end at one moment, in blocks for the evidence.
struct Queue {
    x: Vec<Candidate>,
    blocks: Vec<Block>,
    /// Where the marks of every speed begin.
    part: Vec<usize>,
}

impl Queue {
    fn new() -> Queue {
        Queue {
            x: Vec::new(),
            blocks: vec![Block::default(); 8],
            part: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.x.clear();
        self.part.clear();
    }

    /// Adds the mark number `k` of `m` after the hypothesis `h`.
    #[inline]
    fn push(&mut self, x: Candidate, m: &Marks, k: usize, h: &Ready) {
        let (b, j) = (self.x.len() / LANES, self.x.len() % LANES);
        if b == self.blocks.len() {
            self.blocks.push(Block::default());
        }
        let q = &mut self.blocks[b];
        (q.r[j], q.i[j], q.ax[j], q.l[j]) = (m.r[k], m.i[k], m.ax[k], m.l[k]);
        (q.iv[j], q.meas[j], q.dur[j]) = (m.iv[k], m.level[k], m.duration[k]);
        (q.lev0[j], q.a0[j], q.gap[j]) = (h.level, h.amp, h.gap);
        (q.kr0[j], q.ki0[j], q.k0[j]) = (h.kr, h.ki, h.k);
        self.x.push(x);
    }
}

/// The final pass and what it needs to know.
pub(super) struct Coherent<'a> {
    pub code: &'a Code,
    pub language: &'a Language<'a>,
    pub net: &'a NetVoice,
    pub cfg: &'a SecondConfig,
    /// Step of the lattice (samples).
    h: usize,
    /// Sums of the channel over the noise variance and of 1 / variance up to every step, and the level that is followed (dB).
    sums: Sums,
    level: Vec<f32>,
}

impl<'a> Coherent<'a> {
    /// `amp` = amplitude that is expected with the key down in every sample of `b`, `v` = noise variance, `h` = step of the
    /// lattice (samples).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        code: &'a Code,
        language: &'a Language<'a>,
        net: &'a NetVoice,
        cfg: &'a SecondConfig,
        b: &[Cx],
        v: &[f64],
        amp: &[f64],
        h: usize,
    ) -> Coherent<'a> {
        let steps = b.len() / h;
        let zero = || {
            let mut x = Vec::with_capacity(steps + 1);
            x.push(0.0);
            x
        };
        let mut sums = Sums {
            r: zero(),
            i: zero(),
            l: zero(),
        };
        let (mut r, mut i, mut l) = (0.0, 0.0, 0.0);
        for t in 0..steps {
            for k in t * h..(t + 1) * h {
                r += b[k].re / v[k];
                i += b[k].im / v[k];
                l += 1.0 / v[k];
            }
            sums.r.push(r);
            sums.i.push(i);
            sums.l.push(l);
        }
        let level = (0..=steps + AHEAD / h)
            .map(|t| {
                let a = amp.get((t * h).min(amp.len().max(1) - 1));
                (20.0 * a.copied().unwrap_or(0.0).max(1e-12).log10()) as f32
            })
            .collect();
        Coherent {
            code,
            language,
            net,
            cfg,
            h,
            sums,
            level,
        }
    }

    /// The constants of the evidence for a channel.
    fn law(&self, channel: Channel) -> Law {
        let (jump, phase) = (self.cfg.p_jump as f32, self.cfg.p_phase as f32);
        Law {
            phase: channel.phase as f32,
            level: channel.level as f32,
            evm: self.cfg.evm as f32,
            least: -self.cfg.miss as f32,
            level_var: self.cfg.level_var as f32,
            v_jump: self.cfg.v_jump as f32,
            ln_stay: (1.0 - jump).ln(),
            ln_jump: jump.ln(),
            ln_old: (1.0 - phase).ln(),
            ln_new: phase.ln(),
        }
    }

    /// The evidence of the marks of a path in a channel (nats).
    pub fn evidence(&self, path: &[Stroke], channel: Channel) -> f64 {
        let law = self.law(channel);
        let (mut sum, mut level, mut end) = (0.0, 0f32, 0);
        let mut phase = (0f32, 0f32);
        for x in path {
            let over = |s: &[f64]| s[x.to] - s[x.from];
            let (r, i, l) = (over(&self.sums.r), over(&self.sums.i), over(&self.sums.l));
            let ax = (r * r + i * i).sqrt();
            let mut gap = ((x.from - end) * self.h) as f64 / FB;
            match x.place {
                Place::Inside => {}
                Place::Character => {
                    let back = self.back(gap);
                    level += back * (self.level[x.from + AHEAD / self.h] - level);
                }
                Place::Transmission => {
                    (level, phase, gap) = (self.level[x.from], (0.0, 0.0), 0.0);
                }
            }
            let samples = ((x.to - x.from) * self.h) as f64;
            let mut q = Block::default();
            (q.r[0], q.i[0], q.ax[0], q.l[0]) = (r as f32, i as f32, ax as f32, l as f32);
            q.iv[0] = (l / samples) as f32;
            q.meas[0] = (20.0 * (ax / l).max(1e-12).log10()) as f32;
            q.dur[0] = (samples / FB) as f32;
            (q.lev0[0], q.a0[0], q.gap[0]) = (level, 10f32.powf(level / 20.0), gap as f32);
            (q.kr0[0], q.ki0[0]) = phase;
            q.k0[0] = (phase.0 * phase.0 + phase.1 * phase.1).sqrt();
            evaluate(&mut q, &law, true);
            sum += f64::from(q.ll[0]);
            (level, phase, end) = (q.lev[0], (q.kr[0], q.ki[0]), x.to);
        }
        sum
    }

    /// How far the level goes back to the one that is followed after a gap (s).
    fn back(&self, gap: f64) -> f32 {
        (1.0 - (-gap / self.cfg.level_memory_s).exp()) as f32
    }

    /// The best path for the speeds `wpms` with their `lengths` in the given room; `tempo_cost` = cost of one step of the speed
    /// between two characters (nats).
    pub fn search(
        &self,
        wpms: &[f64],
        lengths: &[Durations],
        tempo_cost: f64,
        channel: Channel,
        room: Room,
    ) -> Path {
        let Room { region, ev, ahead } = room;
        let (nt, nv) = (self.sums.l.len() - 1, wpms.len());
        let (code, law, language) = (self.code, self.law(channel), self.language);
        let time = |steps: usize| (steps * self.h) as f64 / FB;
        let longest = |f: fn(&Durations) -> usize| lengths.iter().map(f).max().unwrap_or(1);
        let mark = longest(|d| d.dash.longest().max(d.dot.longest()));
        let gap = longest(|d| d.intra.longest());
        let pause = longest(|d| d.word.longest().max(d.letter.longest()));
        let rest = breaks(wpms, self.h, self.cfg);
        let back: Vec<f32> = (0..=pause).map(|g| self.back(time(g))).collect();
        let later = AHEAD / self.h;
        // the cost of another speed: by the number of steps, and between two words at most
        let costs = [0, 1, 2, 3].map(|k| (tempo_cost * f64::from(k)) as f32);
        let leap = self.cfg.leap as f32;

        // hypotheses at the start and at the end of marks, and finished characters
        let mut ready: Vec<Rows<(Ready, Text)>> = wpms.iter().map(|_| Rows::new()).collect();
        let mut ups: Vec<Rows<(u8, u32, Hypothesis)>> = wpms.iter().map(|_| Rows::new()).collect();
        let mut done: Vec<Rows<Done>> = wpms.iter().map(|_| Rows::new()).collect();
        let mut down_best = Track::new(nv, nt + 1, mark);
        let mut up_best = Track::new(nv, nt + 1, gap);
        let mut done_best = Track::new(nv, nt + 1, pause);
        // the way back for good
        let mut downs: Vec<Vec<Down>> = vec![Vec::new(); nv];
        let mut ends: Vec<Vec<Up>> = vec![Vec::new(); nv];
        let mut over: Vec<Break> = Vec::new();

        let shortest = lengths.iter().map(|d| d.dot.first).min().unwrap_or(1);
        let mut marks = Marks::new(shortest, mark, self.h);
        // marks with a level near that of the hypothesis, and the others: only there the level may have jumped
        let mut queues = [Queue::new(), Queue::new()];
        let mut bound = vec![0f32; mark];
        let mut gaps = vec![0f32; gap];
        let most = self.cfg.hist;
        let mut slots = Slots::new(code.len(), most);
        let mut roots: Vec<Slots> = wpms.iter().map(|_| Slots::new(1, most)).collect();
        let mut finished: Vec<Done> = Vec::new();
        let mut leaps: Vec<(usize, Hypothesis)> = Vec::new();
        // the last moment at which a character ended at a speed, and the least score at which the key may go down at it
        let mut last_end: Vec<Option<usize>> = vec![None; nv];
        let mut down_floor = vec![0f32; nv];
        let mut weighed = 0;

        let first = -(self.cfg.start_cost + (nv as f64).ln()) as f32;
        let mut silence = 0f32;
        let mut silent_word = language.start();
        // A text pays for its elements at the end of a character, a path without a text at once. What the elements of an
        // unfinished character cost there makes the two comparable: after a mark, and after the gap that follows it.
        let prior = region.prior;
        let mut paid = vec![0f32; code.len()];
        for (k, paid) in paid.iter_mut().enumerate() {
            let mut n = k;
            while n != 0 {
                let (up, dash) = code.parent[n];
                let mark = if dash { prior.dash } else { prior.dot };
                *paid += mark + if up != 0 { prior.intra } else { 0.0 };
                n = usize::from(up);
            }
        }
        let open = |node: usize| paid[node] + if node != 0 { prior.intra } else { 0.0 };
        // the best score of every step, each hypothesis with the best that can follow it
        let mut best_of = vec![NOTHING; nt + 1];
        // how far the search is behind when it may weigh `marks_per_s` possible marks for a second of the clip (s)
        let (mut behind, mut counted) = (0.0, 0);
        for t in 0..=nt {
            let work_s = (weighed - counted) as f64 / self.cfg.marks_per_s;
            behind = f64::max(behind + work_s - time(1), 0.0);
            counted = weighed;
            // A hypothesis below `least` has fallen too far behind. The best one may be in the middle of a mark now; noise alone has
            // the score 0. The margin is narrower while there is too much work.
            let larger = |a: f32, b: &f32| if *b > a { *b } else { a };
            let recent = &best_of[t.saturating_sub(mark)..t];
            let margin = ahead[t] / (1.0 + behind) as f32;
            let least = recent.iter().fold(0.0, larger) - margin;
            for v in 0..nv {
                if t == 0 || t < rest[v] || done_best.get(v, t - rest[v]) + 2.0 <= silence {
                    continue;
                }
                let end = t - rest[v];
                let row = done[v].row(end);
                for d in done[v].all_mut(row) {
                    self.space(d);
                    let s = d.s + d.late + d.end - 2.0;
                    if s > silence {
                        (silence, silent_word) = (s, d.after);
                        over.push(Break {
                            at: t,
                            end,
                            speed: v,
                            from: d.from as usize,
                        });
                    }
                }
            }
            let mut top = silence + region.after_silence(t);

            // the marks that may end now, after every hypothesis at which they may have begun
            let now_up = region.ups(t);
            if !now_up.is_empty() {
                marks.measure(&self.sums, t);
                queues.iter_mut().for_each(Queue::clear);
            }
            for v in now_up.iter().map(|v| usize::from(*v)) {
                queues.iter_mut().for_each(|q| q.part.push(q.x.len()));
                let after = region.after_part(v, t).max(region.after_end(v, t));
                let kinds = [(&lengths[v].dot, prior.dot), (&lengths[v].dash, prior.dash)];
                for (dash, (x, cost)) in kinds.into_iter().enumerate() {
                    let at = marks.longest - x.longest();
                    let bound = &mut bound[..x.ln_p.len()];
                    region.marks(ev, v, t, x, cost, &marks.most[at..], bound);
                    let best = down_best.window(v, t, x);
                    let floor = least - after - cost;
                    let Some(r) = reach(best, bound, floor) else {
                        continue;
                    };
                    for i in r.rev() {
                        if best[i] + bound[i] < floor {
                            continue;
                        }
                        let length = x.longest() - i;
                        let row = ready[v].row(t - length);
                        for (from, (h, _)) in row.clone().zip(ready[v].all(row)) {
                            let node = h.child[dash];
                            if node == 0 || h.s + h.paid + bound[i] < floor {
                                continue;
                            }
                            let far = (marks.level[at + i] - h.level).abs() > 3.0;
                            let x = Candidate {
                                from: from as u32,
                                length: length as u16,
                                node,
                                s: h.s + x.ln_p[i],
                                before: h.s,
                            };
                            queues[usize::from(far)].push(x, &marks, at + i, h);
                        }
                    }
                }
            }
            if !now_up.is_empty() {
                for (q, jump) in queues.iter_mut().zip([false, true]) {
                    q.part.push(q.x.len());
                    weighed += q.x.len();
                    for b in &mut q.blocks[..q.x.len().div_ceil(LANES)] {
                        evaluate(b, &law, jump);
                    }
                }
            }

            // the key goes up
            let mut possible = now_up.iter().enumerate().peekable();
            for v in 0..nv {
                let Some((n, _)) = possible.next_if(|x| usize::from(*x.1) == v) else {
                    ups[v].end(gap);
                    done[v].end(pause.max(rest[v]));
                    continue;
                };
                slots.clear();
                let part = least - region.after_part(v, t);
                let ended = least - region.after_end(v, t);
                let either = part.min(ended);
                for q in &queues {
                    for c in q.part[n]..q.part[n + 1] {
                        let (x, b, j) = (&q.x[c], &q.blocks[c / LANES], c % LANES);
                        let s = x.s + b.ll[j];
                        if s + paid[usize::from(x.node)] <= either {
                            continue;
                        }
                        let text = ready[v].get(x.from as usize).1;
                        slots.add(usize::from(x.node), s, &text, || Hypothesis {
                            s,
                            one: s,
                            level: b.lev[j],
                            kr: b.kr[j],
                            ki: b.ki[j],
                            text,
                            from: x.from,
                            length: x.length,
                            before: x.before,
                            start: Start::First,
                        });
                    }
                }
                let voice = self.net.after(time(t), DOT_S / wpms[v]);
                let mut best = NOTHING;
                finished.clear();
                for node in bits(slots.nodes) {
                    let token = code.token[node];
                    for h in slots.of(node) {
                        let number = ends[v].len();
                        let mut keep = false;
                        if token > 0 && h.s + self.net.most() > ended {
                            let d = self.finish(h, token, voice(token), number);
                            if d.top() > ended {
                                keep = true;
                                match finished.iter_mut().find(|x| x.text.same(&d.text)) {
                                    Some(x) => {
                                        let s = log_add(x.s, d.s);
                                        *x = Done {
                                            s,
                                            ..if d.s > x.s { d } else { *x }
                                        };
                                    }
                                    None => finished.push(d),
                                }
                            }
                        }
                        let s = h.s + paid[node];
                        if node < code.inner && s > part {
                            keep = true;
                            best = best.max(s);
                            ups[v].push((node as u8, number as u32, *h));
                        }
                        if keep {
                            ends[v].push(Up {
                                from: h.from,
                                gain: h.one - h.before,
                                level: h.level,
                                length: h.length,
                                node: node as u8,
                            });
                        }
                    }
                }
                ups[v].end(gap);
                up_best.set(v, t, best);
                top = top.max(best + region.after_part(v, t));
                if finished.len() > most {
                    finished.sort_by(|x, y| y.top().total_cmp(&x.top()));
                    finished.truncate(most);
                }
                let mut best = NOTHING;
                for d in &finished {
                    best = best.max(d.top());
                    done[v].push(*d);
                }
                if best > NOTHING {
                    last_end[v] = Some(t);
                }
                done[v].end(pause.max(rest[v]));
                done_best.set(v, t, best);
                top = top.max(best + region.after_end(v, t));
            }

            // a character begins: after a letter gap, after a word gap
            let now_down = region.downs(t);
            if now_down.is_empty() {
                ready.iter_mut().for_each(|x| x.end(mark));
                best_of[t] = top;
                continue;
            }
            down_floor.fill(-NOTHING);
            let mut lowest = -NOTHING;
            for v in now_down.iter().map(|v| usize::from(*v)) {
                down_floor[v] = least - region.after_down(v, t);
                lowest = lowest.min(down_floor[v]);
            }
            let voice = self.net.before(time(t));
            leaps.clear();
            for (v, slots) in roots.iter_mut().enumerate() {
                slots.clear();
                if last_end[v].is_none_or(|e| t - e > pause) {
                    continue;
                }
                let floor = next_speeds(v, nv)
                    .map(|u| down_floor[u] + costs[v.abs_diff(u)])
                    .fold(-NOTHING, f32::min);
                let mut put = |s: f32, text: Text, d: &Done, length: usize, start: Start| {
                    slots.add(0, s, &text, || Hypothesis {
                        s,
                        one: s,
                        level: d.level,
                        kr: d.kr,
                        ki: d.ki,
                        text,
                        from: d.from,
                        length: length as u16,
                        before: 0.0,
                        start,
                    });
                };
                let x = &lengths[v].letter;
                let best = done_best.window(v, t, x);
                for i in reach(best, &x.ln_p, floor).unwrap_or(0..0).rev() {
                    if best[i] + x.ln_p[i] < floor {
                        continue;
                    }
                    let g = x.longest() - i;
                    for d in done[v].all(done[v].row(t - g)) {
                        let s = d.s + voice(d.text.history.last()) + x.ln_p[i];
                        put(s, d.text, d, g, Start::Letter(v as u8));
                    }
                }
                let floor = floor.min(lowest + leap);
                let x = &lengths[v].word;
                let best = done_best.window(v, t, x);
                for i in reach(best, &x.ln_p, floor).unwrap_or(0..0).rev() {
                    if best[i] + x.ln_p[i] < floor {
                        continue;
                    }
                    let g = x.longest() - i;
                    let (end, dot, pause) = (time(t - g), DOT_S / wpms[v], time(g));
                    let row = done[v].row(t - g);
                    let row = done[v].all_mut(row);
                    let Some(one) = row.first_mut() else {
                        continue;
                    };
                    let gap = self.net.space(&mut one.gap, end, dot, pause);
                    for d in row {
                        self.space(d);
                        let token = d.text.history.last();
                        let e = self.net.before_word(&mut d.voice, end, dot, pause, token);
                        let s = d.s + e + x.ln_p[i] + d.space + gap;
                        let text = Text {
                            history: d.next,
                            word: d.after,
                        };
                        put(s, text, d, g, Start::Word(v as u8));
                    }
                }
                if slots.nodes != 0 {
                    let word = |h: &&Hypothesis| matches!(h.start, Start::Word(_));
                    let words = slots.of(0).filter(word).filter(|h| h.s - leap > lowest);
                    leaps.extend(words.map(|h| (v, *h)));
                }
            }

            // the key goes down
            for v in 0..nv {
                let floor = down_floor[v];
                if floor >= -NOTHING {
                    ready[v].end(mark);
                    continue;
                }
                slots.clear();
                let x = &lengths[v].intra;
                let best = up_best.window(v, t, x);
                let gaps = &mut gaps[..x.ln_p.len()];
                region.gaps(v, t, x, gaps);
                let inside = floor - prior.intra;
                for i in reach(best, gaps, inside).unwrap_or(0..0).rev() {
                    if best[i] + gaps[i] < inside {
                        continue;
                    }
                    let g = x.longest() - i;
                    for (node, number, h) in ups[v].all(ups[v].row(t - g)) {
                        let (node, s) = (usize::from(*node), h.s + x.ln_p[i]);
                        if s + paid[node] <= inside {
                            continue;
                        }
                        slots.add(node, s, &h.text, || Hypothesis {
                            s,
                            one: s,
                            from: *number,
                            length: g as u16,
                            before: h.s,
                            ..*h
                        });
                    }
                }
                // the start of a character: after silence, or after a character of the same speed, of one up to three steps away,
                // or of any other one before a word gap
                let text = Text {
                    history: language.begin(),
                    word: silent_word,
                };
                let s = silence + first;
                if s > floor {
                    slots.add(0, s, &text, || Hypothesis {
                        s,
                        one: s,
                        level: self.level[t],
                        kr: 0.0,
                        ki: 0.0,
                        text,
                        from: 0,
                        length: 0,
                        before: 0.0,
                        start: Start::First,
                    });
                }
                // after a longer break the level leans towards the one that is followed
                let after = |h: &Hypothesis| {
                    let mix = back[usize::from(h.length)];
                    let level = h.level + mix * (self.level[t + later] - h.level);
                    Hypothesis { level, ..*h }
                };
                for u in next_speeds(v, nv) {
                    for h in roots[u].of(0) {
                        let mut cost = costs[v.abs_diff(u)];
                        if matches!(h.start, Start::Word(_)) {
                            cost = cost.min(leap);
                        }
                        if h.s - cost > floor {
                            slots.add(0, h.s - cost, &h.text, || after(h));
                        }
                    }
                }
                for (u, h) in &leaps {
                    if !next_speeds(v, nv).contains(u) && h.s - leap > floor {
                        slots.add(0, h.s - leap, &h.text, || after(h));
                    }
                }
                let mut best = NOTHING;
                for node in bits(slots.nodes) {
                    let paid = open(node);
                    for h in slots.of(node) {
                        best = best.max(h.s + paid);
                        downs[v].push(Down {
                            from: h.from,
                            gain: if node == 0 { 0.0 } else { h.one - h.before },
                            length: h.length,
                            node: node as u8,
                            start: h.start,
                        });
                        let ready_now = Ready {
                            s: h.s,
                            paid,
                            level: h.level,
                            amp: 10f32.powf(h.level / 20.0),
                            kr: h.kr,
                            ki: h.ki,
                            k: (h.kr * h.kr + h.ki * h.ki).sqrt(),
                            gap: time(usize::from(h.length)) as f32,
                            child: code.child[node],
                        };
                        ready[v].push((ready_now, h.text));
                    }
                }
                ready[v].end(mark);
                down_best.set(v, t, best);
                top = top.max(best + region.after_down(v, t));
            }
            best_of[t] = top;
        }
        // the clip may end before the break after the last character does
        for v in 0..nv {
            for g in 0..rest[v].min(nt) {
                let row = done[v].row(nt - g);
                for d in done[v].all_mut(row) {
                    if d.top() - 2.0 > silence {
                        silence = d.top() - 2.0;
                        over.push(Break {
                            at: nt,
                            end: nt - g,
                            speed: v,
                            from: d.from as usize,
                        });
                    }
                }
            }
        }

        let (chars, strokes) = self.way_back(wpms, &downs, &ends, &over);
        Path {
            score: f64::from(silence),
            chars,
            strokes,
            weighed,
        }
    }

    /// The characters and the marks of the best path, from the starts and the ends of the marks of every speed and from the
    /// breaks.
    fn way_back(
        &self,
        wpms: &[f64],
        downs: &[Vec<Down>],
        ends: &[Vec<Up>],
        over: &[Break],
    ) -> (Vec<SecondChar>, Vec<Stroke>) {
        let time = |steps: usize| (steps * self.h) as f64 / FB;
        let (mut chars, mut strokes) = (Vec::new(), Vec::new());
        // the end of the last character of the last transmission that is over at a step, its speed and its last mark
        let last = |t: usize| -> Option<(usize, usize, usize)> {
            let b = over[..over.partition_point(|b| b.at <= t)].last()?;
            Some((b.end, b.speed, b.from))
        };
        let mut next = last(usize::MAX);
        while let Some((end, v, from)) = next {
            let mut t = end;
            let last_mark = ends[v][from];
            let mut up = last_mark;
            let mut evidence = 0.0;
            let start = loop {
                let to = t;
                t -= usize::from(up.length);
                let down = downs[v][up.from as usize];
                evidence += f64::from(up.gain) + f64::from(down.gain);
                let place = match (down.node, down.start) {
                    (0, Start::First) => Place::Transmission,
                    (0, _) => Place::Character,
                    _ => Place::Inside,
                };
                strokes.push(Stroke { from: t, to, place });
                if place != Place::Inside {
                    break down;
                }
                t -= usize::from(down.length);
                up = ends[v][down.from as usize];
            };
            chars.push(SecondChar {
                token: self.code.token[usize::from(last_mark.node)],
                start_s: time(t),
                end_s: time(end),
                evidence,
                wpm: wpms[v],
                level_db: f64::from(last_mark.level),
                tone_hz: 0.0,
                starts_word: !matches!(start.start, Start::Letter(_)),
                starts_transmission: start.start == Start::First,
            });
            next = match start.start {
                Start::First => last(t),
                Start::Letter(u) | Start::Word(u) => Some((
                    t - usize::from(start.length),
                    usize::from(u),
                    start.from as usize,
                )),
            };
        }
        chars.reverse();
        strokes.reverse();
        (chars, strokes)
    }

    /// What follows a character before a break: only a few of them get so far.
    #[inline]
    fn space(&self, d: &mut Done) {
        if d.space.is_nan() {
            let letters = self.language.letters(d.text.history, &d.text.word, SPACE);
            (d.space, d.after, d.next) = self.language.next(d.text.history, d.text.word, SPACE);
            d.end = d.space - letters;
        }
    }

    /// The character `token` that ends with the mark `h`, number `from`. `voice` = evidence of the network for it when the
    /// next one follows, and before a break.
    #[inline]
    fn finish(&self, h: &Hypothesis, token: u8, voice: [f32; 2], from: usize) -> Done {
        let (p, word, history) = self.language.next(h.text.history, h.text.word, token);
        Done {
            s: h.s + p,
            late: voice[1],
            most: voice[0].max(voice[1]),
            from: from as u32,
            level: h.level,
            kr: h.kr,
            ki: h.ki,
            text: Text { history, word },
            space: f32::NAN,
            end: 0.0,
            after: word,
            next: history,
            voice: Window::default(),
            gap: Window::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::calls::CallTree;
    use super::super::code::tokens;
    use super::super::fist::{classes, durations, ANYBODY};
    use super::super::keying::Keying;
    use super::super::signal::tests::noise;
    use super::super::tests::keyed;
    use super::*;
    use cw_lang::CharTable;

    /// What the final pass finds in a channel with noise of the variance 2e-4 and a tone of the amplitude and phase
    /// `tone(sample)`, on a lattice of `h` samples, and the evidence of its path in both channels.
    fn pass(key: &[bool], tone: impl Fn(usize) -> (f64, f64), h: usize) -> (Path, [f64; 2]) {
        pass_within(key, tone, h, &SecondConfig::default())
    }

    /// The same with other settings.
    fn pass_within(
        key: &[bool],
        tone: impl Fn(usize) -> (f64, f64),
        h: usize,
        cfg: &SecondConfig,
    ) -> (Path, [f64; 2]) {
        let (table, calls) = (CharTable::every_letter(), CallTree::default());
        let (code, net) = (Code::new(), NetVoice::new(&[], cfg));
        let language = Language::new(&table, &calls, None, None, cfg);
        let wpms = [20.0, 22.0, 24.0, 26.0, 28.0];
        let lengths = durations(&wpms, &classes()[ANYBODY], h, cfg);
        let b: Vec<Cx> = key
            .iter()
            .zip(noise(0.01, key.len(), 11))
            .enumerate()
            .map(|(i, (k, n))| {
                let (a, phase) = if *k { tone(i) } else { (0.0, 0.0) };
                Cx {
                    re: n.re + a * phase.cos(),
                    im: n.im + a * phase.sin(),
                }
            })
            .collect();
        let (v, amp) = (vec![2e-4; b.len()], vec![0.03; b.len()]);
        let c = Coherent::new(&code, &language, &net, cfg, &b, &v, &amp, h);
        let lengths = [lengths];
        let ev = Evidence::new(&b, &v, &amp, h, &lengths, cfg);
        let key = Keying::new(&ev, &wpms, &lengths[0], 2.5, cfg);
        let margin = vec![cfg.edge as f32; ev.steps + 1];
        let region = key.region(key.forward(cfg.dead + cfg.edge), margin);
        let room = Room {
            region: &region,
            ev: &ev,
            ahead: &vec![cfg.ahead as f32; ev.steps + 1],
        };
        let path = c.search(&wpms, &lengths[0], 2.5, cfg.channels[0], room);
        let evidence = [0, 1].map(|k| c.evidence(&path.strokes, cfg.channels[k]));
        (path, evidence)
    }

    /// The same for the amplitude 0.03 and the given phase on a lattice of 4 ms.
    fn read(key: &[bool], phase: impl Fn(usize) -> f64) -> Path {
        pass(key, |i| (0.03, phase(i)), 2).0
    }

    #[test]
    fn a_text_is_read_with_its_times_and_level() {
        let (key, marks) = keyed("CQ K1ABC", 25);
        // a lattice of 4 ms and one of 8 ms
        for h in [2, 4] {
            let Path {
                score,
                chars,
                strokes,
                weighed,
            } = pass(&key, |_| (0.03, 1.0), h).0;
            let read: Vec<u8> = chars.iter().map(|c| c.token).collect();
            assert_eq!(
                read,
                [tokens("CQ").unwrap(), tokens("K1ABC").unwrap()].concat()
            );
            assert!(score > 100.0, "{score}");
            let starts: Vec<usize> = (0..7).filter(|i| chars[*i].starts_word).collect();
            assert_eq!(starts, [0, 2]);
            assert!(chars[0].starts_transmission && !chars[2].starts_transmission);
            assert!((chars[0].start_s - marks[0].0 as f64 / FB).abs() < 0.03);
            let end = marks[marks.len() - 1].1 as f64 / FB;
            assert!((chars[6].end_s - end).abs() < 0.03);
            for c in &chars {
                assert!((c.level_db + 30.5).abs() < 2.0, "{}", c.level_db);
                assert!(c.evidence > 5.0 && (20.0..=28.0).contains(&c.wpm));
            }
            assert!(weighed > marks.len());
            // the marks of the path, and where the characters begin
            assert_eq!(strokes.len(), marks.len());
            for (x, y) in strokes.iter().zip(&marks) {
                assert!((x.from * h).abs_diff(y.0) <= 12 && (x.to * h).abs_diff(y.1) <= 12);
            }
            let first = |p: Place| strokes.iter().filter(|x| x.place == p).count();
            assert_eq!(first(Place::Transmission), 1);
            assert_eq!(first(Place::Character), 6);
        }
    }

    #[test]
    fn what_is_left_out_would_have_changed_nothing() {
        let (key, _) = keyed("CQ K1ABC", 25);
        let wide = SecondConfig {
            edge: 40.0,
            ahead: 60.0,
            ..SecondConfig::default()
        };
        let tone = |_: usize| (0.03, 1.0);
        let (x, y) = (pass(&key, tone, 2).0, pass_within(&key, tone, 2, &wide).0);
        let tokens = |x: &Path| -> Vec<u8> { x.chars.iter().map(|c| c.token).collect() };
        assert_eq!(tokens(&x), tokens(&y));
        // the other paths with the same text add a little
        assert!(
            (-0.01..1.0).contains(&(y.score - x.score)),
            "{} {}",
            x.score,
            y.score
        );
        assert!(y.weighed > 2 * x.weighed, "{} {}", x.weighed, y.weighed);
    }

    #[test]
    fn the_evidence_of_a_path_tells_the_channels_apart() {
        let (key, _) = keyed("CQ K1ABC", 25);
        // a steady tone needs the calm channel; without a path there is no evidence
        let (path, [calm, wild]) = pass(&key, |_| (0.03, 0.0), 2);
        assert!(calm > wild + 5.0 && wild > 100.0, "{calm} {wild}");
        assert!(path.score < calm, "the text costs something");
        // a phase and a level that change from mark to mark by 1.5 rad and by 6 dB fit the other one better
        let mut mark = vec![0; key.len()];
        for i in 1..key.len() {
            mark[i] = mark[i - 1] + i32::from(key[i] && !key[i - 1]);
        }
        let tone = |i: usize| {
            let n = f64::from(mark[i]);
            (0.03 * if n % 2.0 > 0.5 { 1.0 } else { 0.5 }, 1.5 * n)
        };
        let (_, [calm, wild]) = pass(&key, tone, 2);
        assert!(wild > calm + 5.0, "{calm} {wild}");
        let none = pass(&[], |_| (0.0, 0.0), 2).1;
        assert!(none.iter().all(|x| x.abs() < 1e-9));
    }

    #[test]
    fn a_steady_phase_is_worth_more_than_a_random_one() {
        let (key, _) = keyed("CQ K1ABC", 25);
        // the phase jumps at every mark
        let mut turn = vec![0f64; key.len()];
        for i in 1..key.len() {
            turn[i] = turn[i - 1] + if key[i] && !key[i - 1] { 2.4 } else { 0.0 };
        }
        let (steady, random) = (read(&key, |_| 0.0), read(&key, |i| turn[i]));
        assert_eq!(steady.chars.len(), random.chars.len());
        let (steady, random) = (steady.score, random.score);
        assert!(steady > random + 20.0, "{steady} {random}");
    }

    #[test]
    fn noise_gives_no_characters() {
        for key in [vec![false; 4000], Vec::new()] {
            let x = read(&key, |_| 0.0);
            assert!(x.score.abs() < 1e-9 && x.chars.is_empty() && x.strokes.is_empty());
        }
    }

    #[test]
    fn a_node_keeps_its_best_texts() {
        let (table, calls) = (CharTable::every_letter(), CallTree::default());
        let language = Language::new(&table, &calls, None, None, &SecondConfig::default());
        let text = |last: u8| Text {
            history: language.next(language.begin(), language.start(), last).2,
            word: Word::default(),
        };
        let mut slots = Slots::new(3, 2);
        // the length tells which path gave the state
        let mut add = |s: f32, last: u8, length: u16| {
            slots.add(2, s, &text(last), || Hypothesis {
                s,
                one: s,
                level: 0.0,
                kr: 0.0,
                ki: 0.0,
                text: text(last),
                from: 0,
                length,
                before: 0.0,
                start: Start::First,
            });
            let all: Vec<(f32, u16)> = slots.of(2).map(|x| (x.s, x.length)).collect();
            all
        };
        let near = |x: (f32, u16), s: f32, length: u16| (x.0 - s).abs() < 1e-4 && x.1 == length;
        let x = add(5.0, 10, 1);
        assert!(x.len() == 1 && near(x[0], 5.0, 1), "{x:?}");
        // paths with the same text count together, and the best one of them gives the state: ln(e^5 + e^4), ln(e^5 + e^4 + e^6)
        let x = add(4.0, 10, 2);
        assert!(x.len() == 1 && near(x[0], 5.313_26, 1), "{x:?}");
        let x = add(6.0, 10, 3);
        assert!(x.len() == 1 && near(x[0], 6.407_61, 3), "{x:?}");
        // the best one of them, not their sum, is what a further path is compared with
        assert_eq!(add(6.2, 10, 4)[0].1, 4);
        assert!(near(add(3.0, 11, 5)[1], 3.0, 5));
        // a third text needs more than the worst
        assert!(near(add(3.0, 12, 6)[1], 3.0, 5));
        assert!(near(add(7.0, 12, 7)[1], 7.0, 7));
        assert_eq!(slots.nodes, 1 << 2);
        slots.clear();
        assert_eq!(slots.of(2).count(), 0);
    }
}
