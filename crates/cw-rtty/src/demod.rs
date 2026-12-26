//! Tone-pair demodulator with automatic threshold control (T36.5, SPEC §17.9).
//!
//! 8 kHz audio → complex baseband at the pair centre → for each tone a non-coherent matched filter
//! (the baseband rotated to the tone and summed over one bit) → amplitude envelopes → decision value
//! `llr` (log-likelihood ratio of mark, positive = mark).
//!
//! The level statistics ([`Atc`]) learn only from bit centres that the caller (the character sync)
//! points at through [`Demod::process_with`]; learning from every sample biases the thresholds, because
//! samples near bit edges fall more often into the class of the shorter runs (space).

use crate::config::RttyConfig;
use crate::error::RttyError;
use cw_dsp::channelizer::{Channelizer, Cplx};
use std::f64::consts::PI;

/// Audio sample rate (SPEC §1).
const FS: f64 = 8000.0;
/// Group delay of the channelizers (128 input samples), seconds.
pub const FRONT_DELAY_S: f64 = 128.0 / FS;
/// Time constant of the per-tone level means, in learned bits. *(tuned)*
pub const ATC_BITS: f64 = 16.0;
/// Time constant of the shared noise variance, in learned bits. *(tuned)*
pub const ATC_VAR_BITS: f64 = 64.0;
/// Learned bits per class and tone before the statistics are used.
pub const ATC_MIN_COUNT: u64 = 4;

/// Which front end produces the baseband.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// The channelizer of SPEC §7 (500 Hz, flat to about ±94 Hz).
    Spec7,
    /// A wider filter (T36.5, K3 of 2026-11-30). Up to [`NARROW_SHIFT_MAX_HZ`] it is the comparison front end
    /// of T36.5 (cut-off 200 Hz, decimation 8, 1 kHz); above it the front end the wide shifts need: cut-off
    /// `shift / 2 + 100 Hz`, 1 kHz up to a cut-off of 400 Hz and 2 kHz above it ([`wide_params`]).
    Wide,
}

impl Front {
    /// The front end a receiver of this shift needs: the channel of SPEC §7 up to
    /// [`NARROW_SHIFT_MAX_HZ`] (170 Hz keeps its path bit for bit), the wide one above it.
    pub fn for_shift(shift_hz: f64) -> Front {
        if shift_hz <= NARROW_SHIFT_MAX_HZ {
            Front::Spec7
        } else {
            Front::Wide
        }
    }
}

/// The largest shift the channel of SPEC §7 carries (its flat part is about ±94 Hz; tones at ±120 Hz still
/// pass), Hz.
pub const NARROW_SHIFT_MAX_HZ: f64 = 240.0;

/// Cut-off (Hz) and decimation of the wide front end for `shift_hz` (SPEC §17.9). Up to
/// [`NARROW_SHIFT_MAX_HZ`] the comparison values of T36.5 (200 Hz, 8); above them the cut-off is 100 Hz past
/// the outer tone, and the decimation 8 (1 kHz) while the cut-off stays at or below 400 Hz, else 4 (2 kHz).
pub fn wide_params(shift_hz: f64) -> (f64, u64) {
    if shift_hz <= NARROW_SHIFT_MAX_HZ {
        return (200.0, 8);
    }
    let cutoff = shift_hz / 2.0 + 100.0;
    (cutoff, if cutoff <= 400.0 { 8 } else { 4 })
}

/// How the two tones are combined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    /// ATC: each tone contributes its own Gaussian log-likelihood ratio (own threshold and weight), so
    /// a faded tone gets a small weight (SPEC §17.9).
    Atc,
    /// Both tones with the mean weight and no thresholds: `w̄ · (a_mark − a_space)` (optimal in AWGN).
    Plain,
    /// [`Decision::Plain`] for finding the characters; their data bits by the level of each tone, which follows the fading and is taken as
    /// uncertain (T69.6): the presence or the absence of the tone that is strong now decides, and one that has faded says little.
    /// The rule of the programs.
    #[default]
    Level,
}

/// One demodulator output sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemodSample {
    /// Baseband time of the sample (no delay correction), seconds.
    pub t_s: f64,
    /// Matched-filter amplitudes of mark and space.
    pub a: [f32; 2],
    /// Matched-filter amplitude at the pair centre (0 Hz in baseband), where an RTTY signal has
    /// little energy: a noise reference for the squelch (T36.20).
    pub a_ref: f32,
    /// Log-likelihood ratio of mark (positive = mark).
    pub llr: f32,
}

/// The wide front end: mixer, 257-tap Hamming-windowed sinc, decimation by `decim`.
struct WideFront {
    phase: f64,
    freq: f64,
    h: Vec<f64>,
    ring: Vec<(f64, f64)>,
    n: u64,
    decim: u64,
}

const WIDE_TAPS: usize = 257;

impl WideFront {
    fn new(freq: f64, cutoff_hz: f64, decim: u64) -> Self {
        let fc = cutoff_hz / FS;
        let sinc = |x: f64| {
            if x.abs() < 1e-12 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            }
        };
        let raw: Vec<f64> = (0..WIDE_TAPS)
            .map(|j| {
                let m = j as f64 - 128.0;
                2.0 * fc * sinc(2.0 * fc * m) * (0.54 - 0.46 * (2.0 * PI * j as f64 / 256.0).cos())
            })
            .collect();
        let s: f64 = raw.iter().sum();
        WideFront {
            phase: -2.0 * PI * freq / FS,
            freq,
            h: raw.iter().map(|v| v / s).collect(),
            ring: vec![(0.0, 0.0); 2 * WIDE_TAPS],
            n: 0,
            decim,
        }
    }

    fn process(&mut self, audio: &[f32], out: &mut Vec<Cplx>) {
        for &x in audio {
            self.phase = (self.phase + 2.0 * PI * self.freq / FS).rem_euclid(2.0 * PI);
            let (s, c) = self.phase.sin_cos();
            let xv = f64::from(x);
            let p = (self.n % WIDE_TAPS as u64) as usize;
            let z = (xv * c, -xv * s);
            self.ring[p] = z;
            self.ring[p + WIDE_TAPS] = z;
            if self.n.is_multiple_of(self.decim) {
                let (mut re, mut im) = (0.0, 0.0);
                for (j, h) in self.h.iter().enumerate() {
                    let z = self.ring[p + WIDE_TAPS - j];
                    re += h * z.0;
                    im += h * z.1;
                }
                out.push((re as f32, im as f32));
            }
            self.n += 1;
        }
    }
}

enum FrontImpl {
    Spec7(Box<Channelizer>),
    Wide(Box<WideFront>),
}

/// Level statistics of one tone envelope: mean with the tone absent (`mu[0]`) and present (`mu[1]`).
#[derive(Clone, Copy, Debug, Default)]
struct ToneStats {
    mu: [f64; 2],
    count: [u64; 2],
}

impl ToneStats {
    /// Updates the mean of the class (running mean until `1/alpha` samples, then exponential) and
    /// returns the squared residual.
    fn update(&mut self, a: f64, present: bool, alpha: f64) -> f64 {
        let k = usize::from(present);
        self.count[k] += 1;
        let step = alpha.max(1.0 / self.count[k] as f64);
        self.mu[k] += step * (a - self.mu[k]);
        let r = a - self.mu[k];
        r * r
    }

    fn gap(&self) -> f64 {
        (self.mu[1] - self.mu[0]).max(0.0)
    }

    fn threshold(&self) -> f64 {
        0.5 * (self.mu[0] + self.mu[1])
    }
}

/// One way of following the levels of the tones ([`Decision::Level`]).
#[derive(Clone, Copy, Debug)]
struct Pace {
    /// Bits over which the level is followed.
    bits: f64,
    /// Weight of the long-run mean level beside them, bits.
    prior: f64,
    /// The likelihood is the mean over levels this many nepers of power apart.
    spread: f64,
    /// Factor on the ratios found this way.
    trust: f64,
}

/// The ways of [`Decision::Level`]: a steady level and a fading one; the one that explained the last characters better is used. *(tuned)*
const PACES: [Pace; 2] = [
    Pace {
        bits: 1.0,
        prior: 1e6,
        spread: 0.3,
        trust: 1.0,
    },
    Pace {
        bits: 3.0,
        prior: 0.5,
        spread: 2.0,
        trust: 0.7,
    },
];

/// How much of the fit of a way is kept from one character to the next. *(tuned)*
const FIT_KEEP: f64 = 0.9;
/// Share of the powers of both tones that leaks into an absent one. *(tuned)*
const LEAK: f64 = 0.003;

/// `ln I0(x)` (Abramowitz and Stegun 9.8.1 and 9.8.2).
fn ln_i0(x: f64) -> f64 {
    let poly = |t: f64, c: &[f64]| c.iter().rev().fold(0.0, |s, c| s * t + c);
    if x < 3.75 {
        let c = [
            1.0, 3.5156229, 3.0899424, 1.2067492, 0.2659732, 0.0360768, 0.0045813,
        ];
        poly((x / 3.75).powi(2), &c).ln()
    } else {
        let c = [
            0.39894228,
            0.01328592,
            0.00225319,
            -0.00157565,
            0.00916281,
            -0.02057706,
            0.02635537,
            -0.01647633,
            0.00392377,
        ];
        x - 0.5 * x.ln() + poly(3.75 / x, &c).ln()
    }
}

/// The powers of both tones as [`Decision::Level`] follows them.
#[derive(Clone, Copy, Debug, Default)]
struct Levels {
    /// Mean power of an absent tone.
    noise: f64,
    noise_n: f64,
    /// Long-run mean power of a tone that is there.
    mean: [f64; 2],
    mean_n: [f64; 2],
    /// The same over the last bits: sum and weight.
    sum: [[f64; 2]; PACES.len()],
    weight: [[f64; 2]; PACES.len()],
    /// How well each way explained the last characters (`ln` likelihood), and the best one.
    fit: [f64; PACES.len()],
    best: usize,
}

impl Levels {
    /// Learns one bit: the amplitudes and the probability of mark.
    fn learn(&mut self, a: [f64; 2], mark: f64) {
        for (k, there) in [mark, 1.0 - mark].into_iter().enumerate() {
            let p = a[k] * a[k];
            self.noise_n = (self.noise_n + 1.0 - there).min(ATC_VAR_BITS);
            if self.noise_n > 0.0 {
                self.noise += (1.0 - there) / self.noise_n * (p - self.noise);
            }
            self.mean_n[k] = (self.mean_n[k] + there).min(ATC_VAR_BITS);
            if self.mean_n[k] > 0.0 {
                self.mean[k] += there / self.mean_n[k] * (p - self.mean[k]);
            }
            for (w, pace) in PACES.iter().enumerate() {
                let keep = (-1.0 / pace.bits).exp();
                self.sum[w][k] = keep * self.sum[w][k] + there * p;
                self.weight[w][k] = keep * self.weight[w][k] + there;
            }
        }
    }

    /// Mean power of tone `k` by the way `w`.
    fn power(&self, w: usize, k: usize) -> f64 {
        let prior = PACES[w].prior;
        (self.sum[w][k] + prior * self.mean[k]) / (self.weight[w][k] + prior)
    }

    /// `ln` likelihood that a tone of the mean power `power` is there against that it is not.
    fn present(&self, w: usize, power: f64, a: f64, noise: f64) -> f64 {
        let spread = PACES[w].spread;
        let l = (power - noise).max(0.02 * noise);
        let at = |f: f64| ln_i0(2.0 * a * (l * f).sqrt() / noise) - l * f / noise;
        let v = [at((-spread).exp()), at(1.0), at(spread.exp())];
        let top = v.iter().copied().fold(f64::MIN, f64::max);
        let sum: f64 = v
            .iter()
            .zip([0.25, 0.5, 0.25])
            .map(|(v, w)| w * (v - top).exp())
            .sum();
        top + sum.ln()
    }

    /// Mean power of an absent tone beside tones of the powers `p`: the noise and what leaks from the other tone.
    fn floor(&self, p: [f64; 2]) -> f64 {
        (self.noise + LEAK * (p[0] + p[1])).max(1e-30)
    }

    fn llr(&self, a: [f64; 2]) -> f64 {
        let w = self.best;
        let p = [self.power(w, 0), self.power(w, 1)];
        let n = self.floor(p);
        self.present(w, p[0], a[0], n) - self.present(w, p[1], a[1], n)
    }
}

/// Automatic threshold control: level statistics of both tones learned at bit centres.
#[derive(Clone, Debug)]
pub struct Atc {
    stats: [ToneStats; 2],
    var: f64,
    var_count: u64,
    alpha: f64,
    alpha_var: f64,
    levels: Levels,
}

impl Default for Atc {
    fn default() -> Self {
        Atc {
            stats: [ToneStats::default(); 2],
            var: 0.0,
            var_count: 0,
            alpha: 1.0 / ATC_BITS,
            alpha_var: 1.0 / ATC_VAR_BITS,
            levels: Levels::default(),
        }
    }
}

impl Atc {
    /// True when every class of both tones has at least [`ATC_MIN_COUNT`] learned bits.
    pub fn ready(&self) -> bool {
        self.stats
            .iter()
            .all(|s| s.count.iter().all(|&c| c >= ATC_MIN_COUNT))
    }

    /// Learns one bit centre: amplitudes `a` and the decided bit (`mark`).
    pub fn learn(&mut self, a: [f64; 2], mark: bool) {
        let r = self.stats[0].update(a[0], mark, self.alpha)
            + self.stats[1].update(a[1], !mark, self.alpha);
        self.var_count += 1;
        let step = self.alpha_var.max(1.0 / self.var_count as f64);
        self.var += step * (0.5 * r - self.var);
    }

    /// Learns the levels of [`Decision::Level`] from the seven bits of a character and returns their ratios with the levels around each bit: the
    /// start bit is space, the stop bit is mark, and a data bit counts as probable as it is.
    pub(crate) fn learn_char(&mut self, amp: &[[f64; 2]; 7]) -> [f64; 7] {
        let before = self.levels;
        let mut llr = amp.map(|a| {
            if self.ready() {
                self.levels.llr(a)
            } else {
                self.llr(a, Decision::Plain)
            }
        });
        for _ in 0..2 {
            let mark: [f64; 7] = std::array::from_fn(|i| match i {
                0 => 0.0,
                6 => 1.0,
                _ => 1.0 / (1.0 + (-llr[i]).exp()),
            });
            self.levels = before;
            for (a, m) in amp.iter().zip(mark) {
                self.levels.learn(*a, m);
            }
            if !self.ready() {
                return llr;
            }
            let mut ways = [[0.0; 7]; PACES.len()];
            for (w, pace) in PACES.iter().enumerate() {
                let mut fit = 0.0;
                for i in 0..7 {
                    // the level around bit `i`, from the bits before the character and the others of it
                    let power = [0, 1].map(|k| {
                        let old = (-(i as f64 + 1.0) / pace.bits).exp();
                        let mut sum = old * before.sum[w][k] + pace.prior * self.levels.mean[k];
                        let mut n = old * before.weight[w][k] + pace.prior;
                        for (j, a) in amp.iter().enumerate().filter(|(j, _)| *j != i) {
                            let p = if k == 0 { mark[j] } else { 1.0 - mark[j] };
                            let p = p * (-(i.abs_diff(j) as f64) / pace.bits).exp();
                            sum += p * a[k] * a[k];
                            n += p;
                        }
                        sum / n
                    });
                    let noise = self.levels.floor(power);
                    let there = [0, 1].map(|k| self.levels.present(w, power[k], amp[i][k], noise));
                    fit -= 2.0 * noise.ln() + (amp[i][0].powi(2) + amp[i][1].powi(2)) / noise;
                    ways[w][i] = there[0] - there[1];
                    fit += match i {
                        0 => there[1],
                        6 => there[0],
                        _ => {
                            let top = there[0].max(there[1]);
                            top + (0.5 * (1.0 + (-(there[0] - there[1]).abs()).exp())).ln()
                        }
                    };
                }
                self.levels.fit[w] = FIT_KEEP * before.fit[w] + fit;
            }
            let fit = self.levels.fit;
            let best = (0..PACES.len()).fold(0, |b, w| if fit[w] > fit[b] { w } else { b });
            self.levels.best = best;
            llr = ways[best].map(|l| l * PACES[best].trust);
        }
        llr
    }

    /// Log-likelihood ratio of mark for amplitudes `a`. Before [`Atc::ready`], a scale-free fallback:
    /// `4 · (a_m − a_s) / (a_m + a_s)`.
    pub fn llr(&self, a: [f64; 2], decision: Decision) -> f64 {
        if !self.ready() {
            let s = a[0] + a[1];
            return if s > 0.0 {
                4.0 * (a[0] - a[1]) / s
            } else {
                0.0
            };
        }
        let var = self.var.max(1e-30);
        let [m, s] = self.stats;
        match decision {
            Decision::Atc => {
                (m.gap() * (a[0] - m.threshold()) - s.gap() * (a[1] - s.threshold())) / var
            }
            Decision::Plain | Decision::Level => 0.5 * (m.gap() + s.gap()) * (a[0] - a[1]) / var,
        }
    }
}

/// The demodulator of one channel.
pub struct Demod {
    front: FrontImpl,
    buf: Vec<Cplx>,
    fs_bb: f64,
    /// Rotation steps per baseband sample for mark and space (radians).
    w: [f64; 2],
    phase: [f64; 2],
    len: usize,
    ring: Vec<[(f64, f64); 2]>,
    ring_ref: Vec<(f64, f64)>,
    pos: usize,
    atc: Atc,
    decision: Decision,
    n: u64,
}

impl Demod {
    /// A demodulator for `cfg` with the given front end and decision rule.
    pub fn new(cfg: &RttyConfig, front: Front, decision: Decision) -> Result<Self, RttyError> {
        cfg.validate()?;
        if front == Front::Spec7 && cfg.shift_hz > NARROW_SHIFT_MAX_HZ {
            return Err(RttyError::Config(format!(
                "shift {} Hz needs the wide front end",
                cfg.shift_hz
            )));
        }
        let (fi, fs_bb) = match front {
            Front::Spec7 => (
                FrontImpl::Spec7(Box::new(Channelizer::new(cfg.center_hz))),
                500.0,
            ),
            Front::Wide => {
                let (cutoff, decim) = wide_params(cfg.shift_hz);
                (
                    FrontImpl::Wide(Box::new(WideFront::new(cfg.center_hz, cutoff, decim))),
                    FS / decim as f64,
                )
            }
        };
        let mark = cfg.mark_bb_hz();
        let len = (fs_bb / cfg.baud).round().max(2.0) as usize;
        Ok(Demod {
            front: fi,
            buf: Vec::new(),
            fs_bb,
            w: [-2.0 * PI * mark / fs_bb, 2.0 * PI * mark / fs_bb],
            phase: [0.0, 0.0],
            len,
            ring: vec![[(0.0, 0.0); 2]; len],
            ring_ref: vec![(0.0, 0.0); len],
            pos: 0,
            atc: Atc::default(),
            decision,
            n: 0,
        })
    }

    /// Baseband sample rate, Hz.
    pub fn fs_bb(&self) -> f64 {
        self.fs_bb
    }

    /// Length of the matched filter in baseband samples.
    pub fn filter_len(&self) -> usize {
        self.len
    }

    /// Delay from an audio event to the middle of its effect on the output, seconds: front end plus half
    /// the matched filter.
    pub fn delay_s(&self) -> f64 {
        FRONT_DELAY_S + (self.len as f64 - 1.0) / 2.0 / self.fs_bb
    }

    /// The level statistics.
    pub fn atc(&self) -> &Atc {
        &self.atc
    }

    /// Consumes audio; for every baseband sample calls `f` with the sample and the level statistics,
    /// which `f` may update (learning at bit centres). Samples after an update use it, so the output
    /// does not depend on how the audio is cut into chunks.
    pub fn process_with(&mut self, audio: &[f32], mut f: impl FnMut(&DemodSample, &mut Atc)) {
        self.buf.clear();
        match &mut self.front {
            FrontImpl::Spec7(c) => c.process(audio, &mut self.buf),
            FrontImpl::Wide(w) => w.process(audio, &mut self.buf),
        }
        for i in 0..self.buf.len() {
            let (br, bi) = (f64::from(self.buf[i].0), f64::from(self.buf[i].1));
            let mut rot = [(0.0, 0.0); 2];
            for (k, r) in rot.iter_mut().enumerate() {
                let (s, c) = self.phase[k].sin_cos();
                *r = (br * c - bi * s, br * s + bi * c);
                self.phase[k] = (self.phase[k] + self.w[k]).rem_euclid(2.0 * PI);
            }
            self.ring[self.pos] = rot;
            self.ring_ref[self.pos] = (br, bi);
            self.pos = (self.pos + 1) % self.len;
            let (rr, ri) = self
                .ring_ref
                .iter()
                .fold((0.0, 0.0), |acc, v| (acc.0 + v.0, acc.1 + v.1));
            let a_ref = (rr * rr + ri * ri).sqrt() / self.len as f64;
            let mut a = [0.0f64; 2];
            for (k, ak) in a.iter_mut().enumerate() {
                let (mut sr, mut si) = (0.0, 0.0);
                for v in &self.ring {
                    sr += v[k].0;
                    si += v[k].1;
                }
                *ak = (sr * sr + si * si).sqrt() / self.len as f64;
            }
            let sample = DemodSample {
                t_s: self.n as f64 / self.fs_bb,
                a: [a[0] as f32, a[1] as f32],
                a_ref: a_ref as f32,
                llr: self.atc.llr(a, self.decision) as f32,
            };
            f(&sample, &mut self.atc);
            self.n += 1;
        }
    }

    /// Like [`Demod::process_with`] without learning: appends the samples to `out`.
    pub fn process(&mut self, audio: &[f32], out: &mut Vec<DemodSample>) {
        self.process_with(audio, |s, _| out.push(*s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::ita2::code_bits;
    use cw_sim::rtty::{render, RttyLabels, RttyScenario, RTTY_BAUD};

    /// Expected bit (mark?) and the time of each bit centre (audio time) for the text characters.
    fn bit_centres(l: &RttyLabels) -> Vec<(f64, bool)> {
        let tb = 1.0 / RTTY_BAUD;
        let mut out = Vec::new();
        for c in l.chars.iter().filter(|c| !c.idle) {
            out.push((c.t_start + 0.5 * tb, false));
            for (i, b) in code_bits(c.code).into_iter().enumerate() {
                out.push((c.t_start + (1.5 + i as f64) * tb, b));
            }
            out.push((c.t_start + 6.75 * tb, true));
        }
        out
    }

    /// Runs the demodulator with oracle timing: at each label bit centre the interpolated sample is
    /// decided (sign of the LLR) and learned. Returns the number of wrong decisions and of bits.
    fn oracle(audio: &[f32], l: &RttyLabels, front: Front, decision: Decision) -> (usize, usize) {
        let cfg = RttyConfig::default();
        let mut dm = Demod::new(&cfg, front, decision).unwrap();
        let delay = dm.delay_s();
        let centres = bit_centres(l);
        let mut k = 0;
        let mut prev: Option<DemodSample> = None;
        let mut errs = 0;
        for chunk in audio.chunks(333) {
            dm.process_with(chunk, |s, atc| {
                while k < centres.len() && s.t_s >= centres[k].0 + delay {
                    let (t, b) = centres[k];
                    let p = prev.unwrap_or(*s);
                    let span = s.t_s - p.t_s;
                    let f = if span > 0.0 {
                        ((t + delay - p.t_s) / span) as f32
                    } else {
                        1.0
                    };
                    let a = [
                        f64::from(p.a[0] + (s.a[0] - p.a[0]) * f),
                        f64::from(p.a[1] + (s.a[1] - p.a[1]) * f),
                    ];
                    let mark = atc.llr(a, decision) > 0.0;
                    if mark != b {
                        errs += 1;
                    }
                    atc.learn(a, mark);
                    k += 1;
                }
                prev = Some(*s);
            });
        }
        (errs, centres.len())
    }

    const TEXT: &str = "CQ TEST SP9ABC SP9ABC 599 15 TU RYRYRY THE QUICK BROWN FOX 0123456789";

    #[test]
    fn clean_signal_bits_at_centres() {
        let (audio, l) = render(&RttyScenario::clean(TEXT, 1)).unwrap();
        for front in [Front::Spec7, Front::Wide] {
            for decision in [Decision::Atc, Decision::Plain] {
                assert_eq!(
                    oracle(&audio, &l, front, decision).0,
                    0,
                    "{front:?} {decision:?}"
                );
            }
        }
    }

    #[test]
    fn reverse_flips_the_decision() {
        let mut sc = RttyScenario::clean(TEXT, 2);
        sc.tx.reverse = true;
        let (audio, l) = render(&sc).unwrap();
        // decoding a reversed signal with the normal configuration inverts every bit
        let (errs, n) = oracle(&audio, &l, Front::Spec7, Decision::Plain);
        assert_eq!(errs, n);
        let cfg = RttyConfig {
            reverse: true,
            ..RttyConfig::default()
        };
        let mut dm = Demod::new(&cfg, Front::Spec7, Decision::Plain).unwrap();
        let mut ds = Vec::new();
        dm.process(&audio, &mut ds);
        let delay = dm.delay_s();
        let wrong = bit_centres(&l)
            .iter()
            .filter(|(t, b)| {
                let i = ((t + delay) * dm.fs_bb()).round() as usize;
                (ds[i].llr > 0.0) != *b
            })
            .count();
        assert_eq!(wrong, 0);
    }

    /// Mark tone only (space tone missing, as in a deep selective fade): ATC still decodes; the plain
    /// rule cannot (a missing mark looks like the missing space).
    #[test]
    fn atc_decodes_from_one_tone() {
        let sc = RttyScenario::clean(TEXT, 3);
        let (audio, l) = render(&sc).unwrap();
        let tb = 1.0 / RTTY_BAUD;
        let mut mark = vec![true; audio.len()];
        for c in l.chars.iter() {
            let mut bits = vec![false];
            bits.extend(code_bits(c.code));
            for (i, &b) in bits.iter().enumerate() {
                let a = ((c.t_start + i as f64 * tb) * FS) as usize;
                let e = (((c.t_start + (i + 1) as f64 * tb) * FS) as usize).min(audio.len());
                for m in &mut mark[a.min(e)..e] {
                    *m = b;
                }
            }
        }
        let mut rng = cw_core::rng::Rng::from_seed(9);
        let sigma = cw_sim::noise::awgn_sigma(sc.tx.amplitude, 5.0);
        let ook: Vec<f32> = audio
            .iter()
            .zip(&mark)
            .map(|(&x, &m)| if m { x } else { 0.0 } + (sigma * rng.normal()) as f32)
            .collect();
        let (atc, n) = oracle(&ook, &l, Front::Spec7, Decision::Atc);
        let (plain, _) = oracle(&ook, &l, Front::Spec7, Decision::Plain);
        assert!(atc * 100 <= n, "ATC {atc} of {n}");
        assert!(plain * 5 >= n, "plain {plain} of {n}");
    }

    #[test]
    fn invalid_config_is_rejected() {
        let cfg = RttyConfig {
            shift_hz: 1000.0,
            ..RttyConfig::default()
        };
        assert!(Demod::new(&cfg, Front::Wide, Decision::Atc).is_err());
        // a wide shift does not fit the channel of SPEC §7
        let cfg = RttyConfig {
            shift_hz: 850.0,
            ..RttyConfig::default()
        };
        assert!(Demod::new(&cfg, Front::Spec7, Decision::Atc).is_err());
        assert!(Demod::new(&cfg, Front::for_shift(850.0), Decision::Atc).is_ok());
    }

    #[test]
    fn the_front_end_follows_the_shift() {
        assert_eq!(Front::for_shift(170.0), Front::Spec7);
        assert_eq!(Front::for_shift(240.0), Front::Spec7);
        assert_eq!(Front::for_shift(425.0), Front::Wide);
        // the cut-off is compared with a tolerance, the decimation exactly
        for (shift, cutoff, decim) in [(170.0, 200.0, 8), (425.0, 312.5, 8), (850.0, 525.0, 4)] {
            let (c, d) = wide_params(shift);
            assert!(
                (c - cutoff).abs() < 1e-9 && d == decim,
                "{shift} Hz: {c} {d}"
            );
        }
        let at = |sh: f64| RttyConfig {
            shift_hz: sh,
            ..RttyConfig::default()
        };
        let d = |sh: f64| Demod::new(&at(sh), Front::for_shift(sh), Decision::Plain).unwrap();
        assert!((d(170.0).fs_bb() - 500.0).abs() < 1e-9);
        assert!((d(425.0).fs_bb() - 1000.0).abs() < 1e-9);
        assert!((d(850.0).fs_bb() - 2000.0).abs() < 1e-9);
        assert_eq!(d(850.0).filter_len(), 44);
    }

    /// Wide shifts decode a clean signal at the label bit centres (K3).
    #[test]
    fn clean_signal_bits_at_wide_shifts() {
        for shift in [425.0, 850.0] {
            let mut sc = RttyScenario::clean(TEXT, 5);
            sc.tx.shift_hz = shift;
            let (audio, l) = render(&sc).unwrap();
            let cfg = RttyConfig {
                shift_hz: shift,
                ..RttyConfig::default()
            };
            let mut dm = Demod::new(&cfg, Front::for_shift(shift), Decision::Plain).unwrap();
            let mut ds = Vec::new();
            dm.process(&audio, &mut ds);
            let delay = dm.delay_s();
            let wrong = bit_centres(&l)
                .iter()
                .filter(|(t, b)| {
                    let i = ((t + delay) * dm.fs_bb()).round() as usize;
                    (ds[i].llr > 0.0) != *b
                })
                .count();
            // the first bits are decided before the level statistics are ready
            assert!(wrong <= 3, "shift {shift}: {wrong} wrong bits");
        }
    }

    #[test]
    fn chunking_does_not_change_output() {
        let (audio, _) = render(&RttyScenario::clean("RYRY", 4)).unwrap();
        let mut a = Demod::new(&RttyConfig::default(), Front::Spec7, Decision::Atc).unwrap();
        let mut b = Demod::new(&RttyConfig::default(), Front::Spec7, Decision::Atc).unwrap();
        let (mut oa, mut ob) = (Vec::new(), Vec::new());
        a.process(&audio, &mut oa);
        for c in audio.chunks(7) {
            b.process(c, &mut ob);
        }
        assert_eq!(oa, ob);
        assert_eq!(a.filter_len(), 11);
        assert!(!a.atc().ready());
    }

    #[test]
    fn atc_llr_matches_gaussian_two_class() {
        let mut atc = Atc::default();
        assert!((atc.llr([1.0, 0.0], Decision::Atc) - 4.0).abs() < 1e-9);
        for i in 0..200 {
            let e = if i % 2 == 0 { 0.01 } else { -0.01 };
            atc.learn([1.0 + e, 0.1 - e], true);
            atc.learn([0.1 + e, 1.0 - e], false);
        }
        assert!(atc.ready());
        // equal tones: thresholds 0.55, gaps 0.9; at a = (1, 0.1) the two rules agree
        let a = atc.llr([1.0, 0.1], Decision::Atc);
        let p = atc.llr([1.0, 0.1], Decision::Plain);
        assert!((a - p).abs() < 0.02 * p.abs() && a > 0.0, "{a} {p}");
        assert!(atc.llr([0.1, 1.0], Decision::Atc) < 0.0);
    }

    /// Bit error rate at ideal (label) bit centres on validation clips, both front ends and both
    /// decision rules (T36.5 measurement):
    /// `cargo test --release -p cw-rtty oracle_ber_table -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn oracle_ber_table() {
        const VAL: u64 = 0x56_414C;
        let snrs = [-12.0, -10.0, -8.0, -7.0, -6.0, -5.0];
        println!("snr_db theory spec7_atc spec7_plain wide_atc wide_plain bits");
        for &snr in &snrs {
            let mut errs = [0usize; 4];
            let mut bits = 0usize;
            for clip in 0..120u64 {
                let mut rng = cw_core::rng::Rng::from_seed(cw_core::rng::mix(VAL ^ clip));
                let text: String = (0..60)
                    .map(|i| {
                        if i % 7 == 6 {
                            ' '
                        } else {
                            char::from(*rng.pick(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"))
                        }
                    })
                    .collect();
                let mut sc = RttyScenario::clean(&text, cw_core::rng::mix(VAL ^ clip ^ 0xABCD));
                sc.snr_db = Some(snr);
                let (audio, l) = render(&sc).unwrap();
                for (k, (front, dec)) in [
                    (Front::Spec7, Decision::Atc),
                    (Front::Spec7, Decision::Plain),
                    (Front::Wide, Decision::Atc),
                    (Front::Wide, Decision::Plain),
                ]
                .into_iter()
                .enumerate()
                {
                    let (e, n) = oracle(&audio, &l, front, dec);
                    errs[k] += e;
                    if k == 0 {
                        bits += n;
                    }
                }
            }
            let ebn0 = 10f64.powf((snr + 10.0 * (2500.0 / 45.45f64).log10()) / 10.0);
            let th = 0.5 * (-ebn0 / 2.0).exp();
            let r: Vec<String> = errs
                .iter()
                .map(|&e| format!("{:.2e}", e as f64 / bits as f64))
                .collect();
            println!("{snr} {th:.2e} {} {bits}", r.join(" "));
        }
    }

    /// Amplitudes of a character with the data bits `code` at the levels `on`, with an absent tone at 0.1.
    fn char_amps(code: u8, on: [f64; 2]) -> [[f64; 2]; 7] {
        std::array::from_fn(|i| {
            let mark = match i {
                0 => false,
                6 => true,
                _ => (code >> (i - 1)) & 1 == 1,
            };
            if mark {
                [on[0], 0.1]
            } else {
                [0.1, on[1]]
            }
        })
    }

    #[test]
    fn ln_i0_matches_known_values() {
        // I0(1) = 1.2660658778, I0(10) = 2815.716628
        assert!((ln_i0(1.0) - 1.266_065_877_8f64.ln()).abs() < 1e-5);
        assert!((ln_i0(10.0) - 2_815.716_628f64.ln()).abs() < 1e-5);
        assert!(ln_i0(0.0).abs() < 1e-9);
    }

    #[test]
    fn level_reads_a_faded_tone_by_the_absence_of_the_other() {
        let mut atc = Atc::default();
        let code = 0b01101u8;
        for _ in 0..12 {
            let amp = char_amps(code, [1.0, 1.0]);
            for a in amp {
                atc.learn(a, a[0] > a[1]);
            }
            atc.learn_char(&amp);
        }
        // mark fades below the leak of the other tone in one data bit; space stays strong elsewhere
        let mut amp = char_amps(code, [0.25, 1.0]);
        amp[1] = [0.15, 0.17];
        let plain = atc.llr(amp[1], Decision::Plain);
        let level = atc.learn_char(&amp);
        assert!(plain < 0.0, "plain reads space: {plain}");
        assert!(level[1] > 0.0, "level reads mark: {}", level[1]);
        for i in 0..5 {
            assert_eq!(level[i + 1] > 0.0, (code >> i) & 1 == 1, "bit {i}");
        }
        assert!(level.iter().all(|l| l.is_finite()));
    }
}
