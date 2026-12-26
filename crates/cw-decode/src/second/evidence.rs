//! The evidence of every possible mark on a lattice when the level of the signal is known in advance (SPEC §35, "Dowód
//! kreski").

use super::batch::{known, NOTHING};
use super::config::SecondConfig;
use super::fist::{Durations, Lengths};
use super::level::Mark;
use super::signal::Cx;

/// The evidence of every mark on a lattice (nats).
pub(super) struct Evidence {
    /// Step of the lattice (samples) and number of steps.
    pub h: usize,
    pub steps: usize,
    /// The longest mark (steps).
    longest: usize,
    /// For every end a row of all lengths from the longest to 1.
    w: Vec<f32>,
}

impl Evidence {
    /// The evidence of all marks with the lengths of some classes. `amp` = amplitude that is expected with the key down.
    pub fn new(
        b: &[Cx],
        v: &[f64],
        amp: &[f64],
        h: usize,
        lengths: &[Vec<Durations>],
        cfg: &SecondConfig,
    ) -> Evidence {
        // the level may have jumped, and a mark hidden by a fade costs only so much
        let (jump, least) = (cfg.jump_cost as f32, -cfg.miss as f32);
        let steps = b.len() / h;
        let all = || lengths.iter().flatten();
        let longest = all().map(|d| d.dash.longest()).max().unwrap_or(1);
        let shortest = all().map(|d| d.dot.first).min().unwrap_or(1);
        // sums over every mark that goes on, by its start; a part of the carrier power counts as noise
        let (mut re, mut im) = (vec![0f32; steps], vec![0f32; steps]);
        let mut energy = vec![0f32; steps];
        let mut w = vec![NOTHING; (steps + 1) * longest];
        for t in 1..=steps {
            let (mut r, mut i, mut e) = (0.0, 0.0, 0.0);
            for k in (t - 1) * h..t * h {
                let ve = v[k] + cfg.evm * amp[k] * amp[k];
                let w = 2.0 * amp[k] / ve;
                r += w * b[k].re;
                i += w * b[k].im;
                e += amp[k] * amp[k] / ve;
            }
            let (r, i, e) = (r as f32, i as f32, e as f32);
            let first = t.saturating_sub(longest);
            let row = &mut w[(t + 1) * longest - (t - first)..(t + 1) * longest];
            let sums = re[first..t].iter_mut().zip(&mut im[first..t]);
            for ((w, (re, im)), energy) in row.iter_mut().zip(sums).zip(&mut energy[first..t]) {
                *re += r;
                *im += i;
                *energy += e;
                let x = known(*re, *im, *energy);
                let jumped = (*re * *re + *im * *im) / (4.0 * *energy) - jump;
                let x = if x > jumped { x } else { jumped };
                *w = if x > least { x } else { least };
            }
            let short = row.len().saturating_sub(shortest - 1);
            row[short..].fill(NOTHING);
        }
        Evidence {
            h,
            steps,
            longest,
            w,
        }
    }

    /// The evidence of all marks that end at `t`, that of the longest one on the lattice first, that of a single step last.
    #[inline]
    pub fn row(&self, t: usize) -> &[f32] {
        &self.w[t * self.longest..(t + 1) * self.longest]
    }

    /// The evidence of the marks of the given lengths that end at `t`, that of the longest first.
    #[inline]
    pub fn marks(&self, t: usize, x: &Lengths) -> &[f32] {
        let i = (t + 1) * self.longest - x.longest();
        &self.w[i..i + x.ln_p.len()]
    }

    /// The first and the last step of a mark (samples), and its evidence.
    pub fn of(&self, (from, to): Mark) -> (usize, usize, f32) {
        let (from, to) = (from / self.h, (to / self.h).min(self.steps));
        let n = to.saturating_sub(from).clamp(1, self.longest);
        (from, to, self.w[(to + 1) * self.longest - n])
    }

    /// How strong the signal is around every step: the largest evidence of one of the `marks` within `w` steps, 0 without any.
    pub fn strength(&self, marks: &[Mark], w: usize) -> Vec<f32> {
        let mut s = vec![0f32; self.steps + 1];
        for mark in marks {
            let (from, to, e) = self.of(*mark);
            let around = from.saturating_sub(w).min(self.steps)..=(to + w).min(self.steps);
            for x in &mut s[around] {
                *x = x.max(e);
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::super::fist::{classes, durations, ANYBODY};
    use super::super::signal::tests::noise;
    use super::super::signal::FB;
    use super::*;

    /// The evidence for a tone of 0.03 from 0.4 to 0.5 s in noise of the variance 2e-4, on a lattice of 4 ms.
    fn one_mark(amp: f64) -> (Evidence, Vec<Durations>) {
        let cfg = SecondConfig::default();
        let b: Vec<Cx> = noise(0.01, 500, 11)
            .iter()
            .enumerate()
            .map(|(i, n)| Cx {
                re: n.re + if (200..250).contains(&i) { 0.03 } else { 0.0 },
                im: n.im,
            })
            .collect();
        let lengths = [durations(&[24.0], &classes()[ANYBODY], 2, &cfg)];
        let ev = Evidence::new(&b, &[2e-4; 500], &[amp; 500], 2, &lengths, &cfg);
        let [lengths] = lengths;
        (ev, lengths)
    }

    #[test]
    fn a_mark_has_the_most_evidence_where_it_is() {
        for amp in [0.03, 0.02, 0.1] {
            let (ev, lengths) = one_mark(amp);
            let (from, to, e) = ev.of((200, 250));
            assert!((from, to) == (100, 125) && e > 20.0, "{amp}: {e}");
            // a mark that is only half there, and one in the noise; a mark that nobody hears costs no more than the limit
            let (half, none) = (ev.of((226, 276)).2, ev.of((300, 350)).2);
            assert!(half < 0.75 * e, "{amp}: {half} {e}");
            assert!((-6.0..3.0).contains(&none), "{amp}: {none}");
            // the same value stands among those of the lengths of a dash (it may have 25 steps at 24 WPM)
            let x = &lengths[0].dash;
            assert!((ev.marks(125, x)[x.longest() - 25] - e).abs() < 1e-4);
            assert!((ev.row(125)[ev.longest - 25] - e).abs() < 1e-4);
        }
    }

    #[test]
    fn a_mark_longer_or_shorter_than_all_of_the_lattice_is_no_error() {
        let (ev, lengths) = one_mark(0.03);
        let (from, to, e) = ev.of((0, 500));
        assert!((from, to) == (0, 250) && (e - ev.row(250)[0]).abs() < 1e-4);
        let nothing = |e: f32| e <= NOTHING;
        assert!(nothing(ev.of((200, 201)).2));
        assert_eq!(ev.of((498, 900)).1, 250);
        // before the start of the clip there are no marks
        assert!(ev.marks(3, &lengths[0].dash).iter().all(|e| nothing(*e)));
    }

    #[test]
    fn the_strength_is_that_of_the_marks_nearby() {
        let (ev, _) = one_mark(0.03);
        let e = ev.of((200, 250)).2;
        let s = ev.strength(&[(200, 250)], (0.1 * FB) as usize / 2);
        assert_eq!(s.len(), ev.steps + 1);
        for (t, s) in s.iter().enumerate() {
            let want = if (75..=150).contains(&t) { e } else { 0.0 };
            assert!((s - want).abs() < 1e-4, "{t}");
        }
        assert!(ev.strength(&[], 25).iter().all(|s| s.abs() < 1e-9));
    }
}
