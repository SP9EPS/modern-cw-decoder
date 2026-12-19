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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// ATC: each tone contributes its own Gaussian log-likelihood ratio (own threshold and weight), so
    /// a faded tone gets a small weight (SPEC §17.9).
    Atc,
    /// Both tones with the mean weight and no thresholds: `w̄ · (a_mark − a_space)` (optimal in AWGN).
    Plain,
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

/// Automatic threshold control: level statistics of both tones learned at bit centres.
#[derive(Clone, Debug)]
pub struct Atc {
    stats: [ToneStats; 2],
    var: f64,
    var_count: u64,
    alpha: f64,
    alpha_var: f64,
}

impl Default for Atc {
    fn default() -> Self {
        Atc {
            stats: [ToneStats::default(); 2],
            var: 0.0,
            var_count: 0,
            alpha: 1.0 / ATC_BITS,
            alpha_var: 1.0 / ATC_VAR_BITS,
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
            Decision::Plain => 0.5 * (m.gap() + s.gap()) * (a[0] - a[1]) / var,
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
}
