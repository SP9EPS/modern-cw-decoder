//! Skimmer of a whole RX888 band (T44.18, M44): real `i16` samples at 61.44 MS/s, or complex samples at 6.144 MS/s, are split into
//! 32 overlapping windows of 384 kS/s (a polyphase filter bank, 192 kHz apart), each decoded by a [`LiveBand`], and all of them
//! share **one budget of decoders** ([`MAX_TRACKS`], the number measured in T44.17: 226 tracks fit in 3 of 4 cores).
//! The strongest tracks of the whole band keep their decoders; a weaker track waits or is shed. One that would get a decoder and lose
//! it to a stronger one within the same block (0.1 s) is not opened at all (T44.31, `docs/results/t4431-skimmer-tracone-tory.md`).
//!
//! Windows overlap by a half, so a station near the edge of one window is in the middle of its neighbour; each window owns the
//! 192 kHz around its centre ([`OWN_HALF_HZ`]) and ignores the rest, so a station is decoded once. The first block of every
//! window is decided at the block (0.1 s) borders, whatever the size of the pieces the caller pushes, so the output does not depend
//! on how the input is cut nor on the number of worker threads. The search can be limited to parts of the band
//! ([`SkimConfig::parts`], T44.32).
//!
//! The work is a pipeline: block `n` is decoded while block `n + 1` is converted and filtered; the output is therefore one block
//! (0.1 s) late. In a step (T44.30) the calling thread does the conversion and the filter bank; the workers look at the windows
//! (spectrum, detector, decisions) and then decode the tracks, **every track on its own**, so a contest with all its stations in
//! one window keeps all threads busy; the calling thread joins them when its own part is done. The events are put in the order
//! of the windows and tracks afterwards.
//! Compiled only with the cargo feature `skimmer` (off by default;  decision 2026-12-11: only for a machine with more than 4
//! cores, `docs/results/t4418-skimmer-rdzen.md`; that it keeps up with the band on 4 was measured later, in T44.30,
//! `docs/results/t4430-skimmer-czas-rzeczywisty.md`); no program uses it.
//! Not here (later tasks): the source (RX888 driver), spots, the window of the program, RTTY.

use crate::bandpool::{rank_bands, shed_plan, Slot, Step};
use crate::detect::INSTANT_GATE_DB;
use crate::error::IqError;
use crate::live::{Frame, LiveBand, LiveConfig, LiveEvent};
use crate::trackdec::{AfcRange, TrackContext};
use crate::trackjob::{Plan, Tools};
use cw_decode::Model;
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::Arc;

/// Sample rate of the ADC (real samples), Hz.
pub const ADC_RATE: u32 = 61_440_000;
/// Decimation of the ADC stage.
pub const ADC_DECIM: usize = 10;
/// Sample rate of the complex band, Hz.
pub const BAND_RATE: u32 = ADC_RATE / ADC_DECIM as u32;
/// Number of windows (channels of the filter bank).
pub const WINDOWS: usize = 32;
/// Complex input samples per output frame of a window.
pub const STEP: usize = 16;
/// Sample rate of a window, Hz.
pub const WINDOW_RATE: u32 = BAND_RATE / STEP as u32;
/// Distance between window centres, Hz.
pub const SPACING_HZ: f64 = WINDOW_RATE as f64 / 2.0;
/// Half the width a window owns when only every second window is decoded ([`SkimConfig::stride`] 2), Hz.
pub const STRIDE2_OWN_HALF_HZ: f64 = 180_000.0;
/// A window owns the baseband frequencies `[-OWN_HALF_HZ, OWN_HALF_HZ)` around its centre.
pub const OWN_HALF_HZ: f64 = SPACING_HZ / 2.0;
/// The budget of decoders of the whole band (T44.17, K8: 226 tracks keep K1 + K2 + K7 within 3 of 4 cores).
pub const MAX_TRACKS: usize = 226;
pub use crate::bandpool::KEEP_MARGIN_DB;
/// Complex samples of a block (0.1 s): the budget is shared at the borders of blocks.
pub const BLOCK: usize = BAND_RATE as usize / 10;
const FRAMES_PER_BLOCK: usize = BLOCK / STEP;
const ADC_TAPS: usize = 160;
const ADC_CHUNK: usize = 40_960;
const BANK_TAPS_PER_BRANCH: usize = 8;

/// Zeroth-order modified Bessel function (series), for the Kaiser window.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-14 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

/// A Kaiser-windowed sinc low-pass of `len` taps, cut-off `fc` (cycles per sample), unity gain at DC.
fn kaiser_lowpass(len: usize, fc: f64, beta: f64) -> Vec<f32> {
    let mid = (len as f64 - 1.0) / 2.0;
    let h: Vec<f64> = (0..len)
        .map(|i| {
            let x = i as f64 - mid;
            let sinc = if x == 0.0 {
                2.0 * fc
            } else {
                (2.0 * PI * fc * x).sin() / (PI * x)
            };
            let r = x / mid;
            let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta);
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

/// The stage between the ADC and the band: real `i16` at [`ADC_RATE`] → mixed down by `mix_hz` → low-pass and decimation by
/// [`ADC_DECIM`] → complex at [`BAND_RATE`]. The output is centred on `mix_hz`.
pub struct AdcStage {
    h: Vec<f32>,
    table: Box<[(f32, f32); OSC_LEN]>,
    phase: u32,
    step: u32,
    /// The mixed samples waiting for the filter, split by their position modulo [`ADC_DECIM`] (polyphase): sample `10 m + p` of
    /// the buffer is `br[p * ADC_ROW + m]` (real part) and `bi[..]` (imaginary part). The buffer always starts at an output
    /// position, so output `a` reads row `j % 10`, column `a + j / 10` for tap `j`, and consecutive outputs read consecutive
    /// samples of a row (the loop over them vectorises, [`fir`]).
    br: Vec<f32>,
    bi: Vec<f32>,
    /// Samples in the buffer.
    fill: usize,
}

/// Entries of the table of the mixing oscillator (the upper 12 bits of the phase).
const OSC_LEN: usize = 4096;
/// Outputs of the ADC stage computed together (the best number on SSE2: as many sums as fit in its registers), and in the rest of a
/// piece that is not a multiple of it.
const ADC_LANES: usize = 32;
const ADC_LANES_REST: usize = 8;
/// Columns of the polyphase buffer mixed together: their samples stay in the first cache while the rows are made one by one.
const ADC_COLUMNS: usize = 512;
/// Length of a row of the polyphase buffer: the samples of one chunk plus those left over from the chunk before.
const ADC_ROW: usize = (ADC_CHUNK + ADC_TAPS) / ADC_DECIM + 1;

/// Outputs `a .. a + L` of the ADC stage for one part (real or imaginary) of the polyphase buffer. Each output keeps its own sum
/// in the order of the taps, so the bits do not depend on `L`.
fn fir<const L: usize>(h: &[f32], part: &[f32], a: usize) -> [f32; L] {
    let mut sum = [0.0f32; L];
    for (q, hq) in h.chunks_exact(ADC_DECIM).enumerate() {
        for (row, h) in part.chunks_exact(ADC_ROW).zip(hq) {
            for (s, x) in sum.iter_mut().zip(&row[a + q..a + q + L]) {
                *s += h * x;
            }
        }
    }
    sum
}

impl AdcStage {
    /// A stage for the band centred on `mix_hz` (0 < `mix_hz` < half of [`ADC_RATE`]).
    pub fn new(mix_hz: f64) -> Result<AdcStage, IqError> {
        if !(0.0..f64::from(ADC_RATE) / 2.0).contains(&mix_hz) {
            return Err(IqError::Invalid(format!("mixing frequency {mix_hz} Hz")));
        }
        let mut table = Box::new([(0.0f32, 0.0f32); OSC_LEN]);
        for (i, v) in table.iter_mut().enumerate() {
            let a = 2.0 * PI * i as f64 / OSC_LEN as f64;
            *v = (a.cos() as f32, -a.sin() as f32);
        }
        Ok(AdcStage {
            h: kaiser_lowpass(ADC_TAPS, 0.45 / ADC_DECIM as f64, 5.0),
            table,
            phase: 0,
            step: (mix_hz / f64::from(ADC_RATE) * 4_294_967_296.0).round() as u32,
            br: vec![0.0; ADC_DECIM * ADC_ROW],
            bi: vec![0.0; ADC_DECIM * ADC_ROW],
            fill: 0,
        })
    }

    /// Input samples still to come before `outputs` (at least 1) more complex samples are ready.
    pub fn samples_for(&self, outputs: usize) -> usize {
        (ADC_TAPS + outputs.saturating_sub(1) * ADC_DECIM).saturating_sub(self.fill)
    }

    /// Converts `input` and appends the complex samples that are ready to `out` (the rest waits for the next call).
    pub fn process(&mut self, input: &[i16], out: &mut Vec<Complex32>) {
        for chunk in input.chunks(ADC_CHUNK) {
            self.mix(chunk);
            if self.fill < ADC_TAPS {
                continue;
            }
            let n_out = (self.fill - ADC_TAPS) / ADC_DECIM + 1;
            out.reserve(n_out);
            let a = self.outputs::<ADC_LANES>(0, n_out, out);
            let a = self.outputs::<ADC_LANES_REST>(a, n_out, out);
            self.outputs::<1>(a, n_out, out);
            // the samples not used up move to the start of their rows
            let rest = self.fill - n_out * ADC_DECIM;
            for p in 0..ADC_DECIM {
                let len = (rest + ADC_DECIM - 1 - p) / ADC_DECIM;
                let at = p * ADC_ROW + n_out;
                self.br.copy_within(at..at + len, p * ADC_ROW);
                self.bi.copy_within(at..at + len, p * ADC_ROW);
            }
            self.fill = rest;
        }
    }

    /// Mixes `chunk` (at most [`ADC_CHUNK`] samples) down into the polyphase buffer, the samples of every row one after another.
    fn mix(&mut self, chunk: &[i16]) {
        let row_step = self.step.wrapping_mul(ADC_DECIM as u32);
        let mut rest = chunk;
        while !rest.is_empty() {
            // the first group fills the column the last chunk left unfinished
            let (p0, m0) = (self.fill % ADC_DECIM, self.fill / ADC_DECIM);
            let most = if p0 == 0 {
                ADC_COLUMNS * ADC_DECIM
            } else {
                ADC_DECIM - p0
            };
            let (group, later) = rest.split_at(most.min(rest.len()));
            rest = later;
            for k in 0..group.len().min(ADC_DECIM) {
                let samples = group[k..].iter().step_by(ADC_DECIM);
                let at = (p0 + k) * ADC_ROW + m0;
                let row = at..at + samples.len();
                let mut phase = self.phase.wrapping_add(self.step.wrapping_mul(k as u32));
                let out = self.br[row.clone()].iter_mut().zip(&mut self.bi[row]);
                for ((r, i), &x) in out.zip(samples) {
                    let (c, s) = self.table[(phase >> 20) as usize];
                    phase = phase.wrapping_add(row_step);
                    let v = f32::from(x) * (1.0 / 32768.0);
                    *r = v * c;
                    *i = v * s;
                }
            }
            self.phase = self
                .phase
                .wrapping_add(self.step.wrapping_mul(group.len() as u32));
            self.fill += group.len();
        }
    }

    /// The outputs from `a` on, below `n`, that can be made `L` at a time; gives the number of the next one.
    fn outputs<const L: usize>(&self, a: usize, n: usize, out: &mut Vec<Complex32>) -> usize {
        let mut a = a;
        while a + L <= n {
            let re: [f32; L] = fir(&self.h, &self.br, a);
            let im: [f32; L] = fir(&self.h, &self.bi, a);
            out.extend(re.iter().zip(&im).map(|(&r, &i)| Complex32::new(r, i)));
            a += L;
        }
        a
    }
}

/// A polyphase filter bank of [`WINDOWS`] channels with an output every [`STEP`] input samples (twice oversampled): channel `k` is the band
/// centred on [`channel_offset_hz`]`(k)`, shifted to baseband, at [`WINDOW_RATE`].
pub struct Channelizer {
    /// The taps, each written twice (one for the real and one for the imaginary part of a sample): the taps of the newest
    /// [`WINDOWS`] samples first, in the order of the samples (oldest first).
    h: Vec<[[f32; 2]; WINDOWS]>,
    /// The latest `len - STEP` samples (`[re, im]`, oldest first), followed by the ones being filtered.
    hist: Vec<[f32; 2]>,
    ifft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    parity: bool,
    /// The outputs of up to [`BANK_STEPS`] steps, [`WINDOWS`] of each.
    z: Vec<Complex32>,
}

/// Samples the filter of the bank spans.
const BANK_LEN: usize = WINDOWS * BANK_TAPS_PER_BRANCH;
/// Steps of the filter bank computed together.
const BANK_STEPS: usize = 32;
/// Sums of the filter bank (two for a branch) computed together.
const BANK_LANES: usize = 16;

/// Centre of channel `k` relative to the centre of the band, Hz.
pub fn channel_offset_hz(k: usize) -> f64 {
    let k = if k < WINDOWS / 2 {
        k as f64
    } else {
        k as f64 - WINDOWS as f64
    };
    k * SPACING_HZ
}

impl Default for Channelizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Channelizer {
    /// A filter bank with the pass-band edge at 150 kHz and the stop-band from 250 kHz (about 70 dB).
    pub fn new() -> Channelizer {
        let fc = (f64::from(WINDOW_RATE) / 2.0) / f64::from(BAND_RATE);
        let ifft = FftPlanner::new().plan_fft_inverse(WINDOWS);
        let scratch = vec![Complex32::new(0.0, 0.0); ifft.get_inplace_scratch_len()];
        let h = kaiser_lowpass(BANK_LEN, fc, 6.8);
        let (h, _) = h.as_chunks::<WINDOWS>();
        Channelizer {
            h: h.iter()
                .map(|h| std::array::from_fn(|r| [h[WINDOWS - 1 - r]; 2]))
                .collect(),
            hist: vec![[0.0; 2]; BANK_LEN - STEP],
            ifft,
            scratch,
            parity: false,
            z: vec![Complex32::new(0.0, 0.0); WINDOWS * BANK_STEPS],
        }
    }

    /// Takes [`STEP`] new samples and gives one frame per channel.
    pub fn block(&mut self, x: &[Complex32], out: &mut [Complex32]) {
        self.steps(x);
        for (o, z) in out.iter_mut().zip(&self.z).take(WINDOWS) {
            *o = *z;
        }
    }

    /// Filters `x` (whole steps of [`STEP`] samples; what is left over is ignored) and appends the frames of every channel to `out`.
    pub fn run(&mut self, x: &[Complex32], out: &mut [Vec<Frame>]) {
        for part in x.chunks(BANK_STEPS * STEP) {
            let steps = self.steps(part);
            for (k, w) in out.iter_mut().enumerate().take(WINDOWS) {
                let frames = self.z.chunks_exact(WINDOWS).take(steps);
                w.extend(frames.map(|z| (z[k].re, z[k].im)));
            }
        }
    }

    /// Filters the whole steps of `x` (at most [`BANK_STEPS`]); their outputs are in `z`. Gives the number of steps.
    fn steps(&mut self, x: &[Complex32]) -> usize {
        let steps = (x.len() / STEP).min(BANK_STEPS);
        if steps == 0 {
            return 0;
        }
        self.hist
            .extend(x[..steps * STEP].iter().map(|c| [c.re, c.im]));
        let z = &mut self.z[..steps * WINDOWS];
        for (z, w) in z
            .chunks_exact_mut(WINDOWS)
            .zip(self.hist.windows(BANK_LEN).step_by(STEP))
        {
            // branch `r` is the sum of h[r + q · WINDOWS] times the sample r + q · WINDOWS before the newest, over q in ascending
            // order; the branches are independent of each other: groups of them whose sums stay in the registers
            let mut sum = [[0.0f32; 2]; WINDOWS];
            let (rows, _) = w.as_chunks::<WINDOWS>();
            let (groups, _) = sum.as_flattened_mut().as_chunks_mut::<BANK_LANES>();
            for (g, sum) in groups.iter_mut().enumerate() {
                let mut acc = [0.0f32; BANK_LANES];
                for (h, x) in self.h.iter().zip(rows.iter().rev()) {
                    let (h, _) = h.as_flattened().as_chunks::<BANK_LANES>();
                    let (x, _) = x.as_flattened().as_chunks::<BANK_LANES>();
                    for ((s, h), x) in acc.iter_mut().zip(&h[g]).zip(&x[g]) {
                        *s += h * x;
                    }
                }
                *sum = acc;
            }
            for (z, s) in z.iter_mut().rev().zip(&sum) {
                *z = Complex32::new(s[0], s[1]);
            }
        }
        self.ifft.process_with_scratch(z, &mut self.scratch);
        // the shift by k·fs/M over STEP = M/2 samples is a factor (-1)^k per output
        for z in z.chunks_exact_mut(WINDOWS) {
            if self.parity {
                for v in z.iter_mut().skip(1).step_by(2) {
                    *v = -*v;
                }
            }
            self.parity = !self.parity;
        }
        self.hist.drain(..steps * STEP);
        steps
    }
}

/// Settings of [`SkimmerBand`].
#[derive(Clone)]
pub struct SkimConfig {
    /// Centre frequency of the band, Hz.
    pub center_hz: f64,
    /// Budget of decoders of the whole band ([`MAX_TRACKS`]).
    pub max_tracks: usize,
    /// Threads that work beside the calling one (at least 1); the calling thread converts and filters the next block and then helps
    /// them. The output does not depend on it.
    pub workers: usize,
    /// Tracks with a lower SNR are not decoded.
    pub min_snr_db: Option<f64>,
    /// Context for the decoders.
    pub context: Option<Arc<TrackContext>>,
    /// 1 = every window decodes the 192 kHz around its centre (windows overlap by half, the default); 2 = only every second window is
    /// decoded and owns [`STRIDE2_OWN_HALF_HZ`] on each side (the windows do not overlap: half the fixed cost, a narrow gap at each border,
    /// T44.21). Any other value counts as 1.
    pub stride: usize,
    /// Decode RTTY signals too ([`LiveConfig::rtty`], T44.19); off = exactly the CW skimmer.
    pub rtty: bool,
    /// Parts of the band, Hz, from the lower to the upper end of each, in which tracks are looked for; none = the whole band, the
    /// default. A window without any part in what it owns is not looked at at all; two parts in one window are an error. For the
    /// trial with a real receiver (T44.32): the carriers of broadcast stations are stronger than most CW stations and take the
    /// decoders.
    pub parts: Vec<(f64, f64)>,
    /// How far the AFC of a track may go from its present tone ([`LiveConfig::afc`], T70.6).
    pub afc: AfcRange,
    /// The instantaneous gate of the detectors, dB ([`LiveConfig::gate_db`], T70.6).
    pub gate_db: f64,
}

impl SkimConfig {
    /// The defaults of the product: [`MAX_TRACKS`] tracks, 3 workers, no context.
    pub fn new(center_hz: f64) -> SkimConfig {
        SkimConfig {
            center_hz,
            max_tracks: MAX_TRACKS,
            workers: 3,
            min_snr_db: None,
            context: None,
            rtty: false,
            stride: 1,
            parts: Vec::new(),
            afc: AfcRange::default(),
            gate_db: INSTANT_GATE_DB,
        }
    }
}

/// What a window centred on `center_hz` owns, relative to its centre, when it owns `half` Hz on each side of the whole band: the
/// piece of the one of `parts` that lies there; `None` when there is none.
fn owned_part(
    parts: &[(f64, f64)],
    center_hz: f64,
    half: f64,
) -> Result<Option<(f64, f64)>, IqError> {
    if parts.is_empty() {
        return Ok(Some((-half, half)));
    }
    let mut pieces = parts
        .iter()
        .map(|&(lo, hi)| ((lo - center_hz).max(-half), (hi - center_hz).min(half)))
        .filter(|(lo, hi)| lo < hi);
    let piece = pieces.next();
    if pieces.next().is_some() {
        return Err(IqError::Invalid(format!(
            "two parts of the band in one window, {:.1} kHz around {:.1} kHz",
            2e-3 * half,
            1e-3 * center_hz
        )));
    }
    Ok(piece)
}

/// An event of one window.
#[derive(Clone, Debug)]
pub struct SkimEvent {
    /// Number of the window (channel), 0..[`WINDOWS`].
    pub window: usize,
    /// What the window reported (tracks are numbered per window).
    pub event: LiveEvent,
}

/// How long each block (0.1 s) of a run took, and what this means with a receiver, which waits for nobody (T44.30): block `n` comes
/// at `(n + 1) · 0.1 s`, and its work begins when it has come and the work of the one before is done.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockTimes {
    /// Seconds of work of each block.
    pub steps: Vec<f64>,
}

/// How far behind the band a run was ([`BlockTimes::delay`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Delay {
    /// The longest time from the moment a block came to the moment its work was done, s.
    pub worst_s: f64,
    /// The same for the last block, s.
    pub last_s: f64,
    /// The second of the band after which no block was later than 0.2 s.
    pub settled_s: f64,
}

impl BlockTimes {
    /// Seconds from the moment each block came to the moment its work was done.
    pub fn lags(&self) -> Vec<f64> {
        let mut end = 0.0f64;
        let lag = |(i, d): (usize, &f64)| {
            let come = (i + 1) as f64 * 0.1;
            end = end.max(come) + d;
            end - come
        };
        self.steps.iter().enumerate().map(lag).collect()
    }

    /// The longest of the lags, the last one, and when they became short for good.
    pub fn delay(&self) -> Delay {
        let lags = self.lags();
        let late = lags.iter().rposition(|&l| l > 0.2).map_or(0, |i| i + 1);
        Delay {
            worst_s: lags.iter().copied().fold(0.0, f64::max),
            last_s: lags.last().copied().unwrap_or(0.0),
            settled_s: late as f64 * 0.1,
        }
    }

    /// Work per second of the band once the start is over: at the start every track opens at the same moment and decodes the
    /// seconds before; the blocks from 4 s on show whether the skimmer keeps up. `None` for a run shorter than 6 s.
    pub fn sustained(&self) -> Option<f64> {
        let v = self.steps.get(40..).filter(|v| v.len() >= 20)?;
        Some(v.iter().sum::<f64>() / v.len() as f64 / 0.1)
    }
}

/// The decoder of the whole band.
pub struct SkimmerBand {
    cfg: SkimConfig,
    adc: Option<AdcStage>,
    bank: Channelizer,
    windows: Vec<LiveBand>,
    /// Samples of the ADC that do not complete a block yet (converted with the rest of their block).
    raw: Vec<i16>,
    pending: Vec<Complex32>,
    pending_w: Vec<Vec<Frame>>,
    /// The block to be decoded in the next step.
    ready: Vec<Vec<Frame>>,
    /// The buffers of the block decoded last, to be used again.
    spare: Vec<Vec<Frame>>,
    /// One set for every thread.
    tools: Vec<Tools>,
    /// Windows that own nothing: they get no frames.
    idle: Vec<bool>,
    max_active: usize,
}

/// What a step takes: samples of the ADC that complete a block, complex samples of the band to filter, or frames already split into
/// windows.
enum Input<'a> {
    Adc(&'a [i16]),
    Band(&'a [Complex32]),
    Windows(Vec<Vec<Frame>>),
}

impl SkimmerBand {
    /// A skimmer for the band centred on `cfg.center_hz`; `adc` selects the input of [`SkimmerBand::push_adc`].
    pub fn new(cfg: SkimConfig, model: Arc<Model>, adc: bool) -> Result<SkimmerBand, IqError> {
        let mut windows: Vec<LiveBand> = Vec::with_capacity(WINDOWS);
        let mut idle = Vec::with_capacity(WINDOWS);
        for k in 0..WINDOWS {
            let center_hz = cfg.center_hz + channel_offset_hz(k);
            let mut lc = LiveConfig::new(WINDOW_RATE, Some(center_hz));
            lc.max_tracks = 0;
            lc.min_snr_db = cfg.min_snr_db;
            lc.context = cfg.context.clone();
            lc.rtty = cfg.rtty;
            (lc.afc, lc.gate_db) = (cfg.afc, cfg.gate_db);
            let own = if cfg.stride == 2 {
                STRIDE2_OWN_HALF_HZ
            } else {
                OWN_HALF_HZ
            };
            let used = cfg.stride != 2 || k % 2 == 0;
            let owned = if used {
                owned_part(&cfg.parts, center_hz, own)?
            } else {
                None
            };
            idle.push(owned.is_none());
            lc.own_bb_hz = Some(owned.unwrap_or((0.0, 0.0)));
            windows.push(match windows.first() {
                Some(w) => w.sibling(lc)?,
                None => LiveBand::new(lc, model.clone())?,
            });
        }
        Ok(SkimmerBand {
            adc: if adc {
                Some(AdcStage::new(cfg.center_hz)?)
            } else {
                None
            },
            bank: Channelizer::new(),
            windows,
            raw: Vec::new(),
            pending: Vec::new(),
            pending_w: vec![Vec::new(); WINDOWS],
            ready: vec![Vec::new(); WINDOWS],
            spare: Vec::new(),
            tools: (0..=cfg.workers.max(1)).map(|_| Tools::default()).collect(),
            idle,
            cfg,
            max_active: 0,
        })
    }

    /// Centre frequency of window `k`, Hz.
    pub fn window_center_hz(&self, k: usize) -> f64 {
        self.cfg.center_hz + channel_offset_hz(k)
    }

    /// Tracks decoded now, over all windows.
    pub fn active_tracks(&self) -> usize {
        self.windows.iter().map(LiveBand::active_tracks).sum()
    }

    /// Every track the windows know of that could be decoded: `(window, track number, SNR in dB, decoded now)`.
    pub fn tracks(&mut self) -> Vec<(usize, u32, f64, bool)> {
        let mut v = Vec::new();
        for (k, w) in self.windows.iter_mut().enumerate() {
            v.extend(
                w.track_snrs()
                    .into_iter()
                    .map(|(id, snr, a)| (k, id, snr, a)),
            );
        }
        v
    }

    /// The largest number of tracks decoded at once at a border of a block so far.
    pub fn max_active_seen(&self) -> usize {
        self.max_active
    }

    /// Real `i16` samples of the ADC at [`ADC_RATE`]; fails when the skimmer was made without the ADC stage. An error in one block
    /// does not keep the next ones from being decoded (the first error is returned).
    pub fn push_adc(&mut self, samples: &[i16], out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        let (mut rest, mut res) = (samples, Ok(()));
        loop {
            let Some(adc) = self.adc.as_ref() else {
                return Err(IqError::Invalid("the skimmer has no ADC stage".into()));
            };
            // the samples are converted in the step they complete, beside the decoding; until then they wait as they are
            let need = adc.samples_for(BLOCK - self.pending.len());
            let missing = need.saturating_sub(self.raw.len());
            if rest.len() < missing {
                self.raw.extend_from_slice(rest);
                return res;
            }
            let (now, later) = rest.split_at(missing);
            rest = later;
            res = res.and(self.step(Input::Adc(now), out));
        }
    }

    /// Converts the samples of the ADC that wait for the rest of their block.
    fn convert_raw(&mut self) {
        if let Some(adc) = self.adc.as_mut() {
            adc.process(&self.raw, &mut self.pending);
        }
        self.raw.clear();
    }

    /// Complex samples of the band at [`BAND_RATE`]. An error in one block does not keep the next ones from being decoded.
    pub fn push_band(&mut self, x: &[Complex32], out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        self.convert_raw();
        let mut res = Ok(());
        let mut rest = x;
        while self.pending.len() + rest.len() >= BLOCK {
            let (now, later) = rest.split_at(BLOCK - self.pending.len());
            rest = later;
            res = res.and(self.step(Input::Band(now), out));
        }
        self.pending.extend_from_slice(rest);
        res
    }

    /// Frames that are already split into windows (one slice of equal length per window, at [`WINDOW_RATE`]): a replay of windows
    /// or a test; the filter bank is not used.
    pub fn push_windows(
        &mut self,
        frames: &[&[Frame]],
        out: &mut Vec<SkimEvent>,
    ) -> Result<(), IqError> {
        if frames.len() != WINDOWS || frames.iter().any(|f| f.len() != frames[0].len()) {
            return Err(IqError::Invalid(format!(
                "{WINDOWS} windows of the same length are needed"
            )));
        }
        if self.pending_w[0].is_empty() {
            // nothing waits: the whole blocks are taken straight from the input and only the rest is kept (a long input,
            // such as a replay, is not copied to the buffers first)
            let mut at = 0usize;
            let mut res = Ok(());
            while frames[0].len() - at >= FRAMES_PER_BLOCK {
                let block: Vec<Vec<Frame>> = frames
                    .iter()
                    .map(|f| f[at..at + FRAMES_PER_BLOCK].to_vec())
                    .collect();
                at += FRAMES_PER_BLOCK;
                res = res.and(self.step(Input::Windows(block), out));
            }
            for (p, f) in self.pending_w.iter_mut().zip(frames) {
                p.extend_from_slice(&f[at..]);
            }
            return res;
        }
        for (p, f) in self.pending_w.iter_mut().zip(frames) {
            p.extend_from_slice(f);
        }
        // the blocks are taken by position and the buffers are shortened once: draining block by block would move the rest of a
        // long input again for every block
        let mut at = 0usize;
        let mut res = Ok(());
        while self.pending_w[0].len() - at >= FRAMES_PER_BLOCK {
            let block: Vec<Vec<Frame>> = self
                .pending_w
                .iter()
                .map(|p| p[at..at + FRAMES_PER_BLOCK].to_vec())
                .collect();
            at += FRAMES_PER_BLOCK;
            res = res.and(self.step(Input::Windows(block), out));
        }
        for p in &mut self.pending_w {
            p.drain(..at);
        }
        res
    }

    /// Shares the budget and decodes the frames `ready` from the block before, while the calling thread makes the frames of the next
    /// block from `input` (with the samples that wait) and then helps.
    fn step(&mut self, input: Input<'_>, out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        let plans = self.share_budget();
        self.max_active = self.max_active.max(self.active_tracks());
        let ready = std::mem::take(&mut self.ready);
        let mut next = match &input {
            Input::Windows(_) => Vec::new(),
            _ => std::mem::take(&mut self.spare),
        };
        next.resize_with(WINDOWS, Vec::new);
        let slots = self.windows.iter_mut().zip(&ready).zip(plans);
        let step = Step::new(
            slots.map(|((band, frames), plan)| Slot { band, frames, plan }),
            LiveBand::plan_push,
        );
        let (adc, bank, band, raw) = (
            &mut self.adc,
            &mut self.bank,
            &mut self.pending,
            &mut self.raw,
        );
        let front = || {
            for w in &mut next {
                w.clear();
                w.reserve(FRAMES_PER_BLOCK);
            }
            match input {
                Input::Windows(w) => next = w,
                Input::Band(x) => {
                    band.extend_from_slice(x);
                    bank.run(band, &mut next);
                    band.clear();
                }
                Input::Adc(x) => {
                    // in pieces: the complex samples are filtered while they are still in the cache of the processor
                    for piece in raw.chunks(ADC_CHUNK).chain(x.chunks(ADC_CHUNK)) {
                        if let Some(adc) = adc.as_mut() {
                            adc.process(piece, band);
                        }
                        let whole = band.len() / STEP * STEP;
                        bank.run(&band[..whole], &mut next);
                        band.drain(..whole);
                    }
                    raw.clear();
                }
            }
        };
        let res = step.run(&mut self.tools, front, |window, event| {
            out.push(SkimEvent { window, event })
        });
        for (w, _) in next.iter_mut().zip(&self.idle).filter(|(_, idle)| **idle) {
            w.clear();
        }
        self.ready = next;
        self.spare = ready;
        res
    }

    /// Decides which tracks keep a decoder: the strongest `max_tracks` of the whole band; a track that has one keeps it unless
    /// a newcomer is stronger by [`KEEP_MARGIN_DB`]. Gives a plan for every window with the ends of the tracks that lose theirs.
    fn share_budget(&mut self) -> Vec<Plan> {
        let mut all = Vec::new();
        for (k, w) in self.windows.iter_mut().enumerate() {
            all.extend(
                w.track_snrs()
                    .into_iter()
                    .map(|(id, snr, active)| (k, id, snr, active)),
            );
        }
        let mut cap = [0usize; WINDOWS];
        for k in rank_bands(all).into_iter().take(self.cfg.max_tracks) {
            cap[k] += 1;
        }
        self.windows
            .iter_mut()
            .zip(cap)
            .map(|(w, cap)| shed_plan(w, cap))
            .collect()
    }

    /// The stream ended: the last frames are decoded and every track is closed.
    pub fn finish(&mut self, out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        self.convert_raw();
        let rest_w: Vec<Vec<Frame>> =
            std::mem::replace(&mut self.pending_w, vec![Vec::new(); WINDOWS]);
        let last = if rest_w[0].is_empty() {
            self.step(Input::Band(&[]), out)
        } else {
            self.step(Input::Windows(rest_w), out)
        };
        // decode what the last step prepared
        let res = last.and(self.step(Input::Band(&[]), out));
        let slots = self.windows.iter_mut().map(|band| Slot {
            band,
            frames: &[],
            plan: Plan::default(),
        });
        let end = Step::new(slots, |band, _, _, plan| band.plan_finish(plan));
        res.and(end.run(
            &mut self.tools,
            || (),
            |window, event| out.push(SkimEvent { window, event }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trackdec::load_model;
    use cw_core::rng::Rng;
    use cw_sim::iq::{render_iq, IqScene, IqStation};
    use std::path::Path;

    fn model() -> Arc<Model> {
        load_model(Path::new("../../models/cw-v1-s-v7")).unwrap()
    }

    /// `push_adc` hands the windows exactly the frames of the two stages run over the whole input, block by block, however the
    /// samples come: one by one, in pieces that end a sample before or after a block, several blocks at once.
    #[test]
    fn the_samples_of_the_adc_make_the_same_blocks_in_any_pieces() {
        let first = ADC_TAPS + (BLOCK - 1) * ADC_DECIM;
        let more = BLOCK * ADC_DECIM;
        let mut rng = Rng::from_seed(4430);
        let x: Vec<i16> = (0..first + 2 * more + 999)
            .map(|_| (rng.next_u64() & 0x3fff) as i16 - 8192)
            .collect();
        let (mut band, mut want) = (Vec::new(), vec![Vec::new(); WINDOWS]);
        AdcStage::new(7_100_000.0).unwrap().process(&x, &mut band);
        Channelizer::new().run(&band, &mut want);
        let model = model();
        let all = [
            vec![1, 159, 1, first - 162, 1, 1, more - 2, 1, 1],
            vec![first + more + 5, 7, more - 12, 500],
            vec![100_003; 200],
        ];
        for pieces in all {
            let mut cfg = SkimConfig::new(7_100_000.0);
            cfg.max_tracks = 0;
            let mut sk = SkimmerBand::new(cfg, model.clone(), true).unwrap();
            let mut ev = Vec::new();
            let (mut rest, mut at) = (&x[..], 0usize);
            for n in pieces {
                let (now, later) = rest.split_at(n.min(rest.len()));
                rest = later;
                at += now.len();
                sk.push_adc(now, &mut ev).unwrap();
                let Some(after) = at.checked_sub(first) else {
                    continue;
                };
                let b = after / more;
                let frames = b * FRAMES_PER_BLOCK..(b + 1) * FRAMES_PER_BLOCK;
                for (k, (r, w)) in sk.ready.iter().zip(&want).enumerate() {
                    assert!(*r == w[frames.clone()], "window {k} after {at} samples");
                }
            }
            assert!(ev.is_empty());
        }
    }

    /// T44.31: a free decoder goes straight to the strongest track. Two stations send the same and there is one decoder; the weaker
    /// one is heard a moment earlier, so it comes first in the order of the tracks: it used to be opened and closed in the step in
    /// which the stronger one was opened (the reports were "SOC" and "SO").
    #[test]
    fn a_free_decoder_goes_straight_to_the_strongest_track() {
        let station = |start_s, offset_hz, snr_db| IqStation {
            text: "CQ TEST DE SP9ABC SP9ABC".into(),
            wpm: 24.0,
            offset_hz,
            snr_db,
            start_s,
            repeat_gap_s: Some(0.5),
            carrier: false,
        };
        let x = render_iq(&IqScene {
            seed: 32,
            sample_rate: WINDOW_RATE,
            duration_s: 8.5,
            noise_dbfs: -40.0,
            stations: vec![station(5.5, -20_000.0, 16.0), station(5.56, 30_000.0, 26.0)],
        });
        let zero = vec![(0.0f32, 0.0f32); FRAMES_PER_BLOCK];
        let mut cfg = SkimConfig::new(7_100_000.0);
        cfg.max_tracks = 1;
        let mut sk = SkimmerBand::new(cfg, model(), false).unwrap();
        // what was reported of the two stations (told apart by the side of the window): S(kipped), O(pened), C(losed)
        let mut told = [String::new(), String::new()];
        let mut side = std::collections::BTreeMap::new();
        for block in x.chunks_exact(FRAMES_PER_BLOCK) {
            let mut frames = [&zero[..]; WINDOWS];
            frames[7] = block;
            let mut ev = Vec::new();
            sk.push_windows(&frames, &mut ev).unwrap();
            for e in ev {
                let (track, what) = match e.event {
                    LiveEvent::Skipped { track, bb_hz, .. } => {
                        side.insert(track, usize::from(bb_hz > 0.0));
                        (track, 'S')
                    }
                    LiveEvent::Opened { track, bb_hz, .. } => {
                        side.insert(track, usize::from(bb_hz > 0.0));
                        (track, 'O')
                    }
                    LiveEvent::Closed { track, .. } => (track, 'C'),
                    _ => continue,
                };
                assert_eq!(e.window, 7);
                told[side[&track]].push(what);
            }
        }
        assert_eq!(told, ["S", "SO"]);
        assert_eq!(sk.max_active_seen(), 1);
    }

    /// T44.32: only parts of the band. A strong station outside them does not take the decoder of a weaker one inside; the tracks
    /// inside are decoded exactly as with the whole band; and a window without a part is not looked at.
    #[test]
    fn only_the_chosen_parts_of_the_band_are_decoded() {
        let station = |offset_hz, snr_db| IqStation {
            text: "CQ TEST DE SP9ABC SP9ABC".into(),
            wpm: 24.0,
            offset_hz,
            snr_db,
            start_s: 0.5,
            repeat_gap_s: Some(0.5),
            carrier: false,
        };
        let x = render_iq(&IqScene {
            seed: 33,
            sample_rate: WINDOW_RATE,
            duration_s: 7.0,
            noise_dbfs: -40.0,
            stations: vec![station(-20_000.0, 16.0), station(30_000.0, 26.0)],
        });
        let zero = vec![(0.0f32, 0.0f32); x.len()];
        let model = model();
        let center_hz = 7_100_000.0;
        // the same signals in two windows; the events of the tracks between `lo` and `hi` in window 7, and of all others
        let (lo, hi) = (-25_000.0, -15_000.0);
        let run = |max_tracks: usize, parts: Vec<(f64, f64)>| {
            let mut cfg = SkimConfig::new(center_hz);
            (cfg.max_tracks, cfg.parts) = (max_tracks, parts);
            let mut sk = SkimmerBand::new(cfg, model.clone(), false).unwrap();
            let mut frames = [&zero[..]; WINDOWS];
            (frames[7], frames[8]) = (&x, &x);
            let mut ev = Vec::new();
            sk.push_windows(&frames, &mut ev).unwrap();
            sk.finish(&mut ev).unwrap();
            let looked_at: Vec<usize> = (0..WINDOWS)
                .filter(|&k| sk.windows[k].time_s() > 0.0)
                .collect();
            let mut inside = std::collections::BTreeSet::new();
            let (mut of_part, mut others) = (Vec::new(), Vec::new());
            for e in ev {
                let track = match &e.event {
                    LiveEvent::Opened { track, bb_hz, .. }
                    | LiveEvent::Skipped { track, bb_hz, .. } => {
                        if e.window == 7 && (lo..hi).contains(bb_hz) {
                            inside.insert(*track);
                        }
                        *track
                    }
                    LiveEvent::Closed { track, .. } => *track,
                    LiveEvent::Engine(t) => t.track,
                    other => panic!("{other:?}"),
                };
                if e.window == 7 && inside.contains(&track) {
                    of_part.push(format!("{:?}", e.event));
                } else {
                    others.push(format!("{:?}", e.event));
                }
            }
            (of_part, others, looked_at)
        };
        let window = center_hz + channel_offset_hz(7);
        let part = vec![(window + lo, window + hi)];
        let opened = |ev: &[String]| ev.iter().filter(|e| e.starts_with("Opened")).count();
        // one decoder: the strongest station of the whole band has it
        let (of_part, others, looked_at) = run(1, Vec::new());
        assert_eq!((opened(&of_part), opened(&others)), (0, 1), "{of_part:?}");
        assert_eq!(looked_at.len(), WINDOWS);
        let (one, others, looked_at) = run(1, part);
        assert_eq!((opened(&one), others.len()), (1, 0), "{others:?}");
        assert_eq!(looked_at, [7]);
        // what the station had sent when the stream ended
        assert!(one.iter().any(|e| e.contains("CQ TEST DE SP9")), "{one:?}");
        // decoders for all: the same events with the whole band as with the part alone
        let (of_part, others, _) = run(8, Vec::new());
        assert_eq!(opened(&others), 3, "{others:?}");
        assert_eq!(of_part, one);
    }

    /// What a window owns when only parts of the band are looked at.
    #[test]
    fn a_window_owns_the_piece_of_the_part_in_it() {
        let own = |parts: &[(f64, f64)], center| owned_part(parts, center, 96_000.0).unwrap();
        assert_eq!(own(&[], 7.0e6), Some((-96_000.0, 96_000.0)));
        let cw = [(7_000_000.0, 7_040_000.0), (10_100_000.0, 10_130_000.0)];
        assert_eq!(own(&cw, 7_010_000.0), Some((-10_000.0, 30_000.0)));
        // a border of windows inside the part: each owns its side
        assert_eq!(own(&cw, 6_924_000.0), Some((76_000.0, 96_000.0)));
        assert_eq!(own(&cw, 7_116_000.0), Some((-96_000.0, -76_000.0)));
        // no part here; one that only touches the border is none
        assert_eq!(own(&cw, 8.0e6), None);
        assert_eq!(own(&cw, 7_136_000.0), None);
        let two = [(7_000_000.0, 7_010_000.0), (7_030_000.0, 7_040_000.0)];
        assert!(owned_part(&two, 7_010_000.0, 96_000.0).is_err());
        assert!(owned_part(&two, 6_924_000.0, 96_000.0).is_ok());
    }

    /// With a stride of 2 the odd windows are not looked at, whatever the parts: two of them may lie around the centre of one.
    #[test]
    fn a_stride_of_2_leaves_the_odd_windows_out() {
        let model = model();
        let mut cfg = SkimConfig::new(7_100_000.0);
        (cfg.stride, cfg.max_tracks) = (2, 0);
        let odd = cfg.center_hz + channel_offset_hz(3);
        let two = vec![
            (odd - 60_000.0, odd - 50_000.0),
            (odd + 50_000.0, odd + 60_000.0),
        ];
        for (parts, want) in [
            (Vec::new(), (0..WINDOWS).step_by(2).collect::<Vec<_>>()),
            (two.clone(), vec![2, 4]),
        ] {
            cfg.parts = parts;
            let mut sk = SkimmerBand::new(cfg.clone(), model.clone(), false).unwrap();
            let mut ev = Vec::new();
            sk.push_band(&vec![Complex32::new(0.0, 0.0); 3 * BLOCK], &mut ev)
                .unwrap();
            let got: Vec<usize> = (0..WINDOWS)
                .filter(|&k| sk.windows[k].time_s() > 0.0)
                .collect();
            assert_eq!(got, want);
        }
        cfg.stride = 1;
        cfg.parts = two;
        assert!(SkimmerBand::new(cfg, model, false).is_err());
    }

    /// The delay of a receiver that waits for nobody, on steps with known times.
    #[test]
    fn the_lag_is_counted_from_the_moment_a_block_comes() {
        let took = |steps: &[f64]| BlockTimes {
            steps: steps.to_vec(),
        };
        // a long step is worked off by the quick ones after it
        let d = took(&[0.05, 0.35, 0.05, 0.05, 0.05, 0.05, 0.05]).delay();
        assert!(
            (d.worst_s - 0.35).abs() < 1e-9 && (d.last_s - 0.1).abs() < 1e-9,
            "{d:?}"
        );
        assert!((d.settled_s - 0.5).abs() < 1e-9, "{d:?}");
        // steps longer than the block fall behind for good
        let d = took(&[0.15; 10]).delay();
        assert!((d.worst_s - d.last_s).abs() < 1e-9 && (d.last_s - 0.6).abs() < 1e-9);
        assert!((d.settled_s - 1.0).abs() < 1e-9);
        assert_eq!(took(&[0.15; 10]).sustained(), None);
        // the first 4 s do not count
        let long: Vec<f64> = (0..60).map(|i| if i < 40 { 0.3 } else { 0.05 }).collect();
        assert!((took(&long).sustained().unwrap() - 0.5).abs() < 1e-9);
        let none = took(&[]).delay();
        assert!(none.worst_s == 0.0 && none.last_s == 0.0 && none.settled_s == 0.0);
    }
}
