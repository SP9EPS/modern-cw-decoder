//! Conversion of one signal of an IQ stream to the audio the decoder was trained on (SPEC §7a):
//! mix to zero, decimate to 4 kHz, channel filter, interpolate to 8 kHz, move to a fixed pitch.
//! What comes out is what a receiver with a CW filter would deliver.

use crate::error::IqError;
use std::f64::consts::PI;

/// Total delay of the three filters at 8 kHz, samples (1.25 + 20 + 2 ms).
pub const DDC_DELAY: usize = 186;
/// The mixing phasor is recomputed exactly every this many input frames.
const ROT_BLOCK: u64 = 1024;
/// Blocks of the mixing phasor computed together (see [`Ddc::fill_rot`]).
const ROT_LANES: usize = 4;
/// Input frames one table of the mixing phasor covers.
const ROT_SPAN: u64 = ROT_BLOCK * ROT_LANES as u64;
/// Zeros of 4 kHz samples that [`Ddc::finish`] feeds to flush the filters.
const FLUSH_U: usize = DDC_DELAY / 2;

/// Input frames mixed and filtered at a time; with the taps of the first filter it sets the size
/// of the buffer of mixed samples a converter keeps.
const MIX_CHUNK: usize = 512;
/// The output oscillator is read from a table when its period is at most this many samples.
const OSC_TABLE_MAX: u64 = 400;
/// Audio samples up to which `pitch · index` is an exact `f64` (the pitch is below 4096 Hz).
const OSC_EXACT: u64 = 1 << 40;

/// Dot products of a symmetric filter with a window of complex samples (`[re, im]`, oldest first), the real and the imaginary
/// part each summed on its own. `half` holds the first `len / 2` taps, each written twice (`[h, h]`, one vector for the two
/// parts of a sample), `mid` the middle tap when the length is odd; the taps
/// `h[k]` and `h[len-1-k]` are equal, so the two samples they multiply are added first. Four independent accumulators per part
/// (accumulator `l` takes the taps `4m + l`) keep the floating-point additions from waiting on each other. A sample is one
/// 16-byte element, so the compiler handles its two parts as one vector and the tail of the window is read backwards without
/// shuffling; each sum is still added in the same order.
#[inline]
fn fold_dot2(half: &[[f64; 2]], mid: Option<f64>, w: &[[f64; 2]]) -> (f64, f64) {
    let l = w.len();
    let n = half.len();
    let (head, tail) = (&w[..n], &w[l - n..]);
    let mut acc = [[0.0f64; 2]; 4];
    let (h4, h_rem) = half.as_chunks::<4>();
    let (a4, a_rem) = head.as_chunks::<4>();
    let (b_rem, b4) = tail.as_rchunks::<4>();
    for ((hc, a), b) in h4.iter().zip(a4).zip(b4.iter().rev()) {
        for l in 0..4 {
            let (x, y) = (a[l], b[3 - l]);
            acc[l][0] += hc[l][0] * (x[0] + y[0]);
            acc[l][1] += hc[l][1] * (x[1] + y[1]);
        }
    }
    let mut acc_r = (acc[0][0] + acc[1][0]) + (acc[2][0] + acc[3][0]);
    let mut acc_i = (acc[0][1] + acc[1][1]) + (acc[2][1] + acc[3][1]);
    let r = h_rem.len();
    for k in 0..r {
        acc_r += h_rem[k][0] * (a_rem[k][0] + b_rem[r - 1 - k][0]);
        acc_i += h_rem[k][1] * (a_rem[k][1] + b_rem[r - 1 - k][1]);
    }
    if let Some(m) = mid {
        acc_r += m * w[n][0];
        acc_i += m * w[n][1];
    }
    (acc_r, acc_i)
}

/// A symmetric real FIR over complex samples with a zero initial state. The window is kept twice
/// so that the latest `len` samples are always one contiguous slice.
struct ComplexFir {
    len: usize,
    half: Vec<[f64; 2]>,
    mid: Option<f64>,
    buf: Vec<[f64; 2]>,
    pos: usize,
}

impl ComplexFir {
    fn new(h: Vec<f64>) -> Self {
        let l = h.len();
        ComplexFir {
            len: l,
            half: h[..l / 2].iter().map(|&v| [v, v]).collect(),
            mid: (l % 2 == 1).then(|| h[l / 2]),
            buf: vec![[0.0; 2]; 2 * l],
            pos: 0,
        }
    }

    fn push(&mut self, re: f64, im: f64) {
        let l = self.len;
        self.buf[self.pos] = [re, im];
        self.buf[self.pos + l] = [re, im];
        self.pos += 1;
        if self.pos == l {
            self.pos = 0;
        }
    }

    /// Output for the samples pushed so far: `sum_j h[j] x[n - j]` (the filter is symmetric).
    fn output(&self) -> (f64, f64) {
        let l = self.len;
        // After `push`, `pos` is the oldest sample; the window is pos..pos+l, oldest first.
        fold_dot2(&self.half, self.mid, &self.buf[self.pos..self.pos + l])
    }
}

/// `(sin, cos)` of the output oscillator for one period, when the pitch is a whole number of Hz
/// and the period is at most [`OSC_TABLE_MAX`] samples; empty otherwise. For such a pitch `p`
/// the phase of sample `i`, `2π · ((p · i) mod 8000) / 8000`, depends only on `i` modulo
/// `8000 / gcd(p, 8000)`, and `p · i` is an exact `f64` below [`OSC_EXACT`], so an entry has the
/// very bits the direct computation gives.
fn osc_table(pitch: f64) -> Vec<(f64, f64)> {
    if pitch.fract() != 0.0 || !(1.0..4096.0).contains(&pitch) {
        return Vec::new();
    }
    let (mut a, mut b) = (pitch as u64, 8000u64);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let period = 8000 / a;
    if period > OSC_TABLE_MAX {
        return Vec::new();
    }
    (0..period).map(|i| osc_at(pitch, i)).collect()
}

/// `(sin, cos)` of the output oscillator at audio sample `i`.
fn osc_at(pitch: f64, i: u64) -> (f64, f64) {
    let ph = 2.0 * PI * ((pitch * i as f64) % 8000.0) / 8000.0;
    ph.sin_cos()
}

/// Windowed sinc `h[j] = 2fc/fs · sinc(2fc/fs · (j − (L−1)/2)) · Blackman(j)`, scaled to sum `total`.
pub fn sinc_fir(fs_f: f64, fc: f64, len: usize, total: f64) -> Vec<f64> {
    let x = 2.0 * fc / fs_f;
    let mid = (len as f64 - 1.0) / 2.0;
    let mut h: Vec<f64> = (0..len)
        .map(|j| {
            let u = x * (j as f64 - mid);
            let sinc = if u == 0.0 {
                1.0
            } else {
                (PI * u).sin() / (PI * u)
            };
            let jf = j as f64;
            let l1 = len as f64 - 1.0;
            let blackman =
                0.42 - 0.5 * (2.0 * PI * jf / l1).cos() + 0.08 * (4.0 * PI * jf / l1).cos();
            x * sinc * blackman
        })
        .collect();
    let s: f64 = h.iter().sum();
    for v in &mut h {
        *v *= total / s;
    }
    h
}

/// Streaming converter of one signal, SPEC §7a. The output does not depend on how the input is
/// split into blocks.
pub struct Ddc {
    d1: usize,
    f_bb: f64,
    pitch: f64,
    gain: f64,
    fs: f64,
    /// `exp(-jφ)` (`[re, im]`) of the input frames `rot_base .. rot_base + ROT_SPAN`: rotated frame by frame, reset exactly
    /// every `ROT_BLOCK` frames. `rot_base` is a multiple of `ROT_SPAN`, or `u64::MAX` before the first table.
    rot: Vec<[f64; 2]>,
    rot_base: u64,
    /// `exp(-j·2π·f_bb/fs)`.
    step_re: f64,
    step_im: f64,
    n_in: u64,
    /// `n_in` modulo `d1`.
    phase: usize,
    // first filter: its taps, and the latest `f1_len - 1` mixed samples followed by room for
    // `MIX_CHUNK` new ones
    f1_len: usize,
    f1_half: Vec<[f64; 2]>,
    f1_mid: Option<f64>,
    y: Vec<[f64; 2]>,
    f2: ComplexFir,
    // zero-stuffed 8 kHz stage
    f3: ComplexFir,
    w_index: u64,
    audio_index: u64,
    /// One period of the output oscillator ([`osc_table`]) and the place of the next sample in it.
    osc: Vec<(f64, f64)>,
    osc_pos: usize,
}

/// Checks the sample rate of a recording for the conversion to audio ([`Ddc`]) and so for decoding: a multiple of 4000 Hz
/// from 16000 to 384000 Hz (for example 48000, 96000, 192000). The message is meant for the user; call it right after
/// opening a file, before a long scan (T43.1c). Rates such as 44100, 88200, 176400 or above 384000 Hz are refused.
pub fn check_decoding_rate(fs: u32) -> Result<(), IqError> {
    if !fs.is_multiple_of(4000) || !(16_000..=384_000).contains(&fs) {
        return Err(IqError::Unsupported(format!(
            "sample rate {fs} Hz cannot be decoded: the rate must be a multiple of 4000 Hz from 16000 to 384000 Hz \
             (for example 48000, 96000 or 192000)"
        )));
    }
    Ok(())
}

impl Ddc {
    /// Creates a converter for a stream of `fs` frames per second, the signal at baseband
    /// frequency `f_bb` Hz (negative below the centre), output pitch `pitch_hz`, filter width
    /// `width_hz` and linear `gain`. Conditions: `fs` a multiple of 4000 in 16000..=384000,
    /// `200 <= width <= 1000`, `pitch >= width/2 + 150` and `pitch + width/2 <= 3700`.
    pub fn new(
        fs: u32,
        f_bb: f64,
        pitch_hz: f64,
        width_hz: f64,
        gain: f64,
    ) -> Result<Self, IqError> {
        check_decoding_rate(fs)?;
        if !(200.0..=1000.0).contains(&width_hz) {
            return Err(IqError::Invalid(format!(
                "filter width {width_hz} Hz outside 200..=1000"
            )));
        }
        if !(pitch_hz >= width_hz / 2.0 + 150.0 && pitch_hz + width_hz / 2.0 <= 3700.0) {
            return Err(IqError::Invalid(format!(
                "pitch {pitch_hz} Hz does not fit a filter of width {width_hz} Hz"
            )));
        }
        if !f_bb.is_finite() || !gain.is_finite() {
            return Err(IqError::Invalid("frequency and gain must be finite".into()));
        }
        let d1 = (fs / 4000) as usize;
        let fsf = f64::from(fs);
        let h1 = sinc_fir(fsf, 2000.0, 10 * d1 + 1, 1.0);
        let l1 = h1.len();
        Ok(Ddc {
            d1,
            f_bb,
            pitch: pitch_hz,
            gain,
            fs: fsf,
            rot: vec![[0.0; 2]; ROT_SPAN as usize],
            rot_base: u64::MAX,
            step_re: (2.0 * PI * f_bb / fsf).cos(),
            step_im: -(2.0 * PI * f_bb / fsf).sin(),
            n_in: 0,
            phase: 0,
            f1_len: l1,
            f1_half: h1[..l1 / 2].iter().map(|&v| [v, v]).collect(),
            f1_mid: (l1 % 2 == 1).then(|| h1[l1 / 2]),
            y: vec![[0.0; 2]; l1 - 1 + MIX_CHUNK],
            f2: ComplexFir::new(sinc_fir(4000.0, width_hz / 2.0 + 100.0, 161, 1.0)),
            f3: ComplexFir::new(sinc_fir(8000.0, 2000.0, 33, 2.0)),
            w_index: 0,
            audio_index: 0,
            osc: osc_table(pitch_hz),
            osc_pos: 0,
        })
    }

    /// The baseband frequency this converter was made for, Hz.
    pub fn f_bb(&self) -> f64 {
        self.f_bb
    }

    /// Feeds one 8 kHz sample `v` (complex, after the channel filter) through the interpolation
    /// filter and appends the audio it completes.
    fn stage3(&mut self, v: (f64, f64), out: &mut Vec<f32>) {
        for k in 0..2 {
            let (re, im) = if k == 0 { v } else { (0.0, 0.0) };
            self.f3.push(re, im);
            let (sr, si) = self.f3.output();
            let idx = self.w_index;
            self.w_index += 1;
            if idx >= DDC_DELAY as u64 {
                let i = self.audio_index;
                self.audio_index += 1;
                let (s, c) = if !self.osc.is_empty() && i < OSC_EXACT {
                    let sc = self.osc[self.osc_pos];
                    self.osc_pos += 1;
                    if self.osc_pos == self.osc.len() {
                        self.osc_pos = 0;
                    }
                    sc
                } else {
                    osc_at(self.pitch, i)
                };
                out.push((self.gain * (sr * c - si * s)) as f32);
            }
        }
    }

    /// Runs the `m` mixed samples waiting at the end of `y` through the filters and
    /// appends the audio they complete. The first filter has zero initial state and gives an
    /// output for every input frame whose index is a multiple of `d1`.
    fn filter_mixed(&mut self, m: usize, out: &mut Vec<f32>) {
        let l = self.f1_len;
        // sample `k` of the chunk is at `l - 1 + k`; its window (oldest first) starts at `k`
        let mut k = if self.phase == 0 {
            0
        } else {
            self.d1 - self.phase
        };
        while k < m {
            let u = fold_dot2(&self.f1_half, self.f1_mid, &self.y[k..k + l]);
            self.f2.push(u.0, u.1);
            let v = self.f2.output();
            self.stage3(v, out);
            k += self.d1;
        }
        self.phase = (self.phase + m) % self.d1;
        self.n_in += m as u64;
        self.y.copy_within(m..m + l - 1, 0);
    }

    /// Fills the table of the mixing phasor for the frames `base .. base + ROT_SPAN` (`base` a multiple of `ROT_SPAN`).
    /// Each block of `ROT_BLOCK` frames starts from `exp(-jφ[n])` with `φ[n] = 2π·f_bb·n/fs`, computed exactly at its
    /// absolute position, and is then rotated frame by frame, so a value depends only on the number of its frame and the
    /// result does not depend on how the input is split into blocks. The rotation of a block is a chain in which every
    /// value waits for the one before; the blocks do not depend on each other, so `ROT_LANES` of them are rotated side by
    /// side in one loop (each with exactly the operations it would have alone).
    fn fill_rot(&mut self, base: u64) {
        let mut re = [0.0f64; ROT_LANES];
        let mut im = [0.0f64; ROT_LANES];
        for (b, (re, im)) in re.iter_mut().zip(im.iter_mut()).enumerate() {
            let n = base + b as u64 * ROT_BLOCK;
            let ph = 2.0 * PI * (self.f_bb * n as f64).rem_euclid(self.fs) / self.fs;
            let (s, c) = ph.sin_cos();
            *re = c;
            *im = -s;
        }
        let (step_re, step_im) = (self.step_re, self.step_im);
        let block = ROT_BLOCK as usize;
        let (r0, rest) = self.rot.split_at_mut(block);
        let (r1, rest) = rest.split_at_mut(block);
        let (r2, r3) = rest.split_at_mut(block);
        for (((a, b), c), d) in r0.iter_mut().zip(r1).zip(r2).zip(r3) {
            *a = [re[0], im[0]];
            *b = [re[1], im[1]];
            *c = [re[2], im[2]];
            *d = [re[3], im[3]];
            for k in 0..ROT_LANES {
                let (wr, wi) = (re[k], im[k]);
                re[k] = wr * step_re - wi * step_im;
                im[k] = wr * step_im + wi * step_re;
            }
        }
        self.rot_base = base;
    }

    /// Converts a block of `(I, Q)` frames; appends the audio samples that became complete.
    pub fn process(&mut self, x: &[(f32, f32)], out: &mut Vec<f32>) {
        let base = self.f1_len - 1;
        let mut x = x;
        while !x.is_empty() {
            let off = (self.n_in % ROT_SPAN) as usize;
            if self.rot_base != self.n_in - off as u64 {
                self.fill_rot(self.n_in - off as u64);
            }
            let m = x.len().min(MIX_CHUNK).min(ROT_SPAN as usize - off);
            let (part, rest) = x.split_at(m);
            x = rest;
            for ((&(i, q), y), w) in part
                .iter()
                .zip(&mut self.y[base..base + m])
                .zip(&self.rot[off..off + m])
            {
                let (xi, xq) = (f64::from(i), f64::from(q));
                // x · exp(−jφ) = (i + jq)(wr + j wi)
                *y = [xi * w[0] - xq * w[1], xi * w[1] + xq * w[0]];
            }
            self.filter_mixed(m, out);
        }
    }

    /// Flushes the filters with zeros so that the audio covers all of the input; appends the
    /// last [`DDC_DELAY`] samples. The converter must not be used afterwards.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.n_in == 0 {
            return;
        }
        let d1 = self.d1 as u64;
        let count = (self.n_in - 1) / d1 + 1;
        let n_last = d1 * (count - 1);
        let total = n_last + FLUSH_U as u64 * d1 + 1;
        let base = self.f1_len - 1;
        while self.n_in < total {
            let m = ((total - self.n_in).min(MIX_CHUNK as u64)) as usize;
            self.y[base..base + m].fill([0.0; 2]);
            self.filter_mixed(m, out);
        }
    }

    /// Number of input frames processed.
    pub fn frames_in(&self) -> u64 {
        self.n_in
    }

    /// Frames per second of the input.
    pub fn sample_rate(&self) -> f64 {
        self.fs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    fn golden() -> (Vec<(f32, f32)>, Vec<f32>) {
        let inp = cw_testkit::read_f32("testdata/golden/iq_ddc_input.f32");
        let exp = cw_testkit::read_f32("testdata/golden/iq_ddc_expected.f32");
        (
            inp.as_chunks::<2>()
                .0
                .iter()
                .map(|c| (c[0], c[1]))
                .collect(),
            exp,
        )
    }

    fn run(fs: u32, f_bb: f64, width: f64, gain: f64, x: &[(f32, f32)]) -> Vec<f32> {
        let mut d = Ddc::new(fs, f_bb, 600.0, width, gain).unwrap();
        let mut out = Vec::new();
        d.process(x, &mut out);
        d.finish(&mut out);
        out
    }

    #[test]
    fn matches_the_reference_vector() {
        let (x, want) = golden();
        let got = run(48_000, -5432.1, 700.0, 1.0, &x);
        assert_eq!(got.len(), want.len());
        let err = got
            .iter()
            .zip(&want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(err <= 1e-5, "max error {err}");
    }

    fn tone(fs: f64, f: f64, a: f64, n: usize) -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let p = 2.0 * PI * f * i as f64 / fs;
                ((a * p.cos()) as f32, (a * p.sin()) as f32)
            })
            .collect()
    }

    fn rms_db(x: &[f32]) -> f64 {
        10.0 * (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).log10()
    }

    /// Frequency of the strongest component of `x` (8 kHz) by a parabola-refined DFT scan.
    fn pitch_of(x: &[f32]) -> f64 {
        let mut best = (0.0, 0.0);
        let mut f = 200.0;
        while f < 1200.0 {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, &v) in x.iter().enumerate() {
                let p = 2.0 * PI * f * i as f64 / 8000.0;
                re += f64::from(v) * p.cos();
                im += f64::from(v) * p.sin();
            }
            let m = re * re + im * im;
            if m > best.1 {
                best = (f, m);
            }
            f += 0.5;
        }
        best.0
    }

    #[test]
    fn passband_stopband_pitch_and_amplitude() {
        for fs in [48_000u32, 100_000, 144_000] {
            let n = fs as usize; // 1 s
            let f_bb = -7000.0;
            let level = |delta: f64| -> (f64, f64) {
                let x = tone(f64::from(fs), f_bb + delta, 0.2, n);
                let y = run(fs, f_bb, 700.0, 2.0, &x);
                // skip the filter transient (first and last 0.2 s)
                let core = &y[1600..y.len() - 1600];
                (rms_db(core), pitch_of(&core[..4000]))
            };
            let (l0, p0) = level(0.0);
            // amplitude: input 0.2 · gain 2 = 0.4, real part of a complex tone -> rms 0.4/sqrt 2
            let want = 20.0 * (0.4f64 / 2f64.sqrt()).log10();
            assert!((l0 - want).abs() < 1.0, "fs {fs}: {l0} vs {want}");
            assert!((p0 - 600.0).abs() <= 1.0);
            for d in [-350.0, -200.0, 200.0, 350.0] {
                let (l, p) = level(d);
                assert!((l - l0).abs() <= 0.2, "fs {fs} delta {d}: {} dB", l - l0);
                assert!(
                    (p - (600.0 + d)).abs() <= 1.0,
                    "fs {fs} delta {d}: pitch {p}"
                );
            }
            for d in [-600.0, 600.0, 800.0, -1000.0] {
                let (l, _) = level(d);
                assert!(l - l0 <= -60.0, "fs {fs} delta {d}: {} dB", l - l0);
            }
            // the mirror image and the aliases of the 4 kHz stage, seen in 350..850 Hz
            for d in [-1200.0, 4000.0, -4000.0] {
                let x = tone(f64::from(fs), f_bb + d, 0.2, n);
                let y = run(fs, f_bb, 700.0, 2.0, &x);
                let core = &y[1600..y.len() - 1600];
                assert!(
                    rms_db(core) - l0 <= -70.0,
                    "fs {fs} delta {d}: {}",
                    rms_db(core) - l0
                );
            }
        }
    }

    #[test]
    fn output_length_follows_the_formula() {
        for fs in [48_000u32, 100_000, 144_000] {
            for n in [1usize, 5, 1000, 20_000] {
                let x = vec![(0.1f32, 0.0f32); n];
                let y = run(fs, 100.0, 700.0, 1.0, &x);
                let d1 = (fs / 4000) as usize;
                assert_eq!(y.len(), 2 * ((n - 1) / d1 + 1), "fs {fs} n {n}");
            }
        }
        assert!(run(48_000, 0.0, 700.0, 1.0, &[]).is_empty());
    }

    #[test]
    fn step_appears_within_one_millisecond() {
        for fs in [48_000u32, 100_000, 144_000] {
            let n = 2 * fs as usize;
            // A carrier at the filter centre that switches on at exactly 1.000 s.
            let x: Vec<(f32, f32)> = tone(f64::from(fs), 0.0, 0.3, n)
                .into_iter()
                .enumerate()
                .map(|(i, v)| if i >= fs as usize { v } else { (0.0, 0.0) })
                .collect();
            let y = run(fs, 0.0, 700.0, 1.0, &x);
            // |y| averaged over 13 samples (about one period of the 600 Hz carrier) crosses half
            // of its final mean in the middle of the filter's rise, which is at the step time.
            let env: Vec<f64> = y
                .windows(13)
                .map(|w| w.iter().map(|v| f64::from(v.abs())).sum::<f64>() / 13.0)
                .collect();
            let fin = env[env.len() - 2000..].iter().sum::<f64>() / 2000.0;
            let k = env.iter().position(|&e| e > 0.5 * fin).unwrap();
            let t = (k + 6) as f64 / 8000.0;
            assert!((t - 1.0).abs() < 0.001, "fs {fs}: {t}");
        }
    }

    #[test]
    fn block_split_does_not_change_a_bit() {
        let (x, _) = golden();
        let whole = run(48_000, -5432.1, 700.0, 1.0, &x);
        let mut r = Rng::from_seed(5);
        let mut d = Ddc::new(48_000, -5432.1, 600.0, 700.0, 1.0).unwrap();
        let mut out = Vec::new();
        let mut i = 0;
        while i < x.len() {
            let n = (r.int_range(1, 3000) as usize).min(x.len() - i);
            d.process(&x[i..i + n], &mut out);
            i += n;
        }
        d.finish(&mut out);
        assert_eq!(out.len(), whole.len());
        assert!(out
            .iter()
            .zip(&whole)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    #[test]
    fn oscillator_table_gives_the_bits_of_the_direct_computation() {
        // 600 Hz: period 40; 601 Hz: period 8000, no table; 612.5 Hz: not a whole number
        assert_eq!(osc_table(600.0).len(), 40);
        assert_eq!(osc_table(700.0).len(), 80);
        assert!(osc_table(601.0).is_empty());
        assert!(osc_table(612.5).is_empty());
        for pitch in [600.0, 700.0, 520.0, 1000.0] {
            let t = osc_table(pitch);
            assert!(!t.is_empty(), "{pitch}");
            for i in (0..50_000u64).chain((1 << 39)..(1 << 39) + 1000) {
                let (s, c) = osc_at(pitch, i);
                let (ts, tc) = t[(i % t.len() as u64) as usize];
                assert_eq!((s.to_bits(), c.to_bits()), (ts.to_bits(), tc.to_bits()));
            }
        }
        // a whole converter with and without the table
        let (x, _) = golden();
        let with = run(48_000, -5432.1, 700.0, 1.0, &x);
        let mut d = Ddc::new(48_000, -5432.1, 600.0, 700.0, 1.0).unwrap();
        d.osc.clear();
        let mut without = Vec::new();
        d.process(&x, &mut without);
        d.finish(&mut without);
        assert_eq!(with.len(), without.len());
        assert!(with
            .iter()
            .zip(&without)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    /// The dot product of [`fold_dot2`] for one window, written with indices.
    fn fold_dot_one(half: &[f64], mid: Option<f64>, w: &[f64]) -> f64 {
        let (l, n) = (w.len(), half.len());
        let mut s = [0.0f64; 4];
        let full = n / 4 * 4;
        for k in 0..full {
            s[k % 4] += half[k] * (w[k] + w[l - 1 - k]);
        }
        let mut acc = (s[0] + s[1]) + (s[2] + s[3]);
        for k in full..n {
            acc += half[k] * (w[k] + w[l - 1 - k]);
        }
        if let Some(m) = mid {
            acc += m * w[n];
        }
        acc
    }

    #[test]
    fn two_window_dot_product_equals_two_single_ones_bit_for_bit() {
        let mut r = Rng::from_seed(9);
        for len in [1usize, 2, 7, 8, 9, 33, 34, 161, 251, 252] {
            let h: Vec<f64> = (0..len).map(|_| r.normal()).collect();
            let half = &h[..len / 2];
            let mid = (len % 2 == 1).then(|| h[len / 2]);
            let wr: Vec<f64> = (0..len).map(|_| r.normal()).collect();
            let wi: Vec<f64> = (0..len).map(|_| r.normal()).collect();
            let w: Vec<[f64; 2]> = wr.iter().zip(&wi).map(|(&a, &b)| [a, b]).collect();
            let doubled: Vec<[f64; 2]> = half.iter().map(|&v| [v, v]).collect();
            let (a, b) = fold_dot2(&doubled, mid, &w);
            assert_eq!(a.to_bits(), fold_dot_one(half, mid, &wr).to_bits(), "{len}");
            assert_eq!(b.to_bits(), fold_dot_one(half, mid, &wi).to_bits(), "{len}");
        }
    }

    #[test]
    fn the_phasor_table_has_the_bits_of_the_frame_by_frame_rotation() {
        for (fs, f_bb) in [
            (384_000u32, 12_345.0),
            (384_000, -150_000.25),
            (48_000, -5432.1),
        ] {
            let mut d = Ddc::new(fs, f_bb, 600.0, 700.0, 1.0).unwrap();
            for base in [0u64, ROT_SPAN, 7 * ROT_SPAN, (1 << 33) * ROT_SPAN] {
                d.fill_rot(base);
                assert_eq!(d.rot_base, base);
                // the rotation as one chain: reset at the multiples of `ROT_BLOCK`, one step per frame
                let (mut re, mut im) = (1.0f64, 0.0f64);
                for (n, w) in (base..).zip(&d.rot) {
                    if n.is_multiple_of(ROT_BLOCK) {
                        let ph = 2.0 * PI * (f_bb * n as f64).rem_euclid(d.fs) / d.fs;
                        let (s, c) = ph.sin_cos();
                        (re, im) = (c, -s);
                    }
                    assert_eq!(
                        (w[0].to_bits(), w[1].to_bits()),
                        (re.to_bits(), im.to_bits())
                    );
                    (re, im) = (
                        re * d.step_re - im * d.step_im,
                        re * d.step_im + im * d.step_re,
                    );
                }
            }
        }
    }

    #[test]
    fn the_decoding_rates_are_checked_with_a_message_for_the_user() {
        for fs in [16_000, 48_000, 96_000, 192_000, 384_000] {
            assert!(check_decoding_rate(fs).is_ok(), "{fs}");
        }
        for fs in [0, 8000, 12_000, 44_100, 88_200, 176_400, 388_000, 768_000] {
            let e = check_decoding_rate(fs).unwrap_err().to_string();
            assert!(
                e.contains(&format!("{fs} Hz")) && e.contains("multiple of 4000"),
                "{e}"
            );
            // the converter refuses the same rates
            assert!(Ddc::new(fs, 0.0, 600.0, 700.0, 1.0).is_err());
        }
    }

    #[test]
    fn bad_parameters_are_errors() {
        assert!(Ddc::new(44_100, 0.0, 600.0, 700.0, 1.0).is_err());
        assert!(Ddc::new(48_000, 0.0, 600.0, 1500.0, 1.0).is_err());
        assert!(Ddc::new(48_000, 0.0, 400.0, 700.0, 1.0).is_err());
        assert!(Ddc::new(48_000, 0.0, 3500.0, 700.0, 1.0).is_err());
        assert!(Ddc::new(8_000, 0.0, 600.0, 700.0, 1.0).is_err());
        assert!(Ddc::new(48_000, f64::NAN, 600.0, 700.0, 1.0).is_err());
        assert!(Ddc::new(48_000, 0.0, 600.0, 700.0, 1.0).is_ok());
    }

    #[test]
    fn filters_have_the_documented_sums_and_lengths() {
        let h = sinc_fir(48_000.0, 2000.0, 121, 1.0);
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert_eq!(h.len(), 121);
        let h3 = sinc_fir(8000.0, 2000.0, 33, 2.0);
        assert!((h3.iter().sum::<f64>() - 2.0).abs() < 1e-12);
        // symmetric (linear phase)
        assert!((h[3] - h[117]).abs() < 1e-15);
    }
}
