//! Feature extraction FeatV1 (SPEC §8).

use crate::channelizer::Cplx;
use cw_core::consts::{FEAT_SCALE, N_FEAT};
use cw_core::decoder::FeatFrame;
use cw_core::rng::Rng;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

const SIDE_WINDOW: usize = 1000;
const REF_EVERY: u64 = 25;

/// Comfort noise (SPEC §8.7): the noise power is `exp(top - COMFORT_D_TARGET)` per baseband sample.
pub const COMFORT_D_TARGET: f64 = 15.0;
/// Comfort noise switches on when `top - ref` exceeds this value (ln units, SPEC §8.7).
pub const COMFORT_D_ON: f64 = 15.5;
/// Comfort noise switches off when `top - ref` falls below `COMFORT_D_ON - COMFORT_HYSTERESIS`.
pub const COMFORT_HYSTERESIS: f64 = 2.0;
/// Frames after a comfort-noise switch at which the window of `ref` restarts (SPEC §8.7).
const COMFORT_RESTART_FRAMES: u64 = 20;
/// Fixed seed of the comfort-noise generator.
const COMFORT_SEED: u64 = 0x0043_4F4D_464F_5254;
/// Quantile of `ln P_32[0]` that defines `top`.
const TOP_QUANTILE: f64 = 0.95;

/// Process-wide default of comfort noise for extractors created afterwards (measurement switch).
static COMFORT_DEFAULT: AtomicBool = AtomicBool::new(true);

/// Sets whether extractors created from now on use comfort noise (SPEC §8.7). The default is on;
/// `bench --no-comfort-noise` and `gen-train` turn it off. Not a user setting.
pub fn set_comfort_noise_default(on: bool) {
    COMFORT_DEFAULT.store(on, Ordering::Relaxed);
}

/// Whether extractors created now use comfort noise.
pub fn comfort_noise_default() -> bool {
    COMFORT_DEFAULT.load(Ordering::Relaxed)
}

/// State of the conditional comfort noise (SPEC §8.7): decisions come from the stream *without* the
/// added noise, so the switch does not depend on the noise it adds.
struct Comfort {
    rng: Rng,
    /// The last 64 baseband samples before the noise was added.
    ring_raw: Vec<Cplx>,
    raw_lo: Vec<f64>,
    raw_hi: Vec<f64>,
    raw_top: Vec<f64>,
    ref_raw: f64,
    top: f64,
    active: bool,
    /// Standard deviation of each noise component.
    sigma: f64,
    /// Index of the last sample that got noise (`-1`: none yet).
    last_noisy: i64,
    /// Index of the last frame whose windows contained a noisy sample (`-1`: none yet).
    last_dirty_frame: i64,
}

impl Comfort {
    fn new() -> Self {
        Comfort {
            rng: Rng::from_seed(COMFORT_SEED),
            ring_raw: vec![(0.0, 0.0); 64],
            raw_lo: vec![0.0; SIDE_WINDOW],
            raw_hi: vec![0.0; SIDE_WINDOW],
            raw_top: vec![0.0; SIDE_WINDOW],
            ref_raw: 0.0,
            top: 0.0,
            active: false,
            sigma: 0.0,
            last_noisy: -1,
            last_dirty_frame: -1,
        }
    }
}

/// Precomputed DFT coefficients for one window length and `K` bins (`k_min .. k_min + K`).
///
/// The coefficients are stored sample by sample (`cre[n][j]` is the real part for sample `n` and
/// bin `k_min + j`), so one pass over the window updates the accumulators of all bins. Every bin
/// still adds its terms in sample order, with the same expressions as the one-bin-at-a-time form,
/// so each power is the same `f64` bit for bit (checked against the old form in the tests).
struct Bank<const K: usize> {
    k_min: i32,
    /// `cre[n][j] + i * cim[n][j]` = w[n] * exp(-j 2 pi k (n - N/2) / N) for k = k_min + j
    cre: Vec<[f64; K]>,
    cim: Vec<[f64; K]>,
    inv_sum_w2: f64,
}

impl<const K: usize> Bank<K> {
    fn new(n: usize, k_min: i32) -> Self {
        let w: Vec<f64> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / n as f64).cos())
            .collect();
        let sum_w2: f64 = w.iter().map(|v| v * v).sum();
        let mut cre = vec![[0.0; K]; n];
        let mut cim = vec![[0.0; K]; n];
        for j in 0..K {
            let k = k_min + j as i32;
            for i in 0..n {
                let ang = -2.0 * PI * f64::from(k) * (i as f64 - n as f64 / 2.0) / n as f64;
                cre[i][j] = w[i] * ang.cos();
                cim[i][j] = w[i] * ang.sin();
            }
        }
        Bank {
            k_min,
            cre,
            cim,
            inv_sum_w2: 1.0 / sum_w2,
        }
    }

    /// Powers of all `K` bins for the `n` samples `x` (the window, in time order).
    fn powers(&self, x: &[(f64, f64)]) -> [f64; K] {
        let mut re = [0.0f64; K];
        let mut im = [0.0f64; K];
        for ((cr, ci), &(br, bi)) in self.cre.iter().zip(&self.cim).zip(x) {
            for j in 0..K {
                re[j] += cr[j] * br - ci[j] * bi;
                im[j] += cr[j] * bi + ci[j] * br;
            }
        }
        let mut out = [0.0f64; K];
        for j in 0..K {
            out[j] = (re[j] * re[j] + im[j] * im[j]) * self.inv_sum_w2;
        }
        out
    }

    /// Power of the single bin `k` for the window `x` (the rare comfort-noise path needs only a few bins).
    fn power(&self, k: i32, x: &[(f64, f64)]) -> f64 {
        let j = (k - self.k_min) as usize;
        let (mut re, mut im) = (0.0, 0.0);
        for ((cr, ci), &(br, bi)) in self.cre.iter().zip(&self.cim).zip(x) {
            re += cr[j] * br - ci[j] * bi;
            im += cr[j] * bi + ci[j] * br;
        }
        (re * re + im * im) * self.inv_sum_w2
    }
}

/// The 64 samples `c - 32 ..= c + 31` of `ring` (indexed by sample number modulo 64) in time order,
/// as `f64`; samples before the start of the stream are zero.
fn window64(ring: &[Cplx], c: i64) -> [(f64, f64); 64] {
    let mut win = [(0.0f64, 0.0f64); 64];
    for (n, w) in win.iter_mut().enumerate() {
        let s = c - 32 + n as i64;
        if s >= 0 {
            let v = ring[(s as u64 % 64) as usize];
            *w = (f64::from(v.0), f64::from(v.1));
        }
    }
    win
}

/// Streaming extractor of FeatV1 frames from 500 Hz baseband.
pub struct FeatureExtractor {
    b16: Bank<7>,
    b32: Bank<7>,
    b64: Bank<13>,
    ring: Vec<Cplx>,
    total: u64,
    frames: u64,
    side_lo: Vec<f64>,
    side_hi: Vec<f64>,
    scratch: Vec<f64>,
    reference: f64,
    /// First frame of the window of `ref` (after a comfort-noise switch; 0 = no restart).
    window_start: u64,
    comfort: Option<Box<Comfort>>,
}

impl Default for FeatureExtractor {
    fn default() -> Self {
        Self::new()
    }
}

fn pct_q(v: &mut [f64], q: f64) -> f64 {
    let idx = (q * (v.len() as f64 - 1.0)).floor() as usize;
    *v.select_nth_unstable_by(idx, f64::total_cmp).1
}

fn pct(v: &mut [f64]) -> f64 {
    pct_q(v, 0.2)
}

impl FeatureExtractor {
    /// Create an extractor in cold-start state; comfort noise follows [`comfort_noise_default`].
    pub fn new() -> Self {
        Self::with_comfort_noise(comfort_noise_default())
    }

    /// Create an extractor in cold-start state with comfort noise (SPEC §8.7) on or off.
    pub fn with_comfort_noise(comfort: bool) -> Self {
        FeatureExtractor {
            b16: Bank::new(16, -3),
            b32: Bank::new(32, -3),
            b64: Bank::new(64, -6),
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

    /// Whether comfort noise is currently being added (always `false` when it is switched off).
    pub fn comfort_noise_active(&self) -> bool {
        self.comfort.as_ref().is_some_and(|c| c.active)
    }

    /// Consumes baseband samples, appends complete frames to `out`.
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
            // frame i is ready when b[2i + 31] is known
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
        // the three windows are centred on the same sample: 16 samples c-8 .., 32 samples c-16 ..,
        // 64 samples c-32 ..
        let win = window64(&self.ring, c);
        let p16 = self.b16.powers(&win[24..40]);
        let p32 = self.b32.powers(&win[16..48]);
        let p64 = self.b64.powers(&win);
        // bins of the 16-window: k = -3 ..= 3 at indices 0 ..= 6
        let lo = ((p16[0] + p16[1]) / 2.0 + 1e-12).ln();
        let hi = ((p16[5] + p16[6]) / 2.0 + 1e-12).ln();
        let ln32_0 = (p32[3] + 1e-12).ln();
        let slot = (i % SIDE_WINDOW as u64) as usize;
        self.side_lo[slot] = lo;
        self.side_hi[slot] = hi;
        if let Some(cf) = self.comfort.as_mut() {
            // windows without a noisy sample see the same values in both streams
            let (rlo, rhi, rtop) = if cf.last_noisy >= c - 32 {
                cf.last_dirty_frame = i as i64;
                let raw = window64(&cf.ring_raw, c);
                let q16 = |k| self.b16.power(k, &raw[24..40]);
                (
                    ((q16(-3) + q16(-2)) / 2.0 + 1e-12).ln(),
                    ((q16(2) + q16(3)) / 2.0 + 1e-12).ln(),
                    (self.b32.power(0, &raw[16..48]) + 1e-12).ln(),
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
        let feat_ln = |l: f64| (((l - r).clamp(-3.0, 12.0)) / f64::from(FEAT_SCALE)) as f32;
        let feat = |p: f64| feat_ln((p + 1e-12).ln());
        let mut f = [0.0f32; N_FEAT];
        for (j, &p) in p16[2..5].iter().enumerate() {
            f[j] = feat(p);
        }
        for (j, &p) in p32.iter().enumerate() {
            f[3 + j] = if j == 3 { feat_ln(ln32_0) } else { feat(p) };
        }
        for (j, &p) in p64.iter().enumerate() {
            f[10 + j] = feat(p);
        }
        f
    }

    /// Number of frames produced so far.
    pub fn frames_emitted(&self) -> u64 {
        self.frames
    }

    /// Current noise reference level (ln power), for diagnostics.
    pub fn noise_ref(&self) -> f32 {
        self.reference as f32
    }
}

#[cfg(test)]
mod reference;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channelizer::Channelizer;
    use cw_core::rng::Rng;
    use cw_core::timing::frames_for_samples;
    use cw_testkit::read_f32;

    fn extract(bb: &[Cplx]) -> Vec<FeatFrame> {
        let mut e = FeatureExtractor::new();
        let mut out = Vec::new();
        e.process(bb, &mut out);
        assert_eq!(e.frames_emitted() as usize, out.len());
        out
    }

    fn to_bb(x: &[f32], f0: f64) -> Vec<Cplx> {
        let mut c = Channelizer::new(f0);
        let mut out = Vec::new();
        c.process(x, &mut out);
        out
    }

    fn compare_golden(frames: &[FeatFrame]) {
        let want = read_f32("testdata/golden/feat_v1_expected.f32");
        assert_eq!(frames.len(), 735);
        assert_eq!(want.len(), 735 * N_FEAT);
        for (i, f) in frames.iter().enumerate() {
            for (j, v) in f.iter().enumerate() {
                let w = want[i * N_FEAT + j];
                assert!((v - w).abs() <= 2e-3, "frame {i} feat {j}: {v} vs {w}");
            }
        }
    }

    #[test]
    fn golden_from_baseband() {
        let raw = read_f32("testdata/golden/chan_bb_expected.f32");
        let bb: Vec<Cplx> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| (c[0], c[1]))
            .collect();
        compare_golden(&extract(&bb));
    }

    #[test]
    fn golden_full_chain() {
        let x = read_f32("testdata/golden/chan_input_8k.f32");
        let frames = extract(&to_bb(&x, 605.0));
        assert_eq!(frames.len(), frames_for_samples(x.len()));
        compare_golden(&frames);
    }

    #[test]
    fn frame_counts() {
        for m in [0usize, 31, 32, 33, 34, 100, 1500] {
            let want = if m < 32 { 0 } else { (m - 32) / 2 + 1 };
            assert_eq!(extract(&vec![(0.1, 0.0); m]).len(), want, "{m}");
        }
    }

    #[test]
    fn block_independence_and_range() {
        let raw = read_f32("testdata/golden/chan_bb_expected.f32");
        let bb: Vec<Cplx> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| (c[0], c[1]))
            .collect();
        let whole = extract(&bb);
        let mut e = FeatureExtractor::new();
        let mut out = Vec::new();
        let lens = [1usize, 7, 160, 1024, 333];
        let (mut pos, mut k) = (0, 0);
        while pos < bb.len() {
            let end = (pos + lens[k % 5]).min(bb.len());
            e.process(&bb[pos..end], &mut out);
            pos = end;
            k += 1;
        }
        assert_eq!(out, whole);
        for f in &whole {
            assert!(f.iter().all(|v| (-0.75..=3.0).contains(v)));
        }
    }

    fn sigma(a: f64, snr_db: f64) -> f64 {
        (a * a / 2.0 * 4000.0 / (2500.0 * 10f64.powf(snr_db / 10.0))).sqrt()
    }

    fn mean_levels(x: &[f32]) -> [f64; 3] {
        let frames = extract(&to_bb(x, 600.0));
        let tail = &frames[1200..];
        let m = |idx: usize| {
            4.0 * tail.iter().map(|f| f64::from(f[idx])).sum::<f64>() / tail.len() as f64
        };
        [m(1), m(6), m(16)]
    }

    fn signal(carrier_amp: f64, snr_db: f64, noise_sigma: Option<f64>, seed: u64) -> Vec<f32> {
        let mut rng = Rng::from_seed(seed);
        let s = noise_sigma.unwrap_or_else(|| sigma(carrier_amp, snr_db));
        (0..96_000)
            .map(|n| {
                let t = n as f64 / 8000.0;
                (carrier_amp * (2.0 * PI * 600.0 * t).cos() + s * rng.normal()) as f32
            })
            .collect()
    }

    #[test]
    fn spec_check_values() {
        let near = |got: [f64; 3], want: [f64; 3], tol: f64| {
            for i in 0..3 {
                assert!((got[i] - want[i]).abs() <= tol, "{got:?} vs {want:?}");
            }
        };
        near(mean_levels(&signal(0.0, 0.0, Some(1.0), 1)), [0.5; 3], 0.15);
        near(
            mean_levels(&signal(1.0, 0.0, None, 2)),
            [5.05, 5.74, 6.43],
            0.25,
        );
        near(
            mean_levels(&signal(1.0, 20.0, None, 3)),
            [9.66, 10.35, 11.05],
            0.25,
        );
    }

    #[test]
    fn level_invariance() {
        let x = signal(1.0, 5.0, None, 4);
        let y: Vec<f32> = x.iter().map(|v| v * 0.01).collect();
        let (fa, fb) = (extract(&to_bb(&x, 600.0)), extract(&to_bb(&y, 600.0)));
        for (a, b) in fa.iter().zip(&fb).skip(400) {
            for j in 0..N_FEAT {
                assert!((a[j] - b[j]).abs() <= 0.01);
            }
        }
    }

    #[test]
    fn noise_ref_on_silence_and_between_updates() {
        let mut e = FeatureExtractor::new();
        let mut out = Vec::new();
        e.process(&vec![(0.0, 0.0); 200], &mut out);
        assert!((f64::from(e.noise_ref()) - 1e-12f64.ln()).abs() < 1e-4);
        // noisy input: ref changes only on frames with i % 25 == 0
        let mut rng = Rng::from_seed(9);
        let mut last = e.noise_ref();
        for _ in 0..300 {
            let b: Vec<Cplx> = (0..2)
                .map(|_| (rng.normal() as f32, rng.normal() as f32))
                .collect();
            let before = e.frames_emitted();
            e.process(&b, &mut out);
            if e.frames_emitted() != before && !(e.frames_emitted() - 1).is_multiple_of(25) {
                assert_eq!(e.noise_ref().to_bits(), last.to_bits());
            }
            last = e.noise_ref();
        }
    }

    #[test]
    fn matches_naive_reference_across_ring_wrap() {
        let mut rng = Rng::from_seed(10);
        let n_bb = 5200; // 2584 frames: the 1000-frame side ring wraps twice
        let bb: Vec<Cplx> = (0..n_bb)
            .map(|m| {
                let a = 1.0 + 4.0 * ((m / 700) % 3) as f64; // level steps
                let keyed = if (m / 40) % 2 == 0 { 3.0 } else { 0.0 };
                ((a * rng.normal() + keyed) as f32, (a * rng.normal()) as f32)
            })
            .collect();
        let got = extract(&bb);
        let (b16, b32, b64) = (
            reference::RefBank::new(16, -3, 3),
            reference::RefBank::new(32, -3, 3),
            reference::RefBank::new(64, -6, 6),
        );
        let sample = |s: i64| -> (f64, f64) {
            if s < 0 {
                (0.0, 0.0)
            } else {
                (f64::from(bb[s as usize].0), f64::from(bb[s as usize].1))
            }
        };
        let (mut lo, mut hi) = (Vec::new(), Vec::new());
        let mut reference = 0.0;
        for (i, g) in got.iter().enumerate() {
            let c = 2 * i as i64;
            let p16 = |k| b16.power(k, c - 8, &sample);
            lo.push(((p16(-3) + p16(-2)) / 2.0 + 1e-12).ln());
            hi.push(((p16(2) + p16(3)) / 2.0 + 1e-12).ln());
            if i % 25 == 0 {
                let from = i.saturating_sub(999);
                let pick = |v: &[f64]| {
                    let mut w = v[from..=i].to_vec();
                    w.sort_by(f64::total_cmp);
                    w[(0.2 * (w.len() as f64 - 1.0)).floor() as usize]
                };
                reference = pick(&lo).max(pick(&hi));
            }
            let f = |p: f64| ((((p + 1e-12).ln() - reference).clamp(-3.0, 12.0)) / 4.0) as f32;
            assert!((g[1] - f(p16(0))).abs() < 1e-5, "frame {i} idx 1");
            assert!(
                (g[6] - f(b32.power(0, c - 16, &sample))).abs() < 1e-5,
                "frame {i} idx 6"
            );
            assert!(
                (g[16] - f(b64.power(0, c - 32, &sample))).abs() < 1e-5,
                "frame {i} idx 16"
            );
        }
        assert!(got.len() > 2500);
    }

    #[test]
    fn digital_silence() {
        let f = extract(&vec![(0.0, 0.0); 3000]);
        assert!(f.iter().all(|fr| fr.iter().all(|v| v.abs() < 1e-6)));
    }

    /// Keyed carrier of amplitude 1 on digital silence (no noise at all), `n` baseband samples.
    fn keyed_silence(n: usize) -> Vec<Cplx> {
        (0..n)
            .map(|m| {
                if (m / 150) % 3 == 0 {
                    (1.0, 0.0)
                } else {
                    (0.0, 0.0)
                }
            })
            .collect()
    }

    fn run_extractor(comfort: bool, bb: &[Cplx]) -> (Vec<FeatFrame>, bool) {
        let mut e = FeatureExtractor::with_comfort_noise(comfort);
        let mut out = Vec::new();
        e.process(bb, &mut out);
        (out, e.comfort_noise_active())
    }

    #[test]
    fn comfort_noise_is_off_for_normal_levels() {
        // +20 dB carrier in noise: top - ref stays far below COMFORT_D_ON
        let bb = to_bb(&signal(1.0, 20.0, None, 3), 600.0);
        let (on, active) = run_extractor(true, &bb);
        let (off, _) = run_extractor(false, &bb);
        assert!(!active);
        assert_eq!(on, off);
    }

    #[test]
    fn comfort_noise_floor_on_digital_silence() {
        let bb = keyed_silence(40_000);
        let (off, active_off) = run_extractor(false, &bb);
        let (on, active) = run_extractor(true, &bb);
        assert!(!active_off && active);
        let level = |fr: &[FeatFrame], pick: &dyn Fn(usize) -> bool| {
            let v: Vec<f64> = fr
                .iter()
                .enumerate()
                .skip(8000)
                .filter(|(i, _)| pick(*i))
                .map(|(_, f)| 4.0 * f64::from(f[6]))
                .collect();
            v.iter().sum::<f64>() / v.len() as f64
        };
        // frames well inside a gap (keyed 150 samples on, 300 off; frame i is at sample 2i)
        let in_gap = |i: usize| (2 * i % 450) > 200 && (2 * i % 450) < 400;
        let in_key = |i: usize| (2 * i % 450) > 50 && (2 * i % 450) < 100;
        // without noise the gap sits at the reference (silence): level near 0 and the key is clamped
        assert!(level(&off, &in_gap).abs() < 0.5);
        // with comfort noise the gap looks like a noise floor and the key is still saturated
        let g = level(&on, &in_gap);
        assert!((0.0..2.0).contains(&g), "{g}");
        assert!(level(&on, &in_key) > 10.0);
    }

    #[test]
    fn comfort_noise_restarts_the_reference_window() {
        // 2 s of digital silence, then a keyed carrier: ref must leave ln(1e-12) = -27.6 within
        // about a second of the noise switching on, not after the 4 s window has passed
        let mut bb = vec![(0.0f32, 0.0f32); 1000];
        bb.extend(keyed_silence(3000));
        let mut e = FeatureExtractor::with_comfort_noise(true);
        let mut out = Vec::new();
        e.process(&bb, &mut out);
        assert!(e.comfort_noise_active());
        assert!((-20.0..-5.0).contains(&e.noise_ref()), "{}", e.noise_ref());
        let mut off = FeatureExtractor::with_comfort_noise(false);
        off.process(&bb, &mut out);
        assert!(off.noise_ref() < -27.0);
    }

    #[test]
    fn comfort_noise_is_deterministic_and_block_independent() {
        let bb = keyed_silence(12_000);
        let (whole, _) = run_extractor(true, &bb);
        let (again, _) = run_extractor(true, &bb);
        assert_eq!(whole, again);
        let mut e = FeatureExtractor::with_comfort_noise(true);
        let mut out = Vec::new();
        let lens = [1usize, 5, 31, 160, 1024, 333];
        let (mut pos, mut k) = (0, 0);
        while pos < bb.len() {
            let end = (pos + lens[k % 6]).min(bb.len());
            e.process(&bb[pos..end], &mut out);
            pos = end;
            k += 1;
        }
        assert_eq!(out, whole);
    }

    #[test]
    fn comfort_noise_switches_off_again_with_hysteresis() {
        let mut bb = keyed_silence(8_000);
        bb.extend(std::iter::repeat_n((0.0, 0.0), 12_000));
        let mut e = FeatureExtractor::with_comfort_noise(true);
        let mut out = Vec::new();
        e.process(&bb[..8_000], &mut out);
        assert!(e.comfort_noise_active());
        e.process(&bb[8_000..], &mut out);
        // 12 000 baseband samples = 6000 frames of silence flush the 1000-frame window
        assert!(!e.comfort_noise_active());
        assert!(out.iter().all(|f| f.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn comfort_noise_default_switch() {
        assert!(comfort_noise_default());
        let before = FeatureExtractor::new();
        assert!(before.comfort.is_some());
        set_comfort_noise_default(false);
        let off = FeatureExtractor::new();
        set_comfort_noise_default(true);
        assert!(off.comfort.is_none());
        assert!(FeatureExtractor::new().comfort.is_some());
    }

    #[test]
    fn neighbour_does_not_clog_normalisation() {
        let mut rng = Rng::from_seed(5);
        let a = 1.0;
        let s = sigma(a, 20.0);
        let x: Vec<f32> = (0..96_000)
            .map(|n| {
                let t = f64::from(n) / 8000.0;
                let on = (t % 0.4) < 0.4 * 0.62;
                let tone = if on {
                    a * (2.0 * PI * 675.0 * t).cos()
                } else {
                    0.0
                };
                (tone + s * rng.normal()) as f32
            })
            .collect();
        let frames = extract(&to_bb(&x, 600.0));
        let tail = &frames[1200..];
        let m = 4.0 * tail.iter().map(|f| f64::from(f[6])).sum::<f64>() / tail.len() as f64;
        assert!((-0.5..=1.5).contains(&m), "{m}");
    }
    /// Runs `process` over `bb` in blocks of `block` samples; returns the frames and whether the
    /// comfort noise was active at the end of any block.
    fn run_blocks<E>(
        mut e: E,
        bb: &[Cplx],
        block: usize,
        step: impl Fn(&mut E, &[Cplx], &mut Vec<FeatFrame>) -> bool,
    ) -> (Vec<FeatFrame>, bool) {
        let mut out = Vec::new();
        let mut seen_active = false;
        for chunk in bb.chunks(block) {
            seen_active |= step(&mut e, chunk, &mut out);
        }
        (out, seen_active)
    }

    fn assert_same_bits(got: &[FeatFrame], want: &[FeatFrame], what: &str) {
        assert_eq!(got.len(), want.len(), "{what}: frame count");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            for (j, (a, b)) in g.iter().zip(w).enumerate() {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "{what}: frame {i} feature {j}: {a} vs {b}"
                );
            }
        }
    }

    /// Noise with level steps, keyed bursts and stretches of silence, from a cold start.
    fn random_baseband(n: usize, seed: u64) -> Vec<Cplx> {
        let mut rng = Rng::from_seed(seed);
        (0..n)
            .map(|m| {
                let a = 0.01 + 3.0 * ((m / 1300) % 5) as f64; // level steps over four decades
                let keyed = if (m / 60) % 3 == 0 { 20.0 * a } else { 0.0 };
                let quiet = (m / 4000) % 4 == 3; // digital silence: exercises the 1e-12 floor
                if quiet {
                    (0.0, 0.0)
                } else {
                    ((a * rng.normal() + keyed) as f32, (a * rng.normal()) as f32)
                }
            })
            .collect()
    }

    #[test]
    fn matches_the_old_extractor_bit_for_bit() {
        let inputs = [
            ("random", random_baseband(20_000, 77)),
            ("keyed silence", keyed_silence(20_000)),
        ];
        for (name, bb) in &inputs {
            for comfort in [false, true] {
                let (want, _) = run_blocks(
                    reference::RefExtractor::with_comfort_noise(comfort),
                    bb,
                    usize::MAX,
                    |e, b, o| {
                        e.process(b, o);
                        false
                    },
                );
                assert!(want.len() > 9_900);
                for block in [usize::MAX, 1, 7, 160, 333] {
                    let (got, active) = run_blocks(
                        FeatureExtractor::with_comfort_noise(comfort),
                        bb,
                        block,
                        |e, b, o| {
                            e.process(b, o);
                            e.comfort_noise_active()
                        },
                    );
                    assert_same_bits(
                        &got,
                        &want,
                        &format!("{name}, comfort {comfort}, blocks {block}"),
                    );
                    if *name == "keyed silence" && comfort && block == 160 {
                        assert!(active, "the comfort-noise path was not exercised");
                    }
                }
            }
        }
    }
}
