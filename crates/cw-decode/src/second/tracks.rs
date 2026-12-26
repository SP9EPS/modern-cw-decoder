//! What the searches remember about the moments before: scores for every speed over time, recent hypotheses.

use super::batch::NOTHING;
use super::fist::Lengths;
use std::ops::Range;

/// The numbers of the bits that are set, the lowest first.
#[inline]
pub(super) fn bits(mut x: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (x != 0).then(|| {
            let k = x.trailing_zeros() as usize;
            x &= x - 1;
            k
        })
    })
}

/// A score for every speed and moment, `NOTHING` before the first moment and until it is set.
pub(super) struct Track {
    margin: usize,
    moments: usize,
    s: Vec<f32>,
}

impl Track {
    /// `longest` = the longest element that is looked for.
    pub fn new(speeds: usize, moments: usize, longest: usize) -> Track {
        Track {
            margin: longest,
            moments: longest + moments,
            s: vec![NOTHING; speeds * (longest + moments)],
        }
    }

    #[inline]
    pub fn set(&mut self, speed: usize, t: usize, s: f32) {
        self.s[speed * self.moments + self.margin + t] = s;
    }

    #[inline]
    pub fn get(&self, speed: usize, t: usize) -> f32 {
        self.s[speed * self.moments + self.margin + t]
    }

    /// The scores at the moments at which an element that ends at `t` may have begun, that of the longest one first.
    #[inline]
    pub fn window(&self, speed: usize, t: usize, x: &Lengths) -> &[f32] {
        let i = speed * self.moments + self.margin + t - x.longest();
        &self.s[i..i + x.ln_p.len()]
    }

    /// The same scores to be changed.
    #[inline]
    pub fn window_mut(&mut self, speed: usize, t: usize, x: &Lengths) -> &mut [f32] {
        let i = speed * self.moments + self.margin + t - x.longest();
        &mut self.s[i..i + x.ln_p.len()]
    }
}

/// A range of places that holds all those at which the sum of two values reaches `floor`.
#[inline]
pub(super) fn reach(a: &[f32], b: &[f32], floor: f32) -> Option<Range<usize>> {
    const N: usize = 8;
    let any = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .fold(false, |any, (a, b)| any | (a + b >= floor))
    };
    let n = a.len().min(b.len());
    let mut parts = a[..n].chunks(N).zip(b[..n].chunks(N));
    let count = parts.len();
    let first = parts.position(|(a, b)| any(a, b))?;
    let last = parts
        .rposition(|(a, b)| any(a, b))
        .map_or(first, |i| first + 1 + i);
    debug_assert!(last < count);
    Some(first * N..((last + 1) * N).min(n))
}

/// The hypotheses of one speed in rows for every moment. Every one has a number; the old ones are forgotten.
pub(super) struct Rows<T> {
    /// Number of the first hypothesis of every moment, and the number after the last one.
    first: Vec<u32>,
    /// Number of `x[0]`.
    base: usize,
    x: Vec<T>,
}

impl<T> Rows<T> {
    pub fn new() -> Rows<T> {
        Rows {
            first: vec![0],
            base: 0,
            x: Vec::new(),
        }
    }

    /// The number of the next hypothesis.
    #[inline]
    pub fn next(&self) -> usize {
        self.base + self.x.len()
    }

    #[inline]
    pub fn push(&mut self, x: T) {
        self.x.push(x);
    }

    /// Ends the row of a moment; the rows more than `longest` moments before it are not needed any more.
    #[inline]
    pub fn end(&mut self, longest: usize) {
        self.first.push(self.next() as u32);
        if let Some(t) = self.first.len().checked_sub(longest + 2) {
            let old = self.first[t] as usize - self.base;
            if old > 1024 && old > self.x.len() / 2 {
                self.x.drain(..old);
                self.base += old;
            }
        }
    }

    /// The numbers of the hypotheses of a moment.
    #[inline]
    pub fn row(&self, t: usize) -> Range<usize> {
        self.first[t] as usize..self.first[t + 1] as usize
    }

    #[inline]
    pub fn get(&self, i: usize) -> &T {
        &self.x[i - self.base]
    }

    #[inline]
    pub fn all(&self, row: Range<usize>) -> &[T] {
        &self.x[row.start - self.base..row.end - self.base]
    }

    #[inline]
    pub fn all_mut(&mut self, row: Range<usize>) -> &mut [T] {
        &mut self.x[row.start - self.base..row.end - self.base]
    }
}

#[cfg(test)]
mod tests {
    use super::super::config::SecondConfig;
    use super::super::fist::{classes, durations};
    use super::*;

    #[test]
    fn the_bits_come_in_order() {
        assert_eq!(
            bits(1 << 63 | 1 << 5 | 1).collect::<Vec<_>>(),
            [0, 5, 63],
            "lowest first"
        );
        assert_eq!(bits(0).count(), 0);
    }

    /// The place of the shortest length.
    fn w_last(x: &Lengths) -> usize {
        x.ln_p.len() - 1
    }

    #[test]
    fn a_window_ends_with_the_shortest_element() {
        let x = &durations(&[25.0], &classes()[1], 2, &SecondConfig::default())[0].dash;
        let mut a = Track::new(2, 200, 100);
        a.set(1, 50, 7.0);
        a.set(0, 50, 5.0);
        assert!((a.get(1, 50) - 7.0).abs() < 1e-9);
        let w = a.window(1, 50 + x.first, x);
        assert!(w.len() == x.ln_p.len() && (w[w.len() - 1] - 7.0).abs() < 1e-9);
        let w = a.window(1, 50 + x.longest(), x);
        assert!((w[0] - 7.0).abs() < 1e-9 && w[1..].iter().all(|s| *s == NOTHING));
        // before the first moment there is nothing
        assert!(a.window(0, 0, x).iter().all(|s| *s == NOTHING));
        a.window_mut(0, 60 + x.first, x)[w_last(x)] = 3.0;
        assert!((a.get(0, 60) - 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_reach_holds_every_place_that_counts() {
        for n in [1usize, 7, 8, 9, 40, 41] {
            let b = vec![0f32; n];
            assert_eq!(reach(&vec![-1.0; n], &b, 0.0), None);
            for i in 0..n {
                for j in i..n {
                    let mut a = vec![-1.0; n];
                    (a[i], a[j]) = (0.0, 1.0);
                    let r = reach(&a, &b, 0.0).unwrap();
                    assert!(r.contains(&i) && r.contains(&j) && r.end <= n);
                    assert!(r.start + 8 > i && r.end <= j + 8);
                }
            }
        }
        assert_eq!(reach(&[], &[], 0.0), None);
    }

    #[test]
    fn old_rows_are_forgotten_and_the_numbers_stay() {
        let mut r = Rows::new();
        for t in 0..5000usize {
            for k in 0..t % 4 {
                r.push((t, k));
            }
            r.end(10);
            for back in 0..=t.min(10) {
                let row = r.row(t - back);
                assert_eq!(row.len(), (t - back) % 4);
                assert!(r.all(row.clone()).iter().all(|x| x.0 == t - back));
                assert!(row.enumerate().all(|(k, i)| *r.get(i) == (t - back, k)));
            }
        }
        assert!(r.x.len() < 4000 && r.next() == 7500);
        let last = r.row(4999);
        r.all_mut(last.clone())[0].1 = 9;
        assert_eq!(r.get(last.start).1, 9);
    }
}
