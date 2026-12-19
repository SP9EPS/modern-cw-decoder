//! Deterministic random numbers (SPEC §4): SplitMix64 seeding, xoshiro256**.

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

fn splitmix_step(state: &mut u64) -> u64 {
    *state = state.wrapping_add(GOLDEN);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// One SplitMix64 step from state `v` (SPEC §4 "mix").
pub fn mix(v: u64) -> u64 {
    let mut s = v;
    splitmix_step(&mut s)
}

/// Deterministic xoshiro256** generator.
#[derive(Clone, Debug)]
pub struct Rng {
    seed: u64,
    s: [u64; 4],
}

impl Rng {
    /// Create a generator from a seed.
    pub fn from_seed(seed: u64) -> Self {
        let mut st = seed;
        let s = [
            splitmix_step(&mut st),
            splitmix_step(&mut st),
            splitmix_step(&mut st),
            splitmix_step(&mut st),
        ];
        Rng { seed, s }
    }

    /// The seed this generator was created with.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Independent child generator; does not depend on how much was drawn.
    pub fn fork(&self, label: u64) -> Rng {
        Rng::from_seed(mix(self.seed ^ mix(label)))
    }

    /// Next raw 64-bit value.
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.s;
        let r = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        r
    }

    /// Uniform value in `[0, 1)`.
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    /// Uniform value in `[a, b)`.
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.f64()
    }

    /// Integer in `[a, b)`; requires `a < b`.
    pub fn int_range(&mut self, a: i64, b: i64) -> i64 {
        let span = (b - a) as f64;
        let v = a + (self.f64() * span).floor() as i64;
        v.clamp(a, b.max(a + 1) - 1)
    }

    /// `true` with probability `p`.
    pub fn bool(&mut self, p: f64) -> bool {
        self.f64() < p
    }

    /// Standard normal value (Box–Muller, no caching).
    pub fn normal(&mut self) -> f64 {
        let u1 = 1.0 - self.f64();
        let u2 = self.f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }

    /// Log-uniform value in `[a, b)`; requires `0 < a < b`.
    pub fn log_uniform(&mut self, a: f64, b: f64) -> f64 {
        self.range(a.ln(), b.ln()).exp()
    }

    /// Exponential variate with the given rate.
    pub fn exp(&mut self, rate: f64) -> f64 {
        -(1.0 - self.f64()).ln() / rate
    }

    /// An element drawn uniformly from `items` (non-empty); one draw of [`Rng::int_range`].
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.int_range(0, items.len() as i64) as usize]
    }

    /// The value of an entry of `table` (non-empty) drawn with probability proportional to its
    /// weight; one draw of [`Rng::choose_weighted`].
    pub fn pick_weighted<'a, T>(&mut self, table: &'a [(f64, T)]) -> &'a T {
        let w: Vec<f64> = table.iter().map(|t| t.0).collect();
        &table[self.choose_weighted(&w)].1
    }

    /// Index drawn with probability proportional to `weights` (non-empty).
    pub fn choose_weighted(&mut self, weights: &[f64]) -> usize {
        let total: f64 = weights.iter().sum();
        let x = self.f64() * total;
        let mut acc = 0.0;
        for (i, w) in weights.iter().enumerate() {
            acc += w;
            if acc > x {
                return i;
            }
        }
        weights.len().saturating_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_is_one_int_range_draw() {
        let items = ["a", "b", "c", "d", "e"];
        let (mut a, mut b) = (Rng::from_seed(7), Rng::from_seed(7));
        for _ in 0..100 {
            let want = items[b.int_range(0, items.len() as i64) as usize];
            assert_eq!(*a.pick(&items), want);
        }
        assert_eq!(a.next_u64(), b.next_u64());
    }

    #[test]
    fn pick_weighted_is_one_choose_weighted_draw() {
        let table = [(3.0, "x"), (1.0, "y"), (0.0, "never"), (2.0, "z")];
        let w = [3.0, 1.0, 0.0, 2.0];
        let (mut a, mut b) = (Rng::from_seed(11), Rng::from_seed(11));
        for _ in 0..200 {
            let got = *a.pick_weighted(&table);
            assert_eq!(got, table[b.choose_weighted(&w)].1);
            assert_ne!(got, "never");
        }
        assert_eq!(a.next_u64(), b.next_u64());
    }

    #[test]
    fn splitmix_vectors() {
        let mut s = 0u64;
        assert_eq!(splitmix_step(&mut s), 0xE220A8397B1DCDAF);
        assert_eq!(splitmix_step(&mut s), 0x6E789E6AA1B965F4);
        assert_eq!(splitmix_step(&mut s), 0x06C45D188009454F);
        assert_eq!(mix(0), 0xE220A8397B1DCDAF);
    }

    #[test]
    fn xoshiro_vectors() {
        let mut r = Rng::from_seed(0);
        assert_eq!(r.next_u64(), 0x99EC5F36CB75F2B4);
        assert_eq!(r.next_u64(), 0xBF6E1F784956452A);
        assert_eq!(r.next_u64(), 0x1A5F849D4933E6E0);
        let mut r = Rng::from_seed(42);
        assert_eq!(r.seed(), 42);
        assert_eq!(r.next_u64(), 0x15780B2E0C2EC716);
        assert_eq!(r.next_u64(), 0x6104D9866D113A7E);
        assert_eq!(r.next_u64(), 0xAE17533239E499A1);
        assert_eq!(r.f64(), 0.9246929453253876);
    }

    #[test]
    fn fork_vectors() {
        let mut f = Rng::from_seed(42).fork(7);
        assert_eq!(f.seed(), 0x6EAB8625DF268FBC);
        assert_eq!(f.next_u64(), 0x03EDAC21209632E8);
    }

    #[test]
    fn normal_vector() {
        let v = Rng::from_seed(1).normal();
        assert!((v - (-1.5452228371402943)).abs() < 1e-12);
    }

    #[test]
    fn fork_independent_of_usage() {
        let mut r = Rng::from_seed(5);
        let mut a = r.fork(7);
        r.next_u64();
        let mut b = r.fork(7);
        for _ in 0..10 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut c = r.fork(1);
        let mut d = r.fork(2);
        assert_ne!(c.next_u64(), d.next_u64());
    }

    #[test]
    fn f64_statistics() {
        let mut r = Rng::from_seed(3);
        let mut sum = 0.0;
        for _ in 0..100_000 {
            let v = r.f64();
            assert!((0.0..1.0).contains(&v));
            sum += v;
        }
        assert!((sum / 100_000.0 - 0.5).abs() < 0.01);
    }

    #[test]
    fn normal_statistics() {
        let mut r = Rng::from_seed(4);
        let n = 100_000;
        let v: Vec<f64> = (0..n).map(|_| r.normal()).collect();
        let mean = v.iter().sum::<f64>() / n as f64;
        let var = v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / n as f64;
        assert!(mean.abs() < 0.02);
        assert!((var - 1.0).abs() < 0.03);
    }

    #[test]
    fn weighted_and_int_range() {
        let mut r = Rng::from_seed(9);
        for _ in 0..1000 {
            assert_eq!(r.choose_weighted(&[0.0, 1.0, 0.0]), 1);
        }
        let mut seen = [false; 3];
        for _ in 0..1000 {
            let v = r.int_range(3, 6);
            assert!((3..6).contains(&v));
            seen[(v - 3) as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn misc_distributions() {
        let mut r = Rng::from_seed(11);
        for _ in 0..1000 {
            let v = r.range(2.0, 3.0);
            assert!((2.0..3.0).contains(&v));
            let l = r.log_uniform(1.0, 100.0);
            assert!((1.0..100.0).contains(&l));
            assert!(r.exp(2.0) >= 0.0);
        }
        assert!(!r.bool(0.0));
        assert!(r.bool(1.0));
    }
}
