//! Skimmer of a whole RX888 band (T44.18, M44): real `i16` samples at 61.44 MS/s, or complex samples at 6.144 MS/s, are split into
//! 32 overlapping windows of 384 kS/s (a polyphase filter bank, 192 kHz apart), each decoded by a [`LiveBand`], and all of them
//! share **one budget of decoders** ([`MAX_TRACKS`], the number measured in T44.17: 226 tracks fit in 3 of 4 cores).
//! The strongest tracks of the whole band keep their decoders; a weaker track waits or is shed.
//!
//! Windows overlap by a half, so a station near the edge of one window is in the middle of its neighbour; each window owns the
//! 192 kHz around its centre ([`OWN_HALF_HZ`]) and ignores the rest, so a station is decoded once. The first block of every
//! window is decided at the block (0.1 s) borders, whatever the size of the pieces the caller pushes, so the output does not depend
//! on how the input is cut nor on the number of worker threads.
//!
//! The work is a pipeline: the calling thread converts and filters block `n + 1` while the workers decode block `n`; the
//! output is therefore one block (0.1 s) late.
//! Compiled only with the cargo feature `skimmer` (off by default;  decision 2026-12-11: it needs a machine with more than 4
//! cores, `docs/results/t4418-skimmer-rdzen.md`); no program uses it.
//! Not here (later tasks): the source (RX888 driver), spots, the window of the program, RTTY.

use crate::error::IqError;
use crate::live::{Frame, LiveBand, LiveConfig, LiveEvent};
use crate::trackdec::TrackContext;
use cw_decode::Model;
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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
/// A decoded track keeps its place against a newcomer that is not stronger by this much (dB), like [`crate::live::SHED_MARGIN_DB`].
pub const KEEP_MARGIN_DB: f64 = crate::live::SHED_MARGIN_DB;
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
    table: Vec<(f32, f32)>,
    phase: u32,
    step: u32,
    /// The mixed samples waiting for the filter, split by their position modulo [`ADC_DECIM`] (polyphase): sample `10 m + p` of
    /// the buffer is `br[p * ADC_ROW + m]` (real part) and `bi[..]` (imaginary part). The buffer always starts at an output
    /// position, so output `a` reads row `j % 10`, column `a + j / 10` for tap `j`, and [`ADC_LANES`] consecutive outputs read
    /// consecutive samples of a row (the loop over them vectorises).
    br: Vec<f32>,
    bi: Vec<f32>,
    /// Samples in the buffer.
    fill: usize,
}

/// Outputs of the ADC stage computed together; each keeps its own sum in the order of the taps, so the bits do not depend on it.
const ADC_LANES: usize = 16;
/// Length of a row of the polyphase buffer: the samples of one chunk plus those left over from the chunk before.
const ADC_ROW: usize = (ADC_CHUNK + ADC_TAPS) / ADC_DECIM + 1;

impl AdcStage {
    /// A stage for the band centred on `mix_hz` (0 < `mix_hz` < half of [`ADC_RATE`]).
    pub fn new(mix_hz: f64) -> Result<AdcStage, IqError> {
        if !(0.0..f64::from(ADC_RATE) / 2.0).contains(&mix_hz) {
            return Err(IqError::Invalid(format!("mixing frequency {mix_hz} Hz")));
        }
        let table = (0..4096)
            .map(|i| {
                let a = 2.0 * PI * f64::from(i) / 4096.0;
                (a.cos() as f32, -a.sin() as f32)
            })
            .collect();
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

    /// Converts `input` and appends the complex samples that are ready to `out` (the rest waits for the next call).
    pub fn process(&mut self, input: &[i16], out: &mut Vec<Complex32>) {
        for chunk in input.chunks(ADC_CHUNK) {
            let (mut p, mut m) = (self.fill % ADC_DECIM, self.fill / ADC_DECIM);
            for &s in chunk {
                let (c, sn) = self.table[(self.phase >> 20) as usize];
                self.phase = self.phase.wrapping_add(self.step);
                let v = f32::from(s) * (1.0 / 32768.0);
                let k = p * ADC_ROW + m;
                self.br[k] = v * c;
                self.bi[k] = v * sn;
                p += 1;
                if p == ADC_DECIM {
                    p = 0;
                    m += 1;
                }
            }
            self.fill += chunk.len();
            if self.fill < ADC_TAPS {
                continue;
            }
            let n_out = (self.fill - ADC_TAPS) / ADC_DECIM + 1;
            out.reserve(n_out);
            let mut a = 0usize;
            while a + ADC_LANES <= n_out {
                self.lanes(a, out);
                a += ADC_LANES;
            }
            while a < n_out {
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (j, h) in self.h.iter().enumerate() {
                    let k = (j % ADC_DECIM) * ADC_ROW + a + j / ADC_DECIM;
                    re += h * self.br[k];
                    im += h * self.bi[k];
                }
                out.push(Complex32::new(re, im));
                a += 1;
            }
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

    /// Outputs `a .. a + ADC_LANES` (each the same sum, in the same order, as one output alone).
    fn lanes(&self, a: usize, out: &mut Vec<Complex32>) {
        let mut re = [0.0f32; ADC_LANES];
        let mut im = [0.0f32; ADC_LANES];
        for (q, hq) in self.h.chunks_exact(ADC_DECIM).enumerate() {
            for (p, h) in hq.iter().enumerate() {
                let at = p * ADC_ROW + a + q;
                let (xr, xi) = (&self.br[at..at + ADC_LANES], &self.bi[at..at + ADC_LANES]);
                for ((r, i), (x, y)) in re.iter_mut().zip(im.iter_mut()).zip(xr.iter().zip(xi)) {
                    *r += h * x;
                    *i += h * y;
                }
            }
        }
        out.extend(re.iter().zip(&im).map(|(&r, &i)| Complex32::new(r, i)));
    }
}

/// A polyphase filter bank of [`WINDOWS`] channels with an output every [`STEP`] input samples (twice oversampled): channel `k` is the band
/// centred on [`channel_offset_hz`]`(k)`, shifted to baseband, at [`WINDOW_RATE`].
pub struct Channelizer {
    h: Vec<f32>,
    hist: Vec<Complex32>,
    ifft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    parity: bool,
    z: Vec<Complex32>,
}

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
        let len = WINDOWS * BANK_TAPS_PER_BRANCH;
        let fc = (f64::from(WINDOW_RATE) / 2.0) / f64::from(BAND_RATE);
        let ifft = FftPlanner::new().plan_fft_inverse(WINDOWS);
        let scratch = vec![Complex32::new(0.0, 0.0); ifft.get_inplace_scratch_len()];
        Channelizer {
            h: kaiser_lowpass(len, fc, 6.8),
            hist: vec![Complex32::new(0.0, 0.0); len],
            ifft,
            scratch,
            parity: false,
            z: vec![Complex32::new(0.0, 0.0); WINDOWS],
        }
    }

    /// Takes [`STEP`] new samples and gives one frame per channel.
    pub fn block(&mut self, x: &[Complex32], out: &mut [Complex32]) {
        let n = self.hist.len();
        self.hist.copy_within(STEP.., 0);
        self.hist[n - STEP..].copy_from_slice(x);
        for (r, z) in self.z.iter_mut().enumerate() {
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for q in 0..BANK_TAPS_PER_BRANCH {
                let s = self.hist[n - 1 - r - q * WINDOWS];
                let c = self.h[r + q * WINDOWS];
                re += c * s.re;
                im += c * s.im;
            }
            *z = Complex32::new(re, im);
        }
        self.ifft
            .process_with_scratch(&mut self.z, &mut self.scratch);
        // the shift by k·fs/M over STEP = M/2 samples is a factor (-1)^k per output
        for (k, o) in out.iter_mut().enumerate().take(WINDOWS) {
            *o = if self.parity && k % 2 == 1 {
                -self.z[k]
            } else {
                self.z[k]
            };
        }
        self.parity = !self.parity;
    }
}

/// Settings of [`SkimmerBand`].
#[derive(Clone)]
pub struct SkimConfig {
    /// Centre frequency of the band, Hz.
    pub center_hz: f64,
    /// Budget of decoders of the whole band ([`MAX_TRACKS`]).
    pub max_tracks: usize,
    /// Worker threads that decode the windows (the calling thread filters the next block meanwhile).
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
        }
    }
}

/// An event of one window.
#[derive(Clone, Debug)]
pub struct SkimEvent {
    /// Number of the window (channel), 0..[`WINDOWS`].
    pub window: usize,
    /// What the window reported (tracks are numbered per window).
    pub event: LiveEvent,
}

/// The decoder of the whole band.
pub struct SkimmerBand {
    cfg: SkimConfig,
    adc: Option<AdcStage>,
    bank: Channelizer,
    windows: Vec<LiveBand>,
    pending: Vec<Complex32>,
    pending_w: Vec<Vec<Frame>>,
    ready: Vec<Vec<Frame>>,
    max_active: usize,
}

/// One window of a step: the band, the frames to decode, where its events go.
type Job<'a> = (&'a mut LiveBand, &'a Vec<Frame>, &'a mut Vec<LiveEvent>);

/// What a step takes: complex samples of the band to filter, or frames already split into windows.
enum Input<'a> {
    Band(&'a [Complex32]),
    Windows(Vec<Vec<Frame>>),
}

fn outputs_of(bank: &mut Channelizer, block: &[Complex32], next: &mut [Vec<Frame>], frames: usize) {
    let mut o = [Complex32::new(0.0, 0.0); WINDOWS];
    for f in 0..frames {
        bank.block(&block[f * STEP..(f + 1) * STEP], &mut o);
        for (w, v) in next.iter_mut().zip(o.iter()) {
            w.push((v.re, v.im));
        }
    }
}

impl SkimmerBand {
    /// A skimmer for the band centred on `cfg.center_hz`; `adc` selects the input of [`SkimmerBand::push_adc`].
    pub fn new(cfg: SkimConfig, model: Arc<Model>, adc: bool) -> Result<SkimmerBand, IqError> {
        let mut windows = Vec::with_capacity(WINDOWS);
        for k in 0..WINDOWS {
            let mut lc = LiveConfig::new(WINDOW_RATE, Some(cfg.center_hz + channel_offset_hz(k)));
            lc.max_tracks = 0;
            lc.min_snr_db = cfg.min_snr_db;
            lc.context = cfg.context.clone();
            lc.rtty = cfg.rtty;
            let own = if cfg.stride == 2 {
                STRIDE2_OWN_HALF_HZ
            } else {
                OWN_HALF_HZ
            };
            lc.own_bb_hz = Some((-own, own));
            windows.push(LiveBand::new(lc, model.clone())?);
        }
        Ok(SkimmerBand {
            adc: if adc {
                Some(AdcStage::new(cfg.center_hz)?)
            } else {
                None
            },
            cfg,
            bank: Channelizer::new(),
            windows,
            pending: Vec::new(),
            pending_w: vec![Vec::new(); WINDOWS],
            ready: vec![Vec::new(); WINDOWS],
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

    /// Real `i16` samples of the ADC at [`ADC_RATE`]; fails when the skimmer was made without the ADC stage.
    pub fn push_adc(&mut self, samples: &[i16], out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        let Some(adc) = self.adc.as_mut() else {
            return Err(IqError::Invalid("the skimmer has no ADC stage".into()));
        };
        let mut c = Vec::new();
        adc.process(samples, &mut c);
        self.push_band(&c, out)
    }

    /// Complex samples of the band at [`BAND_RATE`].
    pub fn push_band(&mut self, x: &[Complex32], out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        self.pending.extend_from_slice(x);
        // the blocks are taken by position and the buffer is shortened once: draining block by block would move the rest of a
        // long input again for every block
        let mut at = 0usize;
        let mut res = Ok(());
        while self.pending.len() - at >= BLOCK {
            let block = self.pending[at..at + BLOCK].to_vec();
            at += BLOCK;
            res = self.step(Input::Band(&block), out);
            if res.is_err() {
                break;
            }
        }
        self.pending.drain(..at);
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
                res = self.step(Input::Windows(block), out);
                if res.is_err() {
                    break;
                }
            }
            for (p, f) in self.pending_w.iter_mut().zip(frames) {
                p.extend_from_slice(&f[at..]);
            }
            return res;
        }
        for (p, f) in self.pending_w.iter_mut().zip(frames) {
            p.extend_from_slice(f);
        }
        // as in `push_band`: blocks by position, the buffers are shortened once
        let mut at = 0usize;
        let mut res = Ok(());
        while self.pending_w[0].len() - at >= FRAMES_PER_BLOCK {
            let block: Vec<Vec<Frame>> = self
                .pending_w
                .iter()
                .map(|p| p[at..at + FRAMES_PER_BLOCK].to_vec())
                .collect();
            at += FRAMES_PER_BLOCK;
            res = self.step(Input::Windows(block), out);
            if res.is_err() {
                break;
            }
        }
        for p in &mut self.pending_w {
            p.drain(..at);
        }
        res
    }

    /// Shares the budget, decodes the frames `ready` from the block before while the calling thread filters `block`.
    fn step(&mut self, input: Input<'_>, out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        let mut per: Vec<Vec<LiveEvent>> = vec![Vec::new(); WINDOWS];
        self.share_budget(&mut per)?;
        self.max_active = self.max_active.max(self.active_tracks());
        let ready = std::mem::take(&mut self.ready);
        let (mut next, band): (Vec<Vec<Frame>>, Option<&[Complex32]>) = match input {
            Input::Windows(w) => (w, None),
            Input::Band(b) => (
                (0..WINDOWS)
                    .map(|_| Vec::with_capacity(FRAMES_PER_BLOCK))
                    .collect(),
                Some(b),
            ),
        };
        let jobs: Vec<Mutex<Job<'_>>> = self
            .windows
            .iter_mut()
            .zip(ready.iter())
            .zip(per.iter_mut())
            .map(|((w, r), p)| Mutex::new((w, r, p)))
            .collect();
        let at = AtomicUsize::new(0);
        let failed: Mutex<Option<IqError>> = Mutex::new(None);
        let bank = &mut self.bank;
        std::thread::scope(|s| {
            for _ in 0..self.cfg.workers.max(1) {
                s.spawn(|| loop {
                    let i = at.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    let Ok(mut g) = job.lock() else { break };
                    let (w, r, p) = &mut *g;
                    if r.is_empty() {
                        continue;
                    }
                    if let Err(e) = w.push(r, p) {
                        if let Ok(mut f) = failed.lock() {
                            f.get_or_insert(e);
                        }
                    }
                });
            }
            if let Some(block) = band {
                outputs_of(bank, block, &mut next, block.len() / STEP);
            }
        });
        drop(jobs);
        if self.cfg.stride == 2 {
            for (k, w) in next.iter_mut().enumerate() {
                if k % 2 == 1 {
                    w.clear();
                }
            }
        }
        self.ready = next;
        if let Ok(mut f) = failed.lock() {
            if let Some(e) = f.take() {
                return Err(e);
            }
        }
        for (k, evs) in per.into_iter().enumerate() {
            out.extend(evs.into_iter().map(|event| SkimEvent { window: k, event }));
        }
        Ok(())
    }

    /// Decides which tracks keep a decoder: the strongest `max_tracks` of the whole band; a track that has one keeps it unless
    /// a newcomer is stronger by [`KEEP_MARGIN_DB`].
    fn share_budget(&mut self, per: &mut [Vec<LiveEvent>]) -> Result<(), IqError> {
        let mut all: Vec<(f64, usize, u32)> = Vec::new();
        for (k, w) in self.windows.iter_mut().enumerate() {
            for (id, snr, active) in w.track_snrs() {
                let score = if active { snr + KEEP_MARGIN_DB } else { snr };
                all.push((score, k, id));
            }
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut cap = [0usize; WINDOWS];
        for (_, k, _) in all.iter().take(self.cfg.max_tracks) {
            cap[*k] += 1;
        }
        for (k, w) in self.windows.iter_mut().enumerate() {
            w.set_max_tracks(cap[k]);
            w.shed_to(cap[k], &mut per[k])?;
        }
        Ok(())
    }

    /// The stream ended: the last frames are decoded and every track is closed.
    pub fn finish(&mut self, out: &mut Vec<SkimEvent>) -> Result<(), IqError> {
        let rest = std::mem::take(&mut self.pending);
        let rest_w: Vec<Vec<Frame>> =
            std::mem::replace(&mut self.pending_w, vec![Vec::new(); WINDOWS]);
        if rest_w[0].is_empty() {
            self.step(Input::Band(&rest), out)?;
        } else {
            self.step(Input::Windows(rest_w), out)?;
        }
        // decode what the last step prepared
        self.step(Input::Band(&[]), out)?;
        let mut per: Vec<Vec<LiveEvent>> = vec![Vec::new(); WINDOWS];
        for (w, p) in self.windows.iter_mut().zip(per.iter_mut()) {
            w.finish(p)?;
        }
        for (k, evs) in per.into_iter().enumerate() {
            out.extend(evs.into_iter().map(|event| SkimEvent { window: k, event }));
        }
        Ok(())
    }
}
