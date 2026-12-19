//! The extractor as it was before the all-bins-in-one-pass form (one bin at a time, windows read
//! through a closure): the pattern the new one must match bit for bit.

use super::*;

/// DFT coefficients for one window length (one bin per row).
pub struct RefBank {
    k_min: i32,
    coef: Vec<Vec<(f64, f64)>>,
    inv_sum_w2: f64,
}

impl RefBank {
    pub fn new(n: usize, k_min: i32, k_max: i32) -> Self {
        let w: Vec<f64> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / n as f64).cos())
            .collect();
        let sum_w2: f64 = w.iter().map(|v| v * v).sum();
        let coef = (k_min..=k_max)
            .map(|k| {
                (0..n)
                    .map(|i| {
                        let ang = -2.0 * PI * f64::from(k) * (i as f64 - n as f64 / 2.0) / n as f64;
                        (w[i] * ang.cos(), w[i] * ang.sin())
                    })
                    .collect()
            })
            .collect();
        RefBank {
            k_min,
            coef,
            inv_sum_w2: 1.0 / sum_w2,
        }
    }

    /// Power of bin `k` for the window starting at global sample `start`.
    pub fn power(&self, k: i32, start: i64, sample: &dyn Fn(i64) -> (f64, f64)) -> f64 {
        let c = &self.coef[(k - self.k_min) as usize];
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &(cr, ci)) in c.iter().enumerate() {
            let (br, bi) = sample(start + i as i64);
            re += cr * br - ci * bi;
            im += cr * bi + ci * br;
        }
        (re * re + im * im) * self.inv_sum_w2
    }
}

/// The old `FeatureExtractor` (same state, same arithmetic, old `frame`).
pub struct RefExtractor {
    b16: RefBank,
    b32: RefBank,
    b64: RefBank,
    ring: Vec<Cplx>,
    total: u64,
    frames: u64,
    side_lo: Vec<f64>,
    side_hi: Vec<f64>,
    scratch: Vec<f64>,
    reference: f64,
    window_start: u64,
    comfort: Option<Box<Comfort>>,
}

impl RefExtractor {
    pub fn with_comfort_noise(comfort: bool) -> Self {
        RefExtractor {
            b16: RefBank::new(16, -3, 3),
            b32: RefBank::new(32, -3, 3),
            b64: RefBank::new(64, -6, 6),
            ring: vec![(0.0, 0.0); 64],
            total: 0,
            frames: 0,
            side_lo: vec![0.0; SIDE_WINDOW],
            side_hi: vec![0.0; SIDE_WINDOW],
            scratch: Vec::with_capacity(SIDE_WINDOW),
            reference: 0.0,
            window_start: 0,
            comfort: comfort.then(|| Box::new(Comfort::new())),
        }
    }

    pub fn process(&mut self, baseband: &[Cplx], out: &mut Vec<FeatFrame>) {
        for &b in baseband {
            let slot = (self.total % 64) as usize;
            let mut noisy = b;
            if let Some(cf) = self.comfort.as_mut() {
                cf.ring_raw[slot] = b;
                if cf.active {
                    let re = f64::from(b.0) + cf.sigma * cf.rng.normal();
                    let im = f64::from(b.1) + cf.sigma * cf.rng.normal();
                    noisy = (re as f32, im as f32);
                    cf.last_noisy = self.total as i64;
                }
            }
            self.ring[slot] = noisy;
            self.total += 1;
            while self.total >= 32 + 2 * self.frames {
                let f = self.frame();
                out.push(f);
                self.frames += 1;
            }
        }
    }

    fn frame(&mut self) -> FeatFrame {
        let i = self.frames;
        let c = 2 * i as i64;
        let ring = &self.ring;
        let sample = |s: i64| -> (f64, f64) {
            if s < 0 {
                (0.0, 0.0)
            } else {
                let v = ring[(s as u64 % 64) as usize];
                (f64::from(v.0), f64::from(v.1))
            }
        };
        let s16 = c - 8;
        let s32 = c - 16;
        let s64 = c - 32;
        let p16 = |k| self.b16.power(k, s16, &sample);
        let lo = ((p16(-3) + p16(-2)) / 2.0 + 1e-12).ln();
        let hi = ((p16(2) + p16(3)) / 2.0 + 1e-12).ln();
        let p32_0 = self.b32.power(0, s32, &sample);
        let ln32_0 = (p32_0 + 1e-12).ln();
        let slot = (i % SIDE_WINDOW as u64) as usize;
        self.side_lo[slot] = lo;
        self.side_hi[slot] = hi;
        if let Some(cf) = self.comfort.as_mut() {
            // windows without a noisy sample see the same values in both streams
            let (rlo, rhi, rtop) = if cf.last_noisy >= c - 32 {
                cf.last_dirty_frame = i as i64;
                let ring_raw = &cf.ring_raw;
                let raw = |s: i64| -> (f64, f64) {
                    if s < 0 {
                        (0.0, 0.0)
                    } else {
                        let v = ring_raw[(s as u64 % 64) as usize];
                        (f64::from(v.0), f64::from(v.1))
                    }
                };
                let q16 = |k| self.b16.power(k, s16, &raw);
                (
                    ((q16(-3) + q16(-2)) / 2.0 + 1e-12).ln(),
                    ((q16(2) + q16(3)) / 2.0 + 1e-12).ln(),
                    (self.b32.power(0, s32, &raw) + 1e-12).ln(),
                )
            } else {
                (lo, hi, ln32_0)
            };
            cf.raw_lo[slot] = rlo;
            cf.raw_hi[slot] = rhi;
            cf.raw_top[slot] = rtop;
        }
        if i.is_multiple_of(REF_EVERY) {
            let n = (i + 1).min(SIDE_WINDOW as u64) as usize;
            let start0 = i + 1 - n as u64;
            if self.window_start <= start0 {
                self.scratch.clear();
                self.scratch.extend_from_slice(&self.side_lo[..n]);
                // the first `n` slots hold exactly frames 0..n while i < 1000;
                // afterwards the ring holds the last 1000 frames in any order
                let a = pct(&mut self.scratch);
                self.scratch.clear();
                self.scratch.extend_from_slice(&self.side_hi[..n]);
                let b = pct(&mut self.scratch);
                self.reference = a.max(b);
            } else if self.window_start <= i {
                // window restarted by a comfort-noise switch (SPEC §8.7): only frames since then
                let gather = |ring: &[f64], out: &mut Vec<f64>, from: u64| {
                    out.clear();
                    out.extend((from..=i).map(|f| ring[(f % SIDE_WINDOW as u64) as usize]));
                };
                gather(&self.side_lo, &mut self.scratch, self.window_start);
                let a = pct(&mut self.scratch);
                gather(&self.side_hi, &mut self.scratch, self.window_start);
                let b = pct(&mut self.scratch);
                self.reference = a.max(b);
            }
            if let Some(cf) = self.comfort.as_mut() {
                self.scratch.clear();
                self.scratch.extend_from_slice(&cf.raw_top[..n]);
                cf.top = pct_q(&mut self.scratch, TOP_QUANTILE);
                cf.ref_raw = if cf.last_dirty_frame < start0 as i64 && self.window_start <= start0 {
                    self.reference
                } else {
                    self.scratch.clear();
                    self.scratch.extend_from_slice(&cf.raw_lo[..n]);
                    let a = pct(&mut self.scratch);
                    self.scratch.clear();
                    self.scratch.extend_from_slice(&cf.raw_hi[..n]);
                    a.max(pct(&mut self.scratch))
                };
                let d = cf.top - cf.ref_raw;
                let was = cf.active;
                if !cf.active && d > COMFORT_D_ON {
                    cf.active = true;
                } else if cf.active && d < COMFORT_D_ON - COMFORT_HYSTERESIS {
                    cf.active = false;
                }
                if cf.active != was {
                    // the first sample in the new state is b[2i + 32]; frame f has its 16-window
                    // from b[2f - 8], so f = i + 20 is the first frame entirely in the new state
                    self.window_start = i + COMFORT_RESTART_FRAMES;
                }
                cf.sigma = (0.5 * (cf.top - COMFORT_D_TARGET).exp()).sqrt();
            }
        }
        let r = self.reference;
        let feat_ln = |l: f64| (((l - r).clamp(-3.0, 12.0)) / 4.0) as f32;
        let feat = |p: f64| feat_ln((p + 1e-12).ln());
        let mut f = [0.0f32; N_FEAT];
        for (j, k) in (-1..=1).enumerate() {
            f[j] = feat(p16(k));
        }
        for (j, k) in (-3..=3).enumerate() {
            f[3 + j] = if k == 0 {
                feat_ln(ln32_0)
            } else {
                feat(self.b32.power(k, s32, &sample))
            };
        }
        for (j, k) in (-6..=6).enumerate() {
            f[10 + j] = feat(self.b64.power(k, s64, &sample));
        }
        f
    }
}
