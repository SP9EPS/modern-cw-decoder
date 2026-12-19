//! Mark/space detection with adaptive thresholds (T3.1).

/// A key edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// `true` for key-down.
    pub rising: bool,
    /// Frame index at which the edge happened.
    pub frame: u64,
}

/// Detects key edges from the N=16 centre level.
pub struct MarkDetector {
    hi: f32,
    state: bool,
    run: u32,
}

impl Default for MarkDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkDetector {
    /// Create a detector in key-up state.
    pub fn new() -> Self {
        MarkDetector {
            hi: 6.0,
            state: false,
            run: 0,
        }
    }

    /// `level` = FEAT_SCALE * frame[FEAT_IDX_N16_CENTER]; `debounce` in frames (>= 1).
    pub fn push(&mut self, frame: u64, level: f32, debounce: u32) -> Option<Edge> {
        if level > self.hi {
            self.hi += 0.3 * (level - self.hi);
        } else {
            self.hi += 0.002 * (4.0 - self.hi);
        }
        self.hi = self.hi.max(4.0);
        let thr_on = (self.hi - 2.5).max(3.5);
        let thr_off = (thr_on - 0.7).max(2.8);
        let raw = if self.state {
            level > thr_off
        } else {
            level > thr_on
        };
        if raw != self.state {
            self.run += 1;
            if self.run >= debounce.max(1) {
                self.state = raw;
                self.run = 0;
                return Some(Edge {
                    rising: raw,
                    frame: frame.saturating_sub(u64::from(debounce.max(1)) - 1),
                });
            }
        } else {
            self.run = 0;
        }
        None
    }

    /// Whether the key is currently down.
    pub fn is_mark(&self) -> bool {
        self.state
    }

    /// Current peak-level estimate (diagnostics and tests).
    pub fn hi(&self) -> f32 {
        self.hi
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    fn run(levels: &[f32], debounce: u32) -> Vec<Edge> {
        let mut d = MarkDetector::new();
        levels
            .iter()
            .enumerate()
            .filter_map(|(i, &l)| d.push(i as u64, l, debounce))
            .collect()
    }

    fn seq(parts: &[(f32, usize)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|&(l, n)| std::iter::repeat_n(l, n))
            .collect()
    }

    #[test]
    fn two_edges() {
        let e = run(&seq(&[(0.5, 100), (9.0, 20), (0.5, 100)]), 2);
        assert_eq!(
            e,
            vec![
                Edge {
                    rising: true,
                    frame: 100
                },
                Edge {
                    rising: false,
                    frame: 120
                }
            ]
        );
    }

    #[test]
    fn debounce_zero_behaves_like_one() {
        let l = seq(&[(0.5, 10), (9.0, 5), (0.5, 10)]);
        assert_eq!(run(&l, 0), run(&l, 1));
        assert_eq!(
            run(&l, 1)[0],
            Edge {
                rising: true,
                frame: 10
            }
        );
    }

    #[test]
    fn single_spike_ignored() {
        let mut l = seq(&[(0.5, 50)]);
        l.push(9.0);
        l.extend(seq(&[(0.5, 50)]));
        assert!(run(&l, 2).is_empty());
    }

    #[test]
    fn noise_gives_no_edges() {
        let mut rng = Rng::from_seed(1);
        let l: Vec<f32> = (0..10_000).map(|_| (0.5 + rng.normal()) as f32).collect();
        assert!(run(&l, 3).is_empty());
    }

    #[test]
    fn weak_signal_edges() {
        let l = seq(&[(0.5, 40), (5.0, 12), (0.5, 12), (5.0, 12), (0.5, 40)]);
        let e = run(&l, 2);
        let frames: Vec<(bool, u64)> = e.iter().map(|e| (e.rising, e.frame)).collect();
        assert_eq!(
            frames,
            vec![(true, 40), (false, 52), (true, 64), (false, 76)]
        );
    }

    #[test]
    fn hi_attack_is_fast() {
        let mut d = MarkDetector::new();
        for f in 0..5 {
            d.push(f, 11.0, 2);
        }
        // 0.3 attack per frame: 11 - 5 * 0.7^5 ≈ 10.2 (a slower tracker stays far below)
        assert!(d.hi() > 9.5, "{}", d.hi());
    }

    #[test]
    fn hi_decays_after_strong_signal() {
        let mut d = MarkDetector::new();
        let mut f = 0u64;
        for _ in 0..20 {
            for _ in 0..10 {
                d.push(f, 11.0, 2);
                f += 1;
            }
            for _ in 0..10 {
                d.push(f, 0.5, 2);
                f += 1;
            }
        }
        assert!(d.hi() > 9.0);
        for _ in 0..1250 {
            d.push(f, 0.5, 2);
            f += 1;
        }
        assert!(d.hi() < 6.0, "{}", d.hi());
        assert!(!d.is_mark());
    }
}
