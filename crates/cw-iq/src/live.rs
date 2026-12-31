//! Mode "Band" (T44.6, M44): the wide spectrum, the track detector and one decoder per track on a *live* stream of IQ frames.
//! The file path ([`crate::job::IqJob`]) scans a whole file and then decodes the tracks it found; here a track is decoded as soon
//! as it has [`MIN_HITS`] hits, from [`WINDOW_BEFORE_S`] before its first hit (the IQ history is kept for that), and it ends
//! [`WINDOW_AFTER_S`] after its last hit, exactly the window the file path takes, with the same converter, decoder and
//! transmission splitting ([`Work`]). So a transmission is the same text in both paths, up to the level (the gain is the
//! running level of the first minute instead of the level of the file) and the tone: here the median of the hits so far, from which the
//! decoder follows the station by the present tone (T70.6) in segments of [`LiveConfig::segment_s`]; there the median of all hits.
//!
//! Everything runs in the caller's thread, in `push`; the output depends only on the frames (not on how they are cut into
//! calls) except the order in which events of different tracks are returned. At most `max_tracks` tracks are decoded at once;
//! a stronger newcomer (by [`SHED_MARGIN_DB`]) replaces the weakest. A gap or a retune ends all tracks and restarts the
//! detector.
//!
//! A step has two parts (T44.30): the band decides what happens to its tracks ([`Plan`]) and the tracks are then decoded, each on
//! its own ([`crate::trackjob`]). `push` does both; the skimmer gives the second part of all its bands to its threads.

use crate::ddc::check_decoding_rate;
use crate::ddc::Ddc;
use crate::decode::{TrackEvent, TxLine, Work, MIN_HITS, WINDOW_AFTER_S, WINDOW_BEFORE_S};
use crate::detect::{has_moved, WideDetector, INSTANT_GATE_DB};
use crate::error::IqError;
use crate::history::{History, BLOCK};
use crate::listen::{Agc, DEFAULT_PITCH_HZ, DEFAULT_WIDTH_HZ};
use crate::rttyband::{Note, RttyBand};
use crate::spectrum::{WideSpectrum, USABLE_FRACTION};
use crate::stats::normalization_gain;
use crate::trackdec::{AfcRange, TrackContext};
use crate::trackjob::{Active, Common, End, Plan, Tools, TrackJob};
use cw_decode::Model;
use cw_engine::EngineEvent;
use std::collections::BTreeMap;
use std::sync::Arc;

/// One IQ frame (I, Q).
pub type Frame = (f32, f32);

/// Frequency hits retained per track during continuous reception. The median remains exact until the first compaction.
pub const CONTINUOUS_HITS_KEPT: usize = 4096;

/// A newcomer replaces the weakest decoded track only when it is this much stronger (dB of mean peak-to-floor ratio).
pub const SHED_MARGIN_DB: f64 = 3.0;
/// A track within this many Hz of a wanted frequency ([`LiveBand::set_wanted`]) gets a decoder before the others.
pub const WANTED_HZ: f64 = 300.0;
/// What a wanted track is ahead of the others when the decoders are given out (dB, more than any level).
const WANTED_BONUS_DB: f64 = 1000.0;
/// The gain is set from the running level of the first this many seconds after a (re)start, like the file path's first minute.
pub const LEVEL_SECONDS: f64 = 60.0;
/// Decoders are opened once the level is known from at least this many seconds of the stream.
pub const LEVEL_MIN_SECONDS: f64 = 1.0;
/// A track is decoded in segments of about this many seconds (cut on an aligned frame number, so it does not depend on the
/// cut of the input); a new decoder starts at each cut.
pub const MAX_SEGMENT_S: f64 = 300.0;
/// The most columns of a row of the picture ([`LiveConfig::row_hz`]); the bins of the spectrum are pooled (maximum) by a power of two
/// until the row fits.
pub const ROW_MAX_COLUMNS: usize = 2048;
/// The tracks tell each other about every so many seconds what callsigns they have heard ([`TrackContext::share_heard`]).
const SHARE_S: f64 = 2.0;
/// Audio of a listener that nobody takes is cut to this many samples (2 s at 8 kHz): the oldest goes.
const LISTEN_BACKLOG: usize = 16_000;
/// Frames fed to a decoder in one piece (and of a block of the history).
const FEED_CHUNK: u64 = BLOCK;

/// How a track ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// The detector closed it (no hits for a while); the transmissions are complete.
    Ended,
    /// A stronger newcomer took its place.
    Shed,
    /// Frames were lost.
    Gap,
    /// The centre frequency changed.
    Retune,
    /// The stream ended ([`LiveBand::finish`]).
    Finish,
    /// A CW track under the tones of an RTTY pair ([`LiveConfig::rtty`]); the RTTY signal has it.
    Rtty,
    /// The track went on, but its decoder was ended after [`MAX_SEGMENT_S`] and started anew (the memory of a decoder grows
    /// with the length of its track); the next `Closed` of the same track number continues it.
    Segment,
}

/// What [`LiveBand`] reports.
#[derive(Clone, Debug)]
pub enum LiveEvent {
    /// A track is being decoded now.
    Opened {
        /// Track number (unique over the life of the object).
        track: u32,
        /// Baseband frequency, Hz.
        bb_hz: f64,
        /// Radio frequency, Hz, when the centre is known.
        rf_hz: Option<f64>,
        /// Time of its first hit, seconds of the stream.
        t_first: f64,
        /// Mean peak-to-floor ratio so far, dB.
        snr_db: f64,
    },
    /// The baud rate of an RTTY track was chosen ([`LiveConfig::rtty`]; the track was announced by `Opened`, its text comes as characters).
    RttyInfo {
        /// Track number.
        track: u32,
        /// Distance of the tones, Hz.
        shift_hz: f64,
        /// Baud rate.
        baud: f64,
    },
    /// The station of a decoded CW track is at another tone now (T70.6): it drifts, or the radio was tuned a little. The track, its text and
    /// its decoder go on. Reported when it is more than [`crate::detect::TONE_MOVE_HZ`] from the tone reported last, and
    /// at the end of a segment ([`LiveConfig::segment_s`]) however near it is.
    Moved {
        /// Track number.
        track: u32,
        /// Time, seconds of the stream.
        at_s: f64,
        /// The new baseband frequency, Hz.
        bb_hz: f64,
        /// The new radio frequency, Hz, when the centre is known.
        rf_hz: Option<f64>,
    },
    /// An engine event of a decoded track (characters, revisions, callsign candidates), in stream time.
    Engine(TrackEvent),
    /// A track ended; `tx` are its transmissions (the same lines as the file path writes).
    Closed {
        /// Track number.
        track: u32,
        /// Why it ended.
        reason: CloseReason,
        /// Transmissions of the track.
        tx: Vec<TxLine>,
    },
    /// A track has enough hits but no decoder is free and it is not stronger than the weakest by [`SHED_MARGIN_DB`] (in the skimmer
    /// also: it would have lost its decoder to a stronger one in the step that gave it one).
    Skipped {
        /// Track number.
        track: u32,
        /// Baseband frequency, Hz.
        bb_hz: f64,
        /// Mean peak-to-floor ratio, dB.
        snr_db: f64,
    },
    /// Frames were lost (all tracks ended, the detector restarted).
    Gap {
        /// Time of the gap, seconds of the stream.
        at_s: f64,
        /// Number of frames lost when known.
        lost: Option<u64>,
    },
    /// The centre frequency changed (all tracks ended, the detector restarted).
    Retune {
        /// Time, seconds of the stream.
        at_s: f64,
        /// New centre, Hz.
        center_hz: f64,
    },
}

/// One row of the picture of the band (T44.11): the strongest spectrum row of a group, in dB, columns from the lowest baseband
/// frequency up ([`LiveBand::row_geometry`]).
#[derive(Clone, Debug, PartialEq)]
pub struct WaterRow {
    /// Seconds of the stream at the middle of the last spectrum row of the group.
    pub t_s: f64,
    /// The centre frequency the row is on, Hz, when it is known: a new value starts a new picture.
    pub center_hz: Option<f64>,
    /// Power per column, dB (re 1 for a full-scale tone: `10·log10` of the power the spectrum reports).
    pub db: Vec<f32>,
    /// The same row with every bin of the spectrum, when [`LiveConfig::row_bins`] asks for it.
    pub bins: Option<BinRow>,
}

/// Every bin of the spectrum in a row of the picture (FUNC8.4): the strongest of the group, one byte a bin. Bin `j` is at the baseband frequency
/// `(j − n/2) · fs/n`, `n` the number of bins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BinRow {
    /// The level of the byte 255, dB: the strongest bin of the row, rounded up to half a decibel.
    pub top_db: f32,
    /// The levels, [`BIN_STEP_DB`] a step; 0 is 127.5 dB below the top or anything lower.
    pub levels: Vec<u8>,
}

/// One step of a level of [`BinRow`], dB.
pub const BIN_STEP_DB: f32 = 0.5;

impl BinRow {
    /// The row of the powers `p`.
    fn of(p: &[f32]) -> BinRow {
        // sixteen at a time, for the vector unit
        let mut lanes = [0.0f32; 16];
        let (blocks, rest) = p.as_chunks::<16>();
        for b in blocks {
            for (m, &v) in lanes.iter_mut().zip(b) {
                *m = if v > *m { v } else { *m };
            }
        }
        let most = lanes.iter().chain(rest).copied().fold(0.0f32, f32::max);
        let top_db = (10.0 * most.max(1e-20).log10() / BIN_STEP_DB).ceil() * BIN_STEP_DB;
        // `+ 0.5`: the nearest step
        let zero = 255.5 - top_db / BIN_STEP_DB;
        let levels = p
            .iter()
            .map(|&p| (fast_db(p) / BIN_STEP_DB + zero).clamp(0.0, 255.0) as u8)
            .collect();
        BinRow { top_db, levels }
    }

    /// The level of a byte of the row, dB.
    pub fn db(&self, level: u8) -> f32 {
        self.top_db - BIN_STEP_DB * f32::from(255 - level)
    }
}

/// `10·log10(p)` to a thousandth of a decibel, for 65 536 bins ten times a second: without a call, so that the compiler can use the vector unit.
fn fast_db(p: f32) -> f32 {
    let bits = p.max(1e-30).to_bits();
    let exponent = (bits >> 23) as i32 - 127;
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000) - 1.0;
    // log2(1 + m) on 0..1, exact at both ends
    let log2 = m * (LOG2[0] + m * (LOG2[1] + m * (LOG2[2] + m * (LOG2[3] + m * LOG2[4]))));
    std::f32::consts::LOG10_2 * 10.0 * (exponent as f32 + log2)
}

/// The polynomial of [`fast_db`], less than 0.001 dB off.
const LOG2: [f32; 5] = [1.441_917, -0.7090964, 0.415_606, -0.1935756, 0.0451490];

/// Mean power of the usable part of the band over [`LiveConfig::mean_s`] seconds, in columns about [`MEAN_COLUMN_HZ`] wide (FUNC4.3): unlike
/// [`WaterRow`], which has the strongest row of a group, it tells noise from a weak signal.
#[derive(Clone, Debug, PartialEq)]
pub struct MeanRow {
    /// Seconds of the stream it covers.
    pub dt_s: f64,
    /// The baseband frequency of the middle of the first column, Hz.
    pub first_bb_hz: f64,
    /// The width of a column, Hz.
    pub col_hz: f64,
    /// The centre frequency the row is on, Hz, when it is known.
    pub center_hz: Option<f64>,
    /// Power per column, dB.
    pub db: Vec<f32>,
}

/// Target width of the columns of [`MeanRow`], Hz.
pub const MEAN_COLUMN_HZ: f64 = 40.0;

/// Settings of [`LiveBand`].
#[derive(Clone)]
pub struct LiveConfig {
    /// Frames per second (a multiple of 4000 from 16 000 to 384 000, as the converter needs).
    pub sample_rate: u32,
    /// Centre frequency of the stream, Hz, when known.
    pub center_hz: Option<f64>,
    /// Most tracks decoded at once.
    pub max_tracks: usize,
    /// Seconds of IQ kept for catching up; must exceed [`WINDOW_BEFORE_S`] plus the time to [`MIN_HITS`] hits plus the longest
    /// pause of a track the detector still keeps (15 s).
    pub history_s: f64,
    /// Context (language model and the like) for the decoders, as for the file path.
    pub context: Option<Arc<TrackContext>>,
    /// Tracks with a lower best SNR are not decoded.
    pub min_snr_db: Option<f64>,
    /// Length of a decoder's segment of a track, seconds ([`MAX_SEGMENT_S`] by default).
    pub segment_s: f64,
    /// Baseband interval `[lo, hi)` (Hz) this band owns: a track whose tone lies outside is neither decoded nor
    /// reported (a neighbouring, overlapping band owns it). `None` = the whole usable band (the default).
    pub own_bb_hz: Option<(f64, f64)>,
    /// Rows of the picture per second (0 = none): the strongest of the spectrum rows of each `1/row_hz` seconds, cut on the frame
    /// number, so the rows do not depend on the cut of the input.
    pub row_hz: f64,
    /// The rows of the picture have every bin of the spectrum too ([`WaterRow::bins`]); `false` by default, for a window that can be zoomed.
    pub row_bins: bool,
    /// Seconds of a [`MeanRow`] (0 = none, the default).
    pub mean_s: f64,
    /// Look for RTTY signals too (T44.19): pairs of tones 170 Hz apart in the spectrum are decoded as RTTY and CW detections on
    /// them are left out. `false` = the band is exactly what it was without this option.
    pub rtty: bool,
    /// Decode RTTY exclusively, with the larger pair detector used for contest reception.
    pub rtty_only: bool,
    /// Most hits kept per track for its median frequency ([`WideDetector::limit_hits_kept`]); `None` = all (the default), which
    /// grows by about 110 KB an hour for a signal that never ends.
    pub hits_kept: Option<usize>,
    /// How far the AFC of a track may go from the tone at which the detector hears its station now (T70.6). Without a limit
    /// (`AfcRange(None)`) the band does what it did before: the AFC follows by itself, no [`LiveEvent::Moved`] is reported and a track
    /// keeps the frequency it was opened at.
    pub afc: AfcRange,
    /// The instantaneous gate of the detector, dB ([`INSTANT_GATE_DB`]).
    pub gate_db: f64,
}

impl LiveConfig {
    /// The defaults of the product: 32 tracks, 20 s of history, no context.
    pub fn new(sample_rate: u32, center_hz: Option<f64>) -> Self {
        LiveConfig {
            sample_rate,
            center_hz,
            max_tracks: 32,
            history_s: 20.0,
            context: None,
            min_snr_db: None,
            segment_s: MAX_SEGMENT_S,
            own_bb_hz: None,
            row_hz: 0.0,
            row_bins: false,
            mean_s: 0.0,
            rtty: false,
            rtty_only: false,
            hits_kept: None,
            afc: AfcRange::default(),
            gate_db: INSTANT_GATE_DB,
        }
    }
}

enum Seen {
    Active,
    Skipped,
}

enum Decision {
    Open {
        id: u32,
        f0: u64,
        bb_hz: f64,
        snr: f64,
        t_first: f64,
        gain: f64,
        /// Reported before, as skipped or by the end of an earlier decoder.
        was_skipped: bool,
    },
    Move {
        id: u32,
        bb_hz: f64,
        at: u64,
    },
    Close {
        id: u32,
        reason: CloseReason,
        f1: Option<u64>,
        at: u64,
    },
    Skip {
        id: u32,
        bb_hz: f64,
        snr: f64,
    },
}

/// A signal of the band now, decoded or not ([`LiveBand::signals`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    /// Track number.
    pub track: u32,
    /// Baseband frequency, Hz.
    pub bb_hz: f64,
    /// A decoder is running on it.
    pub decoded: bool,
}

/// Whether a track at `bb_hz` is one of the wanted ones.
fn is_wanted(wanted: &[f64], bb_hz: f64) -> bool {
    wanted.iter().any(|w| (w - bb_hz).abs() <= WANTED_HZ)
}

/// The rank of a track when the decoders are given out: its level, with the wanted ones before all the others.
fn rank(wanted: &[f64], bb_hz: f64, snr: f64) -> f64 {
    if is_wanted(wanted, bb_hz) {
        snr + WANTED_BONUS_DB
    } else {
        snr
    }
}

/// The tone of a track without a decoder: the median of its hits (`median`), or where it is heard at `present` when it `waited` for a
/// decoder or lost one, or has moved away from the median.
fn tone_of(afc: AfcRange, waited: bool, median: f64, present: f64) -> f64 {
    if afc.0.is_some() && (waited || has_moved(median, present)) {
        present
    } else {
        median
    }
}

/// The live decoder of a band.
pub struct LiveBand {
    cfg: LiveConfig,
    /// Baseband frequencies whose tracks get a decoder first.
    wanted: Vec<f64>,
    common: Arc<Common>,
    fs: f64,
    spec: WideSpectrum,
    det: WideDetector,
    hist: History,
    total: u64,
    /// Power sums of the aligned blocks of the first minute since the (re)start (complete blocks only).
    blocks: Vec<(f64, u64)>,
    partial: (f64, u64),
    /// Index of the first aligned block that counts, and of the block `partial` belongs to.
    block_base: u64,
    block_now: u64,
    active: BTreeMap<u32, Box<Active>>,
    seen: BTreeMap<u32, Seen>,
    id_base: u32,
    max_id: u32,
    found: u64,
    tools: Tools,
    rows: Vec<WaterRow>,
    row_acc: Vec<f32>,
    /// The strongest power of each bin in the group, for [`LiveConfig::row_bins`].
    bin_acc: Vec<f32>,
    row_pool: usize,
    row_group: u64,
    means: Vec<MeanRow>,
    mean_acc: Vec<f64>,
    mean_n: u64,
    listen: Option<Listen>,
    listen_out: Vec<f32>,
    rtty: Option<RttyBand>,
}

/// The converter of the track being listened to.
struct Listen {
    bb_hz: f64,
    ddc: Ddc,
    agc: Agc,
}

fn new_detector(spec: &WideSpectrum, cfg: &LiveConfig) -> WideDetector {
    let fs = f64::from(cfg.sample_rate);
    let mut det = WideDetector::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs);
    det.set_instant_gate_db(cfg.gate_db);
    if let Some(n) = cfg.hits_kept {
        det.limit_hits_kept(n);
    }
    det
}

/// The gain of the file path's rule (level of the first minute) from the aligned blocks complete at frame `at`; `None` while
/// less than [`LEVEL_MIN_SECONDS`] of the stream is known.
fn gain_from(blocks: &[(f64, u64)], base: u64, at: u64, fs: f64) -> Option<f64> {
    let complete = ((at / FEED_CHUNK).saturating_sub(base)) as usize;
    let k = complete.min(blocks.len());
    let (sum, n) = blocks[..k]
        .iter()
        .fold((0.0, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
    if (n as f64) < LEVEL_MIN_SECONDS * fs {
        return None;
    }
    Some(normalization_gain(
        10.0 * (sum / n as f64).max(1e-12).log10(),
    ))
}

/// The first frame of a track first heard at `t_first` seconds, when the history holds it.
fn lead_start(t_first: f64, fs: f64) -> u64 {
    ((t_first - WINDOW_BEFORE_S).max(0.0) * fs).round() as u64
}

fn common_of(cfg: &LiveConfig, model: Option<Arc<Model>>) -> Arc<Common> {
    let segment = (cfg.segment_s * f64::from(cfg.sample_rate)) as u64 / FEED_CHUNK * FEED_CHUNK;
    Arc::new(Common {
        model,
        sample_rate: cfg.sample_rate,
        center_hz: cfg.center_hz,
        context: (cfg.context.as_ref()).map(|c| Arc::new(c.side_by_side().searched_in_place())),
        segment: segment.max(FEED_CHUNK),
        afc: cfg.afc,
    })
}

impl LiveBand {
    /// A decoder for a stream from frame 0. Fails when the rate cannot be converted or the model cannot be used.
    pub fn new(cfg: LiveConfig, model: Arc<Model>) -> Result<Self, IqError> {
        Self::with_model(cfg, Some(model))
    }

    /// Starts an RTTY-only band without loading a CW model.
    pub fn new_rtty(mut cfg: LiveConfig) -> Result<Self, IqError> {
        cfg.rtty_only = true;
        Self::with_model(cfg, None)
    }

    fn with_model(cfg: LiveConfig, model: Option<Arc<Model>>) -> Result<Self, IqError> {
        check_decoding_rate(cfg.sample_rate)?;
        let spec = WideSpectrum::new(cfg.sample_rate)?;
        Self::with_spectrum(cfg, model, spec)
    }

    /// Like [`LiveBand::new`] for a stream of the same sample rate as this one; the tables of the spectrum are shared.
    #[cfg(feature = "skimmer")]
    pub(crate) fn sibling(&self, cfg: LiveConfig) -> Result<Self, IqError> {
        let spec = self.spec.sibling();
        Self::with_spectrum(cfg, self.common.model.clone(), spec)
    }

    fn with_spectrum(
        cfg: LiveConfig,
        model: Option<Arc<Model>>,
        mut spec: WideSpectrum,
    ) -> Result<Self, IqError> {
        let fs = f64::from(cfg.sample_rate);
        spec.restart(0);
        let det = new_detector(&spec, &cfg);
        let mut pool = 1usize;
        while spec.n / pool > ROW_MAX_COLUMNS {
            pool *= 2;
        }
        let group = if cfg.row_hz > 0.0 {
            ((fs / spec.hop as f64 / cfg.row_hz).round() as u64).max(1)
        } else {
            1
        };
        let rtty = if cfg.rtty_only {
            Some(RttyBand::with_max_pairs(
                cfg.sample_rate,
                USABLE_FRACTION * fs,
                crate::capacity::Budget::band(8).max,
            )?)
        } else if cfg.rtty {
            Some(RttyBand::new(cfg.sample_rate, USABLE_FRACTION * fs)?)
        } else {
            None
        };
        Ok(LiveBand {
            common: common_of(&cfg, model),
            cfg,
            wanted: Vec::new(),
            fs,
            spec,
            det,
            hist: History::new(0),
            total: 0,
            blocks: Vec::new(),
            partial: (0.0, 0),
            block_base: 0,
            block_now: 0,
            active: BTreeMap::new(),
            seen: BTreeMap::new(),
            id_base: 0,
            max_id: 0,
            found: 0,
            tools: Tools::default(),
            rows: Vec::new(),
            row_acc: Vec::new(),
            bin_acc: Vec::new(),
            row_pool: pool,
            row_group: group,
            means: Vec::new(),
            mean_acc: Vec::new(),
            mean_n: 0,
            listen: None,
            listen_out: Vec::new(),
            rtty,
        })
    }

    /// Changes the most tracks decoded at once (T44.18: a skimmer shares one budget between many bands). Tracks already
    /// decoded stay until [`LiveBand::shed_to`] or the usual replacement by a stronger newcomer.
    pub fn set_max_tracks(&mut self, n: usize) {
        self.cfg.max_tracks = n;
    }

    /// The tracks that would be decoded here: `(track number, mean peak-to-floor ratio in dB, decoded now)` for every live
    /// track of the detector with enough hits, enough SNR and a frequency this band owns, sorted by track number.
    pub fn track_snrs(&mut self) -> Vec<(u32, f64, bool)> {
        let (min_snr, own, base) = (self.cfg.min_snr_db, self.cfg.own_bb_hz, self.id_base);
        let mut v = Vec::new();
        for (info, median, present) in self.det.live() {
            let bb = self.tone(self.id_base + info.id, median, present);
            if info.hits < MIN_HITS || min_snr.is_some_and(|m| info.snr_db_mean < m) {
                continue;
            }
            if own.is_some_and(|(lo, hi)| bb < lo || bb >= hi) {
                continue;
            }
            if self.rtty.as_ref().is_some_and(|r| r.covers(bb)) {
                continue;
            }
            let id = base + info.id;
            v.push((id, info.snr_db_mean, self.active.contains_key(&id)));
        }
        if let Some(r) = &self.rtty {
            for (id, snr, bb) in r.listing() {
                if own.is_some_and(|(lo, hi)| bb < lo || bb >= hi) {
                    continue;
                }
                v.push((id, snr, r.tracks.contains_key(&id)));
            }
        }
        v.sort_by_key(|t| t.0);
        v
    }

    /// The one tone of a track (`median` and `present` of the detector) by which it is judged and reported: that of its decoder, or
    /// [`tone_of`] without one.
    fn tone(&self, id: u32, median: f64, present: f64) -> f64 {
        let decoded = self.active.get(&id).map(|a| a.work.last_tone());
        let waited = matches!(self.seen.get(&id), Some(Seen::Skipped));
        decoded.unwrap_or_else(|| tone_of(self.cfg.afc, waited, median, present))
    }

    /// Sets the baseband frequencies whose tracks, CW or RTTY, get a decoder before the others and lose it after them (the multipliers
    /// of the spots, FUNC2.6; the station that is listened to in the program). A CW track counts by the tone of its decoder, an RTTY one
    /// by the middle of its pair. With an empty list, the default, the decoders go by the level alone. The caller sets them again after
    /// a retune.
    pub fn set_wanted(&mut self, bb_hz: Vec<f64>) {
        self.wanted = bb_hz;
    }

    /// Every signal the detector sees now, whatever its level, and whether it is decoded, sorted by track number.
    pub fn signals(&self) -> Vec<Signal> {
        let mut v: Vec<Signal> = self
            .det
            .live()
            .map(|(info, median, present)| {
                let track = self.id_base + info.id;
                (track, self.tone(track, median, present))
            })
            .filter(|(_, bb)| !self.rtty.as_ref().is_some_and(|r| r.covers(*bb)))
            .map(|(track, bb_hz)| Signal {
                track,
                bb_hz,
                decoded: self.active.contains_key(&track),
            })
            .collect();
        if let Some(r) = &self.rtty {
            v.extend(r.listing().into_iter().map(|(track, _, bb_hz)| Signal {
                track,
                bb_hz,
                decoded: r.tracks.contains_key(&track),
            }));
        }
        v.sort_by_key(|s| s.track);
        v
    }

    /// The baseband interval in which signals are looked for, Hz (the part this band owns).
    pub fn window_bb_hz(&self) -> (f64, f64) {
        let h = USABLE_FRACTION * self.fs;
        self.cfg
            .own_bb_hz
            .map_or((-h, h), |(lo, hi)| (lo.max(-h), hi.min(h)))
    }

    /// The weakest track decoded now, CW or RTTY: its number and its rank (its level, with the wanted ones before all the others).
    fn weakest(&self) -> Option<(u32, f64)> {
        let wanted = &self.wanted;
        self.active
            .iter()
            .map(|(&id, a)| (id, rank(wanted, a.work.last_tone(), a.snr)))
            .chain(self.rtty.iter().flat_map(|r| {
                r.tracks
                    .iter()
                    .map(|(&id, t)| (id, rank(wanted, t.bb_hz, t.snr)))
            }))
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
    }

    /// Ends the weakest decoded tracks (reason [`CloseReason::Shed`]) until at most `n` are decoded; the wanted ones
    /// ([`LiveBand::set_wanted`]) go last.
    pub fn shed_to(&mut self, n: usize, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let mut plan = Plan::default();
        self.plan_shed(n, &mut plan);
        self.carry_out(plan, out)
    }

    /// Plans what [`LiveBand::shed_to`] does.
    pub(crate) fn plan_shed(&mut self, n: usize, plan: &mut Plan) {
        while self.active_tracks() > n {
            let Some((id, _)) = self.weakest() else { break };
            if id >= crate::rttyband::RTTY_ID_BASE {
                self.rtty_close(id, CloseReason::Shed, self.total, plan);
                if self.cfg.rtty_only {
                    if let Some(r) = self.rtty.as_mut() {
                        r.queue_again(id, self.total);
                    }
                }
                continue;
            }
            let lasts = self.last_hits();
            let lim = self.limit_of(&lasts, id);
            self.seen.insert(id, Seen::Skipped);
            self.plan_close(id, CloseReason::Shed, Some(lim), self.total, plan);
        }
    }

    /// Seconds of the stream received so far.
    pub fn time_s(&self) -> f64 {
        self.total as f64 / self.fs
    }

    /// Number of tracks decoded now.
    pub fn active_tracks(&self) -> usize {
        self.active.len() + self.rtty.as_ref().map_or(0, |r| r.tracks.len())
    }

    /// Speed estimate of a CW track decoded now, WPM, as of its last character; `None` for a track without a decoder or
    /// without an estimate. Reading it changes nothing.
    pub fn track_wpm(&self, track: u32) -> Option<f64> {
        self.active.get(&track)?.work.dec.as_ref()?.last_wpm()
    }

    /// Number of tracks that reached [`MIN_HITS`] hits so far (decoded or not).
    pub fn found_tracks(&self) -> u64 {
        self.found
    }

    /// What the columns of a [`WaterRow`] are: `(lowest baseband frequency in Hz (the middle of its column), column width in Hz)`.
    pub fn row_geometry(&self) -> (f64, f64) {
        let w = self.spec.bin_hz() * self.row_pool as f64;
        let lo =
            -(self.spec.n as f64 / 2.0) * self.spec.bin_hz() + w / 2.0 - self.spec.bin_hz() / 2.0;
        (lo, w)
    }

    /// Takes the rows of the picture made since the last call (none unless [`LiveConfig::row_hz`] is set).
    pub fn take_rows(&mut self) -> Vec<WaterRow> {
        std::mem::take(&mut self.rows)
    }

    /// Takes the mean rows made since the last call (none unless [`LiveConfig::mean_s`] is set).
    pub fn take_means(&mut self) -> Vec<MeanRow> {
        std::mem::take(&mut self.means)
    }

    /// Starts listening to the signal at baseband frequency `bb_hz` from now on (replaces a listener running); the tone is
    /// [`DEFAULT_PITCH_HZ`] and the filter [`DEFAULT_WIDTH_HZ`] unless given. The audio comes from [`LiveBand::take_listen_audio`].
    /// A gap, a retune or a new rate ends the listening.
    pub fn listen_start(
        &mut self,
        bb_hz: f64,
        pitch_hz: Option<f64>,
        width_hz: Option<f64>,
    ) -> Result<(), IqError> {
        let pitch = pitch_hz.unwrap_or(DEFAULT_PITCH_HZ);
        let width = width_hz.unwrap_or(DEFAULT_WIDTH_HZ);
        let ddc = Ddc::new(self.cfg.sample_rate, bb_hz, pitch, width, 1.0)?;
        self.listen = Some(Listen {
            bb_hz,
            ddc,
            agc: Agc::new(),
        });
        self.listen_out.clear();
        Ok(())
    }

    /// Ends the listening.
    pub fn listen_stop(&mut self) {
        self.listen = None;
        self.listen_out.clear();
    }

    /// The baseband frequency listened to, if any.
    pub fn listening(&self) -> Option<f64> {
        self.listen.as_ref().map(|l| l.bb_hz)
    }

    /// Takes the audio (8 kHz, mono) made since the last call.
    pub fn take_listen_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.listen_out);
    }

    /// Frames of history the configuration asks for; at least a window of the spectrum, which reads its frames there too.
    fn history_cap(&self) -> u64 {
        ((self.cfg.history_s * self.fs) as u64).max(self.spec.n as u64)
    }

    /// The oldest frame that a track decoded now or opened later may still ask for (looked up before new frames come).
    fn needed(&self) -> u64 {
        if self.rtty.is_some() {
            return 0; // the scout does not tell since when it hears a pair it has not confirmed yet
        }
        let (n, hop, next) = (
            self.spec.n as u64,
            self.spec.hop as u64,
            self.spec.next_start(),
        );
        let cap = self.history_cap();
        // a track the detector does not know yet is heard in the next row at the earliest
        let heard = (next as f64 + n as f64 / 2.0) / self.fs;
        let open = self.active.values().map(|a| a.fed);
        // one it knows starts [`WINDOW_BEFORE_S`] before its first hit, but never earlier than the record at the moment it is
        // opened; the record is then at most one and a half of `cap` long ([`History::push`])
        let known = self
            .det
            .first_hits(self.cfg.own_bb_hz)
            .map(|(t_first, row)| {
                let end = next + (row - 1) * hop + n;
                lead_start(t_first, self.fs).max(end.saturating_sub(cap + cap / 2))
            });
        open.chain(known).fold(lead_start(heard, self.fs), u64::min)
    }

    /// Feeds frames; appends what happened to `out`.
    pub fn push(&mut self, frames: &[Frame], out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let Some(every) = self.share_every() else {
            return self.push_piece(frames, out);
        };
        let (mut rest, mut res) = (frames, Ok(()));
        while !rest.is_empty() {
            let left = (every - self.total % every) as usize;
            let (piece, later) = rest.split_at(left.min(rest.len()));
            res = res.and(self.push_piece(piece, out));
            if self.total.is_multiple_of(every) {
                self.share_heard();
            }
            rest = later;
        }
        res
    }

    /// Frames between two moments at which the tracks tell each other what they have heard: absolute frame numbers, up to which
    /// every track is fed by then, so what a track knows does not depend on the cut of the input. `None` without a second
    /// opinion, for which alone it matters.
    fn share_every(&self) -> Option<u64> {
        let second = &self.common.context.as_ref()?.config().second;
        let chunks = (SHARE_S * self.fs) as u64 / FEED_CHUNK;
        second.as_ref().map(|_| chunks.max(1) * FEED_CHUNK)
    }

    fn share_heard(&self) {
        if let Some(c) = &self.common.context {
            c.share_heard();
        }
    }

    fn push_piece(&mut self, frames: &[Frame], out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let mut plan = Plan::default();
        let mut tools = std::mem::take(&mut self.tools);
        self.plan_push(frames, &mut tools, &mut plan);
        self.tools = tools;
        self.carry_out(plan, out)
    }

    /// Does the work of a plan and reports.
    fn carry_out(&mut self, mut plan: Plan, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        for j in &mut plan.jobs {
            j.run(&mut self.tools.audio);
        }
        plan.finish(out, &mut self.active, self.rtty.as_mut())
    }

    /// Ends a step of fixed length ([`crate::bandpool`]): takes the tracks back from its plan, whose jobs are done, and reports what
    /// happened. The tracks tell each other what they have heard.
    pub(crate) fn collect(&mut self, plan: Plan, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        self.share_heard();
        plan.finish(out, &mut self.active, self.rtty.as_mut())
    }

    /// Adds `frames` (the first has the number `at`) to the power sums of the level.
    fn level(&mut self, mut at: u64, frames: &[Frame]) {
        let max_blocks = (LEVEL_SECONDS * self.fs / FEED_CHUNK as f64) as usize;
        let mut rest = frames;
        while !rest.is_empty() {
            let b = at / FEED_CHUNK;
            if b != self.block_now {
                if self.block_now >= self.block_base && self.blocks.len() < max_blocks {
                    self.blocks.push(self.partial);
                }
                self.partial = (0.0, 0);
                self.block_now = b;
            }
            let n = rest.len().min(((b + 1) * FEED_CHUNK - at) as usize);
            let (now, later) = rest.split_at(n);
            if b >= self.block_base && self.blocks.len() < max_blocks {
                for &(i, q) in now {
                    if i != 0.0 || q != 0.0 {
                        self.partial.0 += f64::from(i) * f64::from(i) + f64::from(q) * f64::from(q);
                        self.partial.1 += 1;
                    }
                }
            }
            at += n as u64;
            rest = later;
        }
    }

    /// Plans what [`LiveBand::push`] does: everything but the decoding of the CW tracks.
    pub(crate) fn plan_push(&mut self, frames: &[Frame], tools: &mut Tools, plan: &mut Plan) {
        if frames.is_empty() {
            return;
        }
        let first = self.total;
        let (cap, needed) = (self.history_cap(), self.needed());
        self.hist.push(frames, cap, needed);
        self.total += frames.len() as u64;
        if let Some(l) = self.listen.as_mut() {
            let mut a = Vec::new();
            l.ddc.process(frames, &mut a);
            l.agc.process(&mut a);
            self.listen_out.extend(a);
            if self.listen_out.len() > LISTEN_BACKLOG {
                let cut = self.listen_out.len() - LISTEN_BACKLOG;
                self.listen_out.drain(..cut);
            }
        }
        self.level(first, frames);
        // rows: the decisions are taken at the rows, so they do not depend on how the frames were cut
        let mut decisions: Vec<Decision> = Vec::new();
        let n = self.spec.n as u64;
        let (det, active, seen) = (&mut self.det, &self.active, &mut self.seen);
        let (max_tracks, min_snr, fs) = (self.cfg.max_tracks, self.cfg.min_snr_db, self.fs);
        let own = self.cfg.own_bb_hz;
        let hist_start = self.hist.start();
        let (blocks, block_base) = (&self.blocks, self.block_base);
        let wanted = &self.wanted;
        // the decoded tracks: the tone by which each is judged, its SNR when it got its decoder and the end of its segment, and their rank
        let common = &self.common;
        let mut tones: BTreeMap<u32, (f64, f64, u64)> = active
            .iter()
            .map(|(&id, a)| {
                (
                    id,
                    (a.work.last_tone(), a.snr, common.segment_end(a.work.f0)),
                )
            })
            .collect();
        let mut slots: BTreeMap<u32, f64> = tones
            .iter()
            .map(|(&id, &(hz, snr, _))| (id, rank(wanted, hz, snr)))
            .collect();
        let found = &mut self.found;
        let (rows, row_acc, pool, group, hop) = (
            &mut self.rows,
            &mut self.row_acc,
            self.row_pool,
            self.row_group,
            self.spec.hop as u64,
        );
        let with_rows = self.cfg.row_hz > 0.0;
        let (with_bins, bin_acc) = (self.cfg.row_bins, &mut self.bin_acc);
        let bin_hz = self.spec.bin_hz();
        // the bins of a mean column, the first bin of the usable part and the spectrum rows of a mean row
        let mean_pool = ((MEAN_COLUMN_HZ / bin_hz).round() as usize).max(1);
        let mean_from = ((0.5 - USABLE_FRACTION) * n as f64).ceil() as usize;
        let mean_rows = (self.cfg.mean_s * fs / self.spec.hop as f64).round() as u64;
        let (means, mean_acc, mean_n) = (&mut self.means, &mut self.mean_acc, &mut self.mean_n);
        let center_hz = self.cfg.center_hz;
        let id_base = self.id_base;
        let max_id = &mut self.max_id;
        let afc = self.cfg.afc;
        let mut rtty = self.rtty.take();
        let rtty_n = rtty.as_ref().map_or(0, |r| r.tracks.len());
        let scan_wide = !self.cfg.rtty_only || with_rows || mean_rows > 0;
        if !scan_wide {
            if let Some(r) = rtty.as_mut() {
                r.follow(&self.hist, self.total);
            }
        }
        while let Some(start) = if !scan_wide {
            None
        } else {
            self.spec.next_row(&self.hist, &mut tools.row)
        } {
            let row = &tools.row.row[..];
            if !self.cfg.rtty_only {
                det.push_row(start, row);
            }
            let row_end = start + n;
            if let Some(r) = rtty.as_mut() {
                r.follow(&self.hist, row_end);
                // a CW track under the tones of a pair is the RTTY signal's
                for (&id, t) in tones.iter() {
                    if slots.contains_key(&id) && r.covers(t.0) {
                        slots.remove(&id);
                        seen.remove(&id);
                        decisions.push(Decision::Close {
                            id,
                            reason: CloseReason::Rtty,
                            f1: Some(row_end),
                            at: row_end,
                        });
                    }
                }
            }
            if with_rows {
                if row_acc.is_empty() {
                    row_acc.resize(row.len() / pool, 0.0);
                }
                for (c, chunk) in row.chunks(pool).enumerate() {
                    let m = chunk.iter().copied().fold(0.0f32, f32::max);
                    if m > row_acc[c] {
                        row_acc[c] = m;
                    }
                }
                if with_bins {
                    bin_acc.resize(row.len(), 0.0);
                    for (a, &p) in bin_acc.iter_mut().zip(row) {
                        *a = if p > *a { p } else { *a };
                    }
                }
                if (start / hop + 1) % group == 0 {
                    let bins = with_bins.then(|| BinRow::of(bin_acc));
                    bin_acc.fill(0.0);
                    rows.push(WaterRow {
                        bins,
                        t_s: (start + n / 2) as f64 / fs,
                        center_hz,
                        db: row_acc
                            .iter()
                            .map(|&p| 10.0 * p.max(1e-20).log10())
                            .collect(),
                    });
                    row_acc.iter_mut().for_each(|v| *v = 0.0);
                }
            }
            if mean_rows > 0 {
                let used = &row[mean_from..row.len() - mean_from];
                mean_acc.resize(used.len() / mean_pool, 0.0);
                for (a, bins) in mean_acc.iter_mut().zip(used.chunks_exact(mean_pool)) {
                    *a += bins.iter().map(|&p| f64::from(p)).sum::<f64>();
                }
                *mean_n += 1;
                if *mean_n == mean_rows {
                    let one = 1.0 / (mean_rows as f64 * mean_pool as f64);
                    let first = mean_from as f64 + 0.5 * (mean_pool as f64 - 1.0);
                    means.push(MeanRow {
                        dt_s: (mean_rows * hop) as f64 / fs,
                        first_bb_hz: (first - n as f64 / 2.0) * bin_hz,
                        col_hz: mean_pool as f64 * bin_hz,
                        center_hz,
                        db: mean_acc
                            .iter()
                            .map(|a| (10.0 * (a * one).max(1e-20).log10()) as f32)
                            .collect(),
                    });
                    mean_acc.clear();
                    *mean_n = 0;
                }
            }
            for t in det.take_closed() {
                *max_id = (*max_id).max(t.id);
                let id = id_base + t.id;
                seen.remove(&id);
                if slots.remove(&id).is_some() {
                    let f1 = (((t.t_last + WINDOW_AFTER_S) * fs).round() as u64).min(row_end);
                    decisions.push(Decision::Close {
                        id,
                        reason: CloseReason::Ended,
                        f1: Some(f1),
                        at: row_end,
                    });
                }
            }
            for (info, median, present) in det.live() {
                *max_id = (*max_id).max(info.id);
                let id = id_base + info.id;
                if matches!(seen.get(&id), Some(Seen::Active)) {
                    let Some(t) = tones.get_mut(&id).filter(|_| afc.0.is_some()) else {
                        continue;
                    };
                    while row_end > t.2 {
                        t.2 = common.segment_end(t.2);
                    }
                    // the last row of a segment: the next one begins on the present tone, however near it is
                    let cut = row_end + hop > t.2 && t.0 != present;
                    if cut || has_moved(t.0, present) {
                        t.0 = present;
                        slots.insert(id, rank(wanted, present, t.1));
                        decisions.push(Decision::Move {
                            id,
                            bb_hz: present,
                            at: row_end,
                        });
                    }
                    continue;
                }
                let waited = matches!(seen.get(&id), Some(Seen::Skipped));
                let bb_hz = tone_of(afc, waited, median, present);
                if info.hits < MIN_HITS
                    || seen.contains_key(&id) && !matches!(seen.get(&id), Some(Seen::Skipped))
                {
                    continue;
                }
                if min_snr.is_some_and(|m| info.snr_db_mean < m) {
                    continue;
                }
                if own.is_some_and(|(lo, hi)| bb_hz < lo || bb_hz >= hi) {
                    continue;
                }
                if rtty.as_ref().is_some_and(|r| r.covers(bb_hz)) {
                    continue;
                }
                let was_skipped = seen.contains_key(&id);
                let level = rank(wanted, bb_hz, info.snr_db_mean);
                if !was_skipped {
                    *found += 1;
                }
                if slots.len() + rtty_n < max_tracks {
                    let Some(gain) = gain_from(blocks, block_base, start, fs) else {
                        if !was_skipped {
                            *found -= 1; // counted when it can be opened
                        }
                        continue;
                    };
                    let f0 = lead_start(info.t_first, fs).max(hist_start).min(start);
                    slots.insert(id, level);
                    tones.insert(id, (bb_hz, info.snr_db_mean, common.segment_end(f0)));
                    seen.insert(id, Seen::Active);
                    decisions.push(Decision::Open {
                        id,
                        f0,
                        bb_hz,
                        snr: info.snr_db_mean,
                        t_first: info.t_first,
                        gain,
                        was_skipped,
                    });
                } else {
                    let weakest = slots
                        .iter()
                        .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
                        .map(|(&i, &s)| (i, s));
                    match weakest {
                        Some((wid, ws))
                            if level > ws + SHED_MARGIN_DB
                                && gain_from(blocks, block_base, start, fs).is_some() =>
                        {
                            let gain = gain_from(blocks, block_base, start, fs).unwrap_or(1.0);
                            slots.remove(&wid);
                            seen.insert(wid, Seen::Skipped);
                            decisions.push(Decision::Close {
                                id: wid,
                                reason: CloseReason::Shed,
                                f1: Some(row_end),
                                at: row_end,
                            });
                            let f0 = lead_start(info.t_first, fs).max(hist_start).min(start);
                            slots.insert(id, level);
                            tones.insert(id, (bb_hz, info.snr_db_mean, common.segment_end(f0)));
                            seen.insert(id, Seen::Active);
                            decisions.push(Decision::Open {
                                id,
                                f0,
                                bb_hz,
                                snr: info.snr_db_mean,
                                t_first: info.t_first,
                                gain,
                                was_skipped,
                            });
                        }
                        _ => {
                            if !was_skipped {
                                seen.insert(id, Seen::Skipped);
                                decisions.push(Decision::Skip {
                                    id,
                                    bb_hz,
                                    snr: info.snr_db_mean,
                                });
                            }
                        }
                    }
                }
            }
        }
        self.rtty = rtty;
        for d in decisions {
            self.apply(d, plan);
        }
        let lasts = self.last_hits();
        for &id in self.active.keys() {
            // whole chunks only, on absolute frame numbers: the pieces a decoder gets do not depend on the cut of the input
            plan.feed(id, self.limit_of(&lasts, id) / FEED_CHUNK * FEED_CHUNK);
        }
        if let Err(e) = self.step_rtty(plan) {
            plan.failed.get_or_insert(e);
        }
        for (id, (to, place)) in plan.take_feeds() {
            if self.active.get(&id).is_some_and(|a| a.fed < to) {
                if let Some(a) = self.active.remove(&id) {
                    plan.job(self.job(a, Some(to), None), Some(place));
                }
            }
        }
    }

    /// The time of the last hit of every live track of the detector, by (offset) id.
    fn last_hits(&self) -> BTreeMap<u32, f64> {
        self.det
            .live()
            .map(|(t, _, _)| (self.id_base + t.id, t.t_last))
            .collect()
    }

    /// The end frame up to which an open track may be fed now: the frames received, but not beyond 3 s after its last hit.
    fn limit_of(&self, lasts: &BTreeMap<u32, f64>, id: u32) -> u64 {
        match lasts.get(&id) {
            Some(t) => self
                .total
                .min(((t + WINDOW_AFTER_S) * self.fs).round() as u64),
            None => self.total,
        }
    }

    fn apply(&mut self, d: Decision, plan: &mut Plan) {
        let skipped = |track, bb_hz, snr_db| LiveEvent::Skipped {
            track,
            bb_hz,
            snr_db,
        };
        match d {
            Decision::Skip { id, bb_hz, snr } => plan.event(skipped(id, bb_hz, snr)),
            Decision::Open {
                id,
                f0,
                bb_hz,
                snr,
                t_first,
                gain,
                was_skipped,
            } => {
                let work = Work::live(id, bb_hz, snr, f0);
                self.active.insert(
                    id,
                    Box::new(Active {
                        work,
                        fed: f0,
                        snr,
                        gain,
                        events: Vec::new(),
                    }),
                );
                let opened = LiveEvent::Opened {
                    track: id,
                    bb_hz,
                    rf_hz: self.cfg.center_hz.map(|c| c + bb_hz),
                    t_first,
                    snr_db: snr,
                };
                let instead = (!was_skipped).then(|| skipped(id, bb_hz, snr));
                plan.opened(id, opened, instead);
            }
            Decision::Move { id, bb_hz, at } => {
                if let Some(a) = self.active.get_mut(&id) {
                    a.work.moves.push_back((at, bb_hz));
                }
            }
            Decision::Close { id, reason, f1, at } => self.plan_close(id, reason, f1, at, plan),
        }
    }

    fn job(&self, a: Box<Active>, feed: Option<u64>, end: Option<End>) -> TrackJob {
        let frames = self.hist.since(a.fed);
        TrackJob::new(a, self.common.clone(), frames, self.total, feed, end)
    }

    /// Plans the end of a track: it is fed up to `f1` (the end of its window; `None` = what was fed) and its decoder finished. A
    /// track that a stronger one replaces in the step it was opened in may not have been opened at all ([`Plan::take_back`]).
    fn plan_close(
        &mut self,
        id: u32,
        reason: CloseReason,
        f1: Option<u64>,
        at: u64,
        plan: &mut Plan,
    ) {
        let Some(a) = self.active.remove(&id) else {
            return;
        };
        if reason == CloseReason::Shed && plan.take_back(id) {
            return;
        }
        let f1 = f1.unwrap_or(a.fed).min(self.total).max(a.work.f0);
        let (feed, place) = plan.take_feed(id).unzip();
        let job = self.job(a, feed, Some(End { reason, f1, at }));
        plan.job(job, place);
    }

    /// Takes what the RTTY scout saw since the last call: opens and ends RTTY tracks and feeds them (T44.19).
    fn step_rtty(&mut self, plan: &mut Plan) -> Result<(), IqError> {
        let Some(mut r) = self.rtty.take() else {
            return Ok(());
        };
        let notes = r.take_notes();
        if self.cfg.rtty_only {
            r.refresh_levels();
        }
        self.rtty = Some(r);
        for note in notes {
            match note {
                Note::Appeared { id, find, at } => {
                    if let Some(r) = self.rtty.as_mut() {
                        r.pending.insert(id, (find, at));
                    }
                }
                Note::Vanished { id, at } => {
                    self.seen.remove(&id);
                    let waiting = self.rtty.as_mut().is_some_and(|r| {
                        r.resume_at.remove(&id);
                        r.pending.remove(&id).is_some()
                    });
                    if !waiting {
                        self.rtty_close(id, CloseReason::Ended, at, plan);
                    }
                }
            }
        }
        // finds waiting for a slot or for the level
        let mut waiting: Vec<(u32, crate::rttyscout::RttyFind, u64)> = self
            .rtty
            .as_ref()
            .map(|r| {
                r.pending
                    .iter()
                    .map(|(&id, &(f, at))| (id, f, at))
                    .collect()
            })
            .unwrap_or_default();
        let wanted = &self.wanted;
        if self.cfg.rtty_only {
            let level = |f: &crate::rttyscout::RttyFind| rank(wanted, f.center_bb_hz, f.snr_db);
            waiting.sort_by(|a, b| level(&b.1).total_cmp(&level(&a.1)).then(a.0.cmp(&b.0)));
        } else {
            // in the order of their numbers, the wanted ones first
            waiting.sort_by_key(|w| !is_wanted(wanted, w.1.center_bb_hz));
        }
        for (id, f, at) in waiting {
            if self
                .cfg
                .own_bb_hz
                .is_some_and(|(lo, hi)| f.center_bb_hz < lo || f.center_bb_hz >= hi)
            {
                continue;
            }
            let Some(gain) = gain_from(&self.blocks, self.block_base, at, self.fs) else {
                continue;
            };
            if self.active_tracks() >= self.cfg.max_tracks {
                // like a CW newcomer: only a clearly stronger one takes the place of the weakest track
                let level = rank(
                    &self.wanted,
                    f.center_bb_hz,
                    f.snr_db + crate::rttyband::SNR_OFFSET_DB,
                );
                if self.cfg.max_tracks == 0
                    || !self
                        .weakest()
                        .is_some_and(|(_, w)| level > w + SHED_MARGIN_DB)
                {
                    if self.cfg.rtty_only && self.seen.insert(id, Seen::Skipped).is_none() {
                        self.found += 1;
                        plan.event(LiveEvent::Skipped {
                            track: id,
                            bb_hz: f.center_bb_hz,
                            snr_db: f.snr_db + crate::rttyband::SNR_OFFSET_DB,
                        });
                    }
                    continue;
                }
                let n = self.active_tracks() - 1;
                self.plan_shed(n, plan);
            }
            let f0 = (((f.t_first_s - crate::rttyband::LEAD_S).max(0.0) * self.fs).round() as u64)
                .max(self.hist.start())
                .min(at);
            if let Some(r) = self.rtty.as_mut() {
                let f0 = f0.max(r.resume_at.get(&id).copied().unwrap_or_default());
                r.open(id, &f, f0, self.cfg.sample_rate, gain)?;
                r.pending.remove(&id);
                r.resume_at.remove(&id);
            }
            if self.cfg.rtty_only && self.seen.insert(id, Seen::Active).is_none() {
                self.found += 1;
            }
            plan.event(LiveEvent::Opened {
                track: id,
                bb_hz: f.center_bb_hz,
                rf_hz: self.cfg.center_hz.map(|c| c + f.center_bb_hz),
                t_first: f.t_first_s,
                snr_db: f.snr_db + crate::rttyband::SNR_OFFSET_DB,
            });
        }
        let lim = self.total / FEED_CHUNK * FEED_CHUNK;
        let ids: Vec<u32> = self
            .rtty
            .as_ref()
            .map(|r| r.tracks.keys().copied().collect())
            .unwrap_or_default();
        if self.cfg.rtty_only {
            if let Some(r) = self.rtty.as_mut() {
                for id in ids {
                    if r.tracks.get(&id).is_some_and(|track| track.fed < lim) {
                        if let Some(track) = r.tracks.remove(&id) {
                            let frames = self.hist.since(track.fed);
                            plan.rtty_job(track, frames, self.fs, lim);
                        }
                    }
                }
            }
        } else {
            for id in ids {
                self.rtty_feed(id, lim, plan);
            }
        }
        Ok(())
    }

    /// Feeds the history from where RTTY track `id` is up to frame `to` (in chunks on absolute frame numbers) and reports.
    fn rtty_feed(&mut self, id: u32, to: u64, plan: &mut Plan) {
        let fs = self.fs;
        let Some(mut r) = self.rtty.take() else {
            return;
        };
        let to = to.min(self.total);
        while let Some(t) = r.tracks.get_mut(&id) {
            t.fed = t.fed.max(self.hist.start());
            if t.fed >= to {
                break;
            }
            let from = t.fed;
            let end = ((from / FEED_CHUNK + 1) * FEED_CHUNK).min(to);
            let Some(frames) = self.hist.get(from, end) else {
                break;
            };
            let step = r.feed(id, from, frames, fs);
            let mut events = Vec::new();
            Self::rtty_events(id, step, &mut events);
            for event in events {
                plan.event(event);
            }
        }
        self.rtty = Some(r);
    }

    pub(crate) fn rtty_events(id: u32, step: crate::rttyband::Step, out: &mut Vec<LiveEvent>) {
        if let Some(baud) = step.chosen {
            out.push(LiveEvent::RttyInfo {
                track: id,
                shift_hz: 170.0,
                baud,
            });
        }
        for ch in step.chars {
            out.push(LiveEvent::Engine(TrackEvent {
                track: id,
                time_s: ch.time_s,
                event: EngineEvent::Char { channel: id, ch },
            }));
        }
    }

    /// Ends RTTY track `id` at frame `at` (fed up to there first).
    fn rtty_close(&mut self, id: u32, reason: CloseReason, at: u64, plan: &mut Plan) {
        if !self
            .rtty
            .as_ref()
            .is_some_and(|r| r.tracks.contains_key(&id))
        {
            return;
        }
        self.rtty_feed(id, at, plan);
        if let Some(r) = self.rtty.as_mut() {
            let step = r.close(id, self.fs);
            let mut events = Vec::new();
            Self::rtty_events(id, step, &mut events);
            for event in events {
                plan.event(event);
            }
        }
        plan.event(LiveEvent::Closed {
            track: id,
            reason,
            tx: Vec::new(),
        });
    }

    fn end_all(&mut self, reason: CloseReason, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let mut plan = Plan::default();
        let ids: Vec<u32> = self.active.keys().copied().collect();
        let lasts = self.last_hits();
        for id in ids {
            let lim = self.limit_of(&lasts, id);
            self.plan_close(id, reason, Some(lim), self.total, &mut plan);
        }
        self.end_all_rtty(reason, &mut plan);
        self.carry_out(plan, out)
    }

    fn end_all_rtty(&mut self, reason: CloseReason, plan: &mut Plan) {
        let ids: Vec<u32> = self
            .rtty
            .as_ref()
            .map(|r| r.tracks.keys().copied().collect())
            .unwrap_or_default();
        for id in ids {
            self.rtty_close(id, reason, self.total, plan);
        }
    }

    fn restart(&mut self) {
        self.id_base += self.max_id;
        self.max_id = 0;
        self.spec.restart(self.total);
        self.det = new_detector(&self.spec, &self.cfg);
        self.hist = History::new(self.total);
        self.blocks.clear();
        self.partial = (0.0, 0);
        self.block_base = self.total.div_ceil(FEED_CHUNK);
        self.block_now = self.total / FEED_CHUNK;
        self.seen.clear();
        if let Some(r) = self.rtty.as_mut() {
            r.restart(self.total);
        }
    }

    /// `lost` frames (when known) were lost before the next frame: every track ends and the detector restarts.
    pub fn gap(&mut self, lost: Option<u64>, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        self.end_all(CloseReason::Gap, out)?;
        self.listen_stop();
        self.row_acc.clear();
        self.bin_acc.clear();
        self.mean_acc.clear();
        self.mean_n = 0;
        out.push(LiveEvent::Gap {
            at_s: self.time_s(),
            lost,
        });
        self.total += lost.unwrap_or(0);
        self.restart();
        Ok(())
    }

    /// The centre frequency of the stream changed before the next frame.
    pub fn retune(&mut self, center_hz: f64, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        self.end_all(CloseReason::Retune, out)?;
        self.listen_stop();
        self.row_acc.clear();
        self.bin_acc.clear();
        self.mean_acc.clear();
        self.mean_n = 0;
        out.push(LiveEvent::Retune {
            at_s: self.time_s(),
            center_hz,
        });
        self.cfg.center_hz = Some(center_hz);
        self.common = common_of(&self.cfg, self.common.model.clone());
        self.restart();
        Ok(())
    }

    /// The stream ended: the detector closes its tracks and every decoder is finished.
    pub fn finish(&mut self, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let mut plan = Plan::default();
        self.plan_finish(&mut plan);
        self.carry_out(plan, out)
    }

    /// Plans what [`LiveBand::finish`] does.
    pub(crate) fn plan_finish(&mut self, plan: &mut Plan) {
        for t in self.det.finish() {
            let id = self.id_base + t.id;
            let f1 = (((t.t_last + WINDOW_AFTER_S) * self.fs).round() as u64).min(self.total);
            self.plan_close(id, CloseReason::Finish, Some(f1), self.total, plan);
        }
        let rest: Vec<u32> = self.active.keys().copied().collect();
        for id in rest {
            self.plan_close(id, CloseReason::Finish, None, self.total, plan);
        }
        self.end_all_rtty(CloseReason::Finish, plan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trackdec::load_model;
    use cw_sim::iq::{render_iq, IqScene, IqStation};
    use std::collections::BTreeSet;
    use std::f64::consts::PI;
    use std::path::Path;

    const RATE: u32 = 48_000;

    fn noise(seed: u64, secs: f64) -> Vec<Frame> {
        render_iq(&IqScene {
            seed,
            sample_rate: RATE,
            duration_s: secs,
            noise_dbfs: -45.0,
            stations: Vec::new(),
        })
    }

    /// A station that sends all the time from `start_s` on, first at `from_hz`, moving by `drift` Hz per second.
    fn moving(from_hz: f64, drift: f64, start_s: f64, secs: f64) -> Vec<Frame> {
        let mut x = render_iq(&IqScene {
            seed: 1,
            sample_rate: RATE,
            duration_s: secs,
            // the noise is 100 dB down: the station has the level of one of 20 dB in `noise`
            noise_dbfs: -145.0,
            stations: vec![IqStation {
                text: "CQ CQ TEST DE SP9ABC SP9ABC".into(),
                wpm: 24.0,
                offset_hz: 0.0,
                snr_db: 120.0,
                start_s,
                repeat_gap_s: Some(1.0),
                carrier: false,
            }],
        });
        for (k, (i, q)) in x.iter_mut().enumerate() {
            let t = k as f64 / f64::from(RATE);
            let u = (t - start_s).max(0.0);
            let ph = 2.0 * PI * (from_hz * t + 0.5 * drift * u * u).fract();
            let (s, c) = ph.sin_cos();
            let (a, b) = (f64::from(*i), f64::from(*q));
            (*i, *q) = ((a * c - b * s) as f32, (a * s + b * c) as f32);
        }
        x
    }

    fn band(change: impl FnOnce(&mut LiveConfig)) -> LiveBand {
        let mut cfg = LiveConfig::new(RATE, Some(7_000_000.0));
        change(&mut cfg);
        LiveBand::new(
            cfg,
            load_model(Path::new("../../models/cw-v1-s-v7")).unwrap(),
        )
        .unwrap()
    }

    /// T44.30: a band in which nobody sends keeps the frames a new track could still ask for (5 s before its first hit), not the
    /// whole history of 20 to 30 s.
    #[test]
    fn the_window_is_the_part_the_detector_looks_in() {
        // 0.48 of the rate on each side
        let (lo, hi) = band(|_| {}).window_bb_hz();
        assert!((lo + 23_040.0).abs() < 1e-6 && (hi - 23_040.0).abs() < 1e-6);
        let (lo, hi) = band(|c| c.own_bb_hz = Some((-60_000.0, 5_000.0))).window_bb_hz();
        assert!((lo + 23_040.0).abs() < 1e-6 && (hi - 5_000.0).abs() < 1e-6);
    }

    #[test]
    fn a_band_without_stations_keeps_a_short_history() {
        let mut b = band(|_| ());
        let mut out = Vec::new();
        let x = noise(3, 36.0);
        for (k, piece) in x.chunks(RATE as usize / 10).enumerate() {
            b.push(piece, &mut out).unwrap();
            let held = b.hist.held() as f64 / b.fs;
            assert!(held < 9.0, "{held} s kept after {k} pieces");
        }
        assert!(out.is_empty());
        // the rule for the first frame of a track is the same as ever
        assert!(b.time_s() - b.hist.start() as f64 / b.fs > 20.0);
    }

    /// T44.30: the rows of the spectrum are made from the history; they come even when the history asked for is shorter than a row.
    #[test]
    fn a_very_short_history_does_not_stop_the_rows() {
        let x = noise(4, 6.0);
        let rows = |history_s: f64, piece: usize| {
            let mut b = band(|c| (c.history_s, c.row_hz) = (history_s, 10.0));
            let mut out = Vec::new();
            for x in x.chunks(piece) {
                b.push(x, &mut out).unwrap();
            }
            b.take_rows()
        };
        let want = rows(20.0, 4_800);
        assert!(want.len() > 50, "{} rows", want.len());
        for history_s in [0.0, 0.05, 0.3] {
            // pieces that end where a block of the history ends are the hard case: the whole block is then older than the rule
            for piece in [4_800, BLOCK as usize] {
                let got = rows(history_s, piece);
                assert!(
                    got == want,
                    "{history_s} s, pieces of {piece}: {} rows",
                    got.len()
                );
            }
        }
    }

    /// T44.30: giving up frames early changes nothing for tracks that are opened long after they were first heard: a station that
    /// drifts into the part this band owns, one whose decoder comes free only later, and one that was there from the start.
    /// The other band keeps every frame (looking for RTTY it does not know what it will need), and there is no RTTY to find.
    #[test]
    fn tracks_opened_late_are_decoded_as_if_every_frame_had_been_kept() {
        let secs = 52.0;
        let mut x = noise(4, secs);
        for s in [
            moving(-45.0, 4.0, 1.0, secs),
            moving(4_060.0, -4.0, 14.0, secs),
            moving(1_000.0, 0.0, 2.0, secs),
            moving(2_000.0, 0.0, 20.0, secs),
        ] {
            for (a, b) in x.iter_mut().zip(s) {
                *a = (a.0 + b.0, a.1 + b.1);
            }
        }
        let mut bands = [false, true].map(|rtty| {
            band(|c| {
                c.own_bb_hz = Some((0.0, 4_000.0));
                c.max_tracks = 1;
                c.rtty = rtty;
            })
        });
        let mut events = [Vec::new(), Vec::new()];
        // seconds from the first hit of a track to the moment it was opened
        let mut late = Vec::new();
        for (k, piece) in x.chunks(5_003).enumerate() {
            for (b, ev) in bands.iter_mut().zip(&mut events) {
                if k == 300 {
                    b.set_max_tracks(8);
                }
                let before = ev.len();
                b.push(piece, ev).unwrap();
                late.extend(ev[before..].iter().filter_map(|e| match e {
                    LiveEvent::Opened { t_first, .. } => Some(b.time_s() - t_first),
                    _ => None,
                }));
            }
            assert!(bands[0].hist.held() <= bands[1].hist.held());
        }
        for (b, ev) in bands.iter_mut().zip(&mut events) {
            b.finish(ev).unwrap();
        }
        let [got, want] = events.map(|ev| ev.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>());
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g, w);
        }
        late.sort_by(f64::total_cmp);
        assert_eq!(late.len(), 8, "four stations in two bands: {late:?}");
        assert!(late[2] > 9.0 && late[7] > 15.0, "{late:?}");
    }

    /// One step of a band as in the skimmer: a new limit, the ends it brings, the frames; everything in one plan.
    fn step(b: &mut LiveBand, limit: usize, x: &[Frame], mut plan: Plan) -> Vec<LiveEvent> {
        b.set_max_tracks(limit);
        b.plan_shed(limit, &mut plan);
        b.plan_push(x, &mut Tools::default(), &mut plan);
        let mut out = Vec::new();
        b.carry_out(plan, &mut out).unwrap();
        out
    }

    /// The events of a step without the tracks that are opened and shed in it. One that nothing was reported of before (`known`)
    /// is reported as skipped where it was opened. Gives the numbers of both kinds too.
    fn without_the_lost(ev: &[LiveEvent], known: &mut BTreeSet<u32>) -> (Vec<String>, [usize; 2]) {
        let mut left_out = vec![false; ev.len()];
        let (mut out, mut n) = (Vec::new(), [0, 0]);
        for (i, e) in ev.iter().enumerate() {
            match e {
                LiveEvent::Opened {
                    track,
                    bb_hz,
                    snr_db,
                    ..
                } => {
                    let end = ev[i..].iter().position(
                        |e| matches!(e, LiveEvent::Closed { track: t, reason: CloseReason::Shed, .. } if t == track),
                    );
                    if let Some(end) = end {
                        for (j, e) in ev.iter().enumerate().take(i + end + 1).skip(i) {
                            left_out[j] |= match e {
                                LiveEvent::Engine(t) => t.track == *track,
                                LiveEvent::Closed { track: t, .. } => t == track,
                                _ => j == i,
                            };
                        }
                        n[0] += 1;
                        if known.insert(*track) {
                            n[1] += 1;
                            let instead = LiveEvent::Skipped {
                                track: *track,
                                bb_hz: *bb_hz,
                                snr_db: *snr_db,
                            };
                            out.push(format!("{instead:?}"));
                        }
                    }
                    known.insert(*track);
                }
                LiveEvent::Skipped { track, .. } => {
                    known.insert(*track);
                }
                _ => {}
            }
            if !left_out[i] {
                out.push(format!("{e:?}"));
            }
        }
        (out, n)
    }

    /// T44.31: in steps of a fixed length a track that would lose its decoder in the step it gets it is not opened, and nothing else
    /// changes: the same tracks are decoded and all other events are the same, in the same order.
    #[test]
    fn a_track_that_loses_its_decoder_at_once_is_not_opened() {
        // pairs that send the same at the same speed: the weaker one is heard one row of the spectrum earlier, so it gets the free
        // place and loses it at once; every pair is stronger than the one before. They begin when the detector knows the noise.
        let snr_db = [1.0, 6.0, 10.5, 15.5, 21.0, 28.0];
        let x = render_iq(&IqScene {
            seed: 31,
            sample_rate: RATE,
            duration_s: 16.0,
            noise_dbfs: -45.0,
            stations: snr_db
                .iter()
                .enumerate()
                .map(|(k, &snr_db)| IqStation {
                    text: "CQ TEST DE SP9ABC SP9ABC".into(),
                    wpm: 24.0,
                    offset_hz: -12_000.0 + 4_000.0 * k as f64,
                    snr_db,
                    start_s: 5.58 + 0.7 * (k / 2) as f64 + 0.043 * (k % 2) as f64,
                    repeat_gap_s: Some(0.5),
                    carrier: false,
                })
                .collect(),
        });
        let (mut old, mut new) = (band(|_| ()), band(|_| ()));
        let mut known = BTreeSet::new();
        // tracks left out while there is one place, and after there are more; those of them that nothing was reported of before
        let (mut early, mut late, mut unknown) = (0, 0, 0);
        for (k, x) in x.chunks(RATE as usize / 10).enumerate() {
            let limit = match k {
                0..=109 => 1,
                110..=119 => 3,
                120..=129 => 1,
                _ => 4,
            };
            let all = step(&mut old, limit, x, Plan::default());
            let got = step(&mut new, limit, x, Plan::of_a_fixed_step());
            let (want, [lost, instead]) = without_the_lost(&all, &mut known);
            let got: Vec<String> = got.iter().map(|e| format!("{e:?}")).collect();
            assert_eq!(got, want, "step {k}");
            assert!(old.active.keys().eq(new.active.keys()), "step {k}");
            if k < 110 {
                early += lost;
            } else {
                late += lost;
            }
            unknown += instead;
        }
        let ends = [old, new].map(|mut b| {
            let mut out = Vec::new();
            b.finish(&mut out).unwrap();
            out.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>()
        });
        assert_eq!(ends[0], ends[1]);
        assert!(!ends[0].is_empty());
        assert!(
            early >= 1 && late >= 3 && unknown >= 1,
            "{early} {late} {unknown}"
        );
    }

    /// The second opinion about a track knows the callsigns of the others up to a moment that does not depend on the pieces.
    #[test]
    fn what_the_tracks_have_heard_does_not_depend_on_the_cut_of_the_input() {
        use crate::trackdec::second_tests::{context, heard, station};
        let x = station(RATE, 5_000.0, 24.0);
        let run = |most: usize| {
            let mut b = band(|c| c.context = Some(Arc::new(context())));
            let every = b.share_every().unwrap();
            let (mut out, mut known, mut waited) = (Vec::new(), String::new(), false);
            for piece in x.chunks(most) {
                let (at, before) = (b.total / every, known);
                b.push(piece, &mut out).unwrap();
                known = heard(b.common.context.as_ref().unwrap());
                // what is new waits until the moment at which all are told
                waited |= !known.contains("new: []");
                let count = |k: &str| k.split("events: ").nth(1).map(|n| n.as_bytes()[0]);
                if b.total / every == at && !before.is_empty() {
                    assert_eq!(count(&known), count(&before), "frame {}", b.total);
                }
            }
            b.finish(&mut out).unwrap();
            let events: Vec<String> = out.iter().map(|e| format!("{e:?}")).collect();
            ((known, events), waited)
        };
        let (whole, _) = run(usize::MAX);
        // one callsign was heard, twice, and all know it by the end
        assert!(whole.0.contains("events: 2") && whole.0.contains("new: []"));
        assert!(run(5_003).1, "nothing had to wait");
        for most in [5_003, 100_000, 300_000] {
            assert_eq!(run(most).0, whole, "pieces of {most}");
        }
    }
}
