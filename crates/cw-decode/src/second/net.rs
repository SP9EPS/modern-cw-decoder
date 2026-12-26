//! What the network says about the characters and word gaps of a path (SPEC §35, "Język, lista znaków, głos sieci").

use super::config::SecondConfig;
use cw_core::consts::VOCAB;
use cw_core::token::SPACE;

/// Log-odds of every token in a frame of 16 ms.
type Odds = [f32; VOCAB];

/// Time between two frames (s).
const FRAME_S: f64 = 0.016;
/// Where the row of a moment is: this much before its place in the rows (s). The time of the first row is 0.199 s (SPEC §9), so a
/// character comes out 10 ms after the start of the next one.
const NEXT_S: f64 = 0.189;
/// The same for a moment counted from the end of a character: the next one usually begins three dots later.
const END_S: f64 = 0.192;
const END_DOTS: f64 = 3.07;
/// Frames on either side that count for a moment; the maxima over them need every fifth frame only.
const AROUND: isize = 5;

/// The number nearest to `x`, 0 for a negative one.
#[inline]
fn nearest(x: f64) -> usize {
    let i = x as usize;
    i + usize::from(x - i as f64 >= 0.5)
}

/// The largest odds in a window that grows with the gap after a character.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Window {
    next: u32,
    most: f32,
}

/// The evidence of the network for one clip.
pub(super) struct NetVoice {
    /// The largest odds within 5 frames.
    near: Vec<Odds>,
    /// The largest odds in the window in which a character comes out when the next one follows, and in that before a break.
    next: Vec<Odds>,
    last: Vec<Odds>,
    /// Those of a space within 5 frames.
    space: Vec<f32>,
    w_net: f32,
    w_space: f32,
    limit: f32,
}

impl NetVoice {
    /// `ln_p` = log-probabilities of the tokens, a row for every frame; none = no network.
    pub fn new(ln_p: &[f32], cfg: &SecondConfig) -> NetVoice {
        let mut odds: Vec<Odds> = ln_p.as_chunks::<VOCAB>().0.iter().map(odds_of).collect();
        // nothing is known about what comes out after the end of the clip
        if !odds.is_empty() {
            odds.push([0.0; VOCAB]);
        }
        let largest = |a: isize, e: isize| -> Vec<Odds> {
            (0..odds.len() as isize)
                .map(|j| {
                    let mut o = [f32::NEG_INFINITY; VOCAB];
                    let end = (j + e + 1).min(odds.len() as isize);
                    for r in &odds[(j + a).max(0) as usize..end as usize] {
                        for (o, r) in o.iter_mut().zip(r) {
                            *o = o.max(*r);
                        }
                    }
                    o
                })
                .collect()
        };
        let near = largest(-AROUND, AROUND);
        NetVoice {
            space: near.iter().map(|o| o[usize::from(SPACE)]).collect(),
            near,
            next: largest(-AROUND, 8),
            last: largest(0, 16),
            w_net: cfg.w_net as f32,
            w_space: cfg.w_space as f32,
            limit: cfg.net_limit as f32,
        }
    }

    /// Whether there is no network.
    pub fn is_empty(&self) -> bool {
        self.near.is_empty()
    }

    /// The most that it can say for a token.
    #[inline]
    pub fn most(&self) -> f32 {
        if self.is_empty() {
            0.0
        } else {
            self.w_net * self.limit
        }
    }

    #[inline]
    fn weigh(&self, odds: f32) -> f32 {
        self.w_net * odds.clamp(-self.limit, self.limit)
    }

    /// Evidence for a token that ends at `end` with the dot length `dot` (s): when the next character follows, and before a
    /// break.
    #[inline]
    pub fn after(&self, end: f64, dot: f64) -> impl Fn(u8) -> [f32; 2] + '_ {
        let j = nearest((end + END_DOTS * dot - END_S) / FRAME_S).min(self.next.len().max(1) - 1);
        let rows = self.next.get(j).zip(self.last.get(j));
        move |token| {
            rows.map_or([0.0; 2], |(next, last)| {
                [next, last].map(|r| self.weigh(r[usize::from(token)]))
            })
        }
    }

    /// Evidence for a token whose follower begins at `t` (s).
    #[inline]
    pub fn before(&self, t: f64) -> impl Fn(u8) -> f32 + '_ {
        let row = self
            .near
            .get(nearest((t - NEXT_S) / FRAME_S).min(self.near.len().max(1) - 1));
        move |token| row.map_or(0.0, |r| self.weigh(r[usize::from(token)]))
    }

    /// The largest log-odds for a token whose follower begins at `t` (s); `None` without a network.
    pub fn odds_before(&self, token: u8, t: f64) -> Option<f32> {
        let most = self.near.len().checked_sub(1)?;
        let row = &self.near[nearest((t - NEXT_S) / FRAME_S).min(most)];
        Some(row[usize::from(token)])
    }

    /// Evidence for a token that ends at `end` (s) before a word gap of `gap` (s): it comes out when the next word begins, or
    /// after some ten dots at the latest. `window` belongs to this character; the gap only grows from call to call.
    #[inline]
    pub fn before_word(&self, window: &mut Window, end: f64, dot: f64, gap: f64, token: u8) -> f32 {
        self.odds(window, end, dot, gap, token)
            .map_or(0.0, |x| self.weigh(x))
    }

    /// The largest log-odds for a token after which `gap` (s) follows; `None` without a network.
    #[inline]
    fn odds(&self, w: &mut Window, end: f64, dot: f64, gap: f64, token: u8) -> Option<f32> {
        let most = self.near.len().checked_sub(1)?;
        let at = |t: f64| nearest((t - NEXT_S) / FRAME_S);
        let of = |j: usize| self.near[j.min(most)][usize::from(token)];
        if w.next == 0 {
            *w = Window {
                next: (at(end + 3.0 * dot) + 5) as u32,
                most: f32::NEG_INFINITY,
            };
        }
        let last = at(end + gap.min(10.0 * dot));
        while (w.next as usize) < last {
            w.most = w.most.max(of(w.next as usize));
            w.next += 5;
        }
        Some(of(last).max(w.most))
    }

    /// Whether the network hears a token that ends at `end` and is followed by `gap` (s).
    pub fn hears(&self, token: u8, end: f64, dot: f64, gap: f64) -> bool {
        self.odds(&mut Window::default(), end, dot, gap, token)
            .is_some_and(|x| x > 0.0)
    }

    /// Evidence for a word gap of `gap` (s) after a character that ends at `end`. `window` belongs to this character; the gap
    /// only grows from call to call.
    #[inline]
    pub fn space(&self, w: &mut Window, end: f64, dot: f64, gap: f64) -> f32 {
        let Some(most) = self.space.len().checked_sub(1) else {
            return 0.0;
        };
        let look = |w: &mut Window| {
            w.most = w.most.max(self.space[(w.next as usize).min(most)]);
            w.next += 5;
        };
        if w.next == 0 {
            *w = Window {
                next: (nearest((end + END_DOTS * dot - END_S) / FRAME_S) + 4) as u32,
                most: f32::NEG_INFINITY,
            };
            look(w);
        }
        let last = nearest((end + gap + dot - END_S) / FRAME_S);
        while w.next as usize <= last {
            look(w);
        }
        self.w_space * w.most.clamp(-self.limit, self.limit)
    }
}

/// The largest log-odds for a token whose follower begins at `t` (s), as [`NetVoice::odds_before`], from the rows themselves:
/// for a few places only.
pub(super) fn odds_before(ln_p: &[f32], token: u8, t: f64) -> Option<f32> {
    let rows = ln_p.as_chunks::<VOCAB>().0;
    let around = AROUND as usize;
    let j = nearest((t - NEXT_S) / FRAME_S).min(rows.len());
    let near = j.saturating_sub(around)..(j + 1 + around).min(rows.len());
    let odds = rows[near].iter().map(|r| odds_of(r)[usize::from(token)]);
    // nothing is known about what comes out after the end of the clip
    let after = (j + around >= rows.len()).then_some(0.0);
    let most = odds.chain(after).fold(f32::NEG_INFINITY, f32::max);
    (!rows.is_empty()).then_some(most)
}

/// Log-odds of every token against all others: where another one comes out, it is not this one.
fn odds_of(row: &[f32; VOCAB]) -> Odds {
    // a value that is no number has no chance
    let r = row.map(|x| {
        if x.is_nan() {
            f32::NEG_INFINITY
        } else {
            x.min(88.0)
        }
    });
    let top = (0..VOCAB).fold(0, |a, b| if r[b] > r[a] { b } else { a });
    let rest: f32 = (0..VOCAB).filter(|c| *c != top).map(|c| r[c].exp()).sum();
    let mut o = [0f32; VOCAB];
    for (c, o) in o.iter_mut().enumerate() {
        let others = if c == top { rest } else { 1.0 - r[c].exp() };
        *o = r[c] - others.max(1e-12).ln();
    }
    o
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::code::tokens;
    use super::*;

    pub fn token(sign: &str) -> u8 {
        if sign == " " {
            SPACE
        } else {
            tokens(sign).unwrap()[0]
        }
    }

    /// Log-probabilities of a network that is sure of `out` = (frame, sign) and hears nothing else.
    pub fn network(frames: usize, out: &[(usize, &str)], sure: f32) -> Vec<f32> {
        let mut ln_p = vec![((1.0 - sure) / 48.0).ln(); frames * VOCAB];
        for i in 0..frames {
            let k = out
                .iter()
                .find(|x| x.0 == i)
                .map_or(0, |x| usize::from(token(x.1)));
            ln_p[i * VOCAB + k] = sure.ln();
        }
        ln_p
    }

    fn voice(ln_p: &[f32]) -> NetVoice {
        let cfg = SecondConfig {
            w_net: 1.0,
            w_space: 1.0,
            ..SecondConfig::default()
        };
        NetVoice::new(ln_p, &cfg)
    }

    #[test]
    fn the_evidence_stands_where_the_next_character_begins() {
        let n = voice(&network(200, &[(100, "K")], 0.999));
        let (k, y) = (token("K"), token("Y"));
        let t = 100.0 * 0.016 + 0.189;
        assert!((n.most() - 7.0).abs() < 1e-6 && n.before(t)(k) <= n.most());
        assert!(n.before(t)(k) > 6.0 && n.before(t + 0.05)(k) > 6.0);
        assert!(n.before(t + 0.15)(k) < -6.0 && n.before(t - 0.15)(k) < -6.0);
        // where one character comes out, another one does not, although the blank is unlikely there
        assert!(n.before(t)(y) < -6.0);
        // before a break it may come out later: here 150 ms after the usual time
        let end = 100.0 * 0.016 + 0.192 - 3.07 * 0.04 - 0.15;
        let [next, last] = n.after(end, 0.04)(k);
        assert!(next < -6.0 && last > 6.0);
    }

    #[test]
    fn a_window_that_grows_is_the_same_as_one_from_the_start() {
        // spaces and letters at many places, odds of every size
        let mut ln_p = Vec::new();
        for (i, x) in cw_testkit::noise(3.0, 400 * VOCAB, 7).iter().enumerate() {
            ln_p.push(-x.abs() - if i % VOCAB == 0 { 0.0 } else { 2.0 });
        }
        let n = voice(&ln_p);
        let same = |x: f32, y: f32| (x - y).abs() < 1e-6;
        for (end, dot) in [(0.0, 0.12), (1.0, 0.04), (5.9, 0.03), (6.6, 0.06)] {
            let (mut a, mut b) = (Window::default(), Window::default());
            for g in 1..200 {
                let gap = f64::from(g) * 0.004;
                let k = token("K");
                let fresh = |f: &dyn Fn(&mut Window) -> f32| f(&mut Window::default());
                let space = fresh(&|w| n.space(w, end, dot, gap));
                assert!(same(n.space(&mut a, end, dot, gap), space));
                let word = fresh(&|w| n.before_word(w, end, dot, gap, k));
                assert!(same(n.before_word(&mut b, end, dot, gap, k), word));
            }
        }
    }

    #[test]
    fn a_space_is_heard_after_its_word() {
        let n = voice(&network(200, &[(100, "K"), (106, " ")], 0.999));
        // the "K" ends so that it comes out at frame 100
        let end = 100.0 * 0.016 + 0.192 - 3.07 * 0.04;
        let space = |gap| n.space(&mut Window::default(), end, 0.04, gap);
        assert!(space(0.4) > 6.0, "{}", space(0.4));
        let early = n.space(&mut Window::default(), end - 0.5, 0.04, 0.3);
        assert!(early < -6.0, "{early}");
        assert!(n.hears(token("K"), end, 0.04, 0.4) && !n.hears(token("Y"), end, 0.04, 0.4));
    }

    #[test]
    fn nothing_is_known_after_the_end_and_without_a_network() {
        let n = voice(&network(200, &[(100, "K")], 0.999));
        let k = token("K");
        assert!(n.before(3.0)(k) < -6.0);
        let none = |x: &[f32]| x.iter().all(|x| x.abs() < 1e-9);
        assert!(none(&[n.before(3.6)(k)]) && none(&n.after(3.6, 0.04)(k)));
        let n = voice(&[]);
        assert!(n.is_empty() && none(&[n.most()]) && !n.hears(k, 1.0, 0.04, 0.3));
        assert!(none(&[n.before(1.0)(k)]) && none(&n.after(1.0, 0.04)(k)));
        let w = &mut Window::default();
        assert!(none(&[n.space(w, 1.0, 0.04, 0.3)]));
        assert!(none(&[n.before_word(w, 1.0, 0.04, 0.3, k)]));
    }

    #[test]
    fn values_that_are_no_numbers_do_no_harm() {
        let mut ln_p = network(50, &[(20, "K")], 0.9);
        (ln_p[0], ln_p[60], ln_p[120]) = (f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
        ln_p[200..260].fill(f32::NAN);
        ln_p[300..360].fill(f32::INFINITY);
        let n = voice(&ln_p);
        for rows in [&n.near, &n.next, &n.last] {
            assert!(rows.iter().flatten().all(|x| !x.is_nan()));
        }
    }

    #[test]
    fn halves_are_rounded_up() {
        for (x, n) in [(-3.0, 0), (0.49, 0), (0.5, 1), (1.5, 2), (2.49, 2)] {
            assert_eq!(nearest(x), n);
        }
        assert_eq!(nearest(0.499_999_999_999_999_94), 0);
        assert_eq!(nearest(f64::NAN), 0);
    }
}
