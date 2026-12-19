//! Mode "Band" (T44.6, M44): the wide spectrum, the track detector and one decoder per track on a *live* stream of IQ frames.
//! The file path ([`crate::job::IqJob`]) scans a whole file and then decodes the tracks it found; here a track is decoded as soon
//! as it has [`MIN_HITS`] hits, from [`WINDOW_BEFORE_S`] before its first hit (the IQ history is kept for that), and it ends
//! [`WINDOW_AFTER_S`] after its last hit, exactly the window the file path takes, with the same converter, decoder and
//! transmission splitting ([`Work`]). So a transmission is the same text in both paths, up to the level (the gain is the
//! running level of the first minute instead of the level of the file) and the median frequency (of the hits so far).
//!
//! Everything runs in the caller's thread, in `push`; the output depends only on the frames (not on how they are cut into
//! calls) except the order in which events of different tracks are returned. At most `max_tracks` tracks are decoded at once;
//! a stronger newcomer (by [`SHED_MARGIN_DB`]) replaces the weakest. A gap or a retune ends all tracks and restarts the
//! detector.

use crate::ddc::check_decoding_rate;
use crate::ddc::Ddc;
use crate::decode::{Ctx, TrackEvent, TxLine, Work, MIN_HITS, WINDOW_AFTER_S, WINDOW_BEFORE_S};
use crate::detect::{LiveInfo, WideDetector};
use crate::error::IqError;
use crate::listen::{Agc, DEFAULT_PITCH_HZ, DEFAULT_WIDTH_HZ};
use crate::rttyband::{Note, RttyBand};
use crate::rttyscout::RttyScout;
use crate::spectrum::{WideSpectrum, USABLE_FRACTION};
use crate::stats::normalization_gain;
use crate::trackdec::TrackContext;
use cw_decode::Model;
use cw_engine::EngineEvent;
use std::collections::BTreeMap;
use std::sync::Arc;

/// One IQ frame (I, Q).
pub type Frame = (f32, f32);

/// A newcomer replaces the weakest decoded track only when it is this much stronger (dB of mean peak-to-floor ratio).
pub const SHED_MARGIN_DB: f64 = 3.0;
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
/// Audio of a listener that nobody takes is cut to this many samples (2 s at 8 kHz): the oldest goes.
const LISTEN_BACKLOG: usize = 16_000;
/// Frames fed to a decoder in one piece.
const FEED_CHUNK: u64 = 16_384;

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
    /// A track has enough hits but no decoder is free and it is not stronger than the weakest by [`SHED_MARGIN_DB`].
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
}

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
    /// Baseband interval `[lo, hi)` (Hz) this band owns: a track whose median frequency lies outside is neither decoded nor
    /// reported (a neighbouring, overlapping band owns it). `None` = the whole usable band (the default).
    pub own_bb_hz: Option<(f64, f64)>,
    /// Rows of the picture per second (0 = none): the strongest of the spectrum rows of each `1/row_hz` seconds, cut on the frame
    /// number, so the rows do not depend on the cut of the input.
    pub row_hz: f64,
    /// Look for RTTY signals too (T44.19): pairs of tones 170 Hz apart in the spectrum are decoded as RTTY and CW detections on
    /// them are left out. `false` = the band is exactly what it was without this option.
    pub rtty: bool,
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
            rtty: false,
        }
    }
}

struct Active {
    work: Work,
    /// First frame not yet fed.
    fed: u64,
    snr: f64,
    /// Fixed when the track was opened.
    gain: f64,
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

/// The live decoder of a band.
pub struct LiveBand {
    cfg: LiveConfig,
    model: Arc<Model>,
    fs: f64,
    spec: WideSpectrum,
    det: WideDetector,
    hist: Vec<Frame>,
    hist_start: u64,
    total: u64,
    /// Power sums of the aligned blocks of the first minute since the (re)start (complete blocks only).
    blocks: Vec<(f64, u64)>,
    partial: (f64, u64),
    /// Index of the first aligned block that counts, and of the block `partial` belongs to.
    block_base: u64,
    block_now: u64,
    active: BTreeMap<u32, Active>,
    seen: BTreeMap<u32, Seen>,
    id_base: u32,
    max_id: u32,
    found: u64,
    scratch: Vec<LiveInfo>,
    audio: Vec<f32>,
    rows: Vec<WaterRow>,
    row_acc: Vec<f32>,
    row_pool: usize,
    row_group: u64,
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

fn new_scout(spec: &WideSpectrum, fs: f64) -> RttyScout {
    RttyScout::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs, &[170.0])
}

fn new_detector(spec: &WideSpectrum, fs: f64) -> WideDetector {
    WideDetector::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs)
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

fn make_ctx<'a>(model: &'a Arc<Model>, cfg: &'a LiveConfig, gain: f64, duration_s: f64) -> Ctx<'a> {
    Ctx {
        model,
        sample_rate: cfg.sample_rate,
        gain,
        center_hz: cfg.center_hz,
        start_unix: None,
        duration_s,
        context: cfg.context.as_deref(),
        nbest: false,
        keep_events: true,
    }
}

impl LiveBand {
    /// A decoder for a stream from frame 0. Fails when the rate cannot be converted or the model cannot be used.
    pub fn new(cfg: LiveConfig, model: Arc<Model>) -> Result<Self, IqError> {
        check_decoding_rate(cfg.sample_rate)?;
        let fs = f64::from(cfg.sample_rate);
        let mut spec = WideSpectrum::new(cfg.sample_rate)?;
        spec.restart(0);
        let det = new_detector(&spec, fs);
        let mut pool = 1usize;
        while spec.n / pool > ROW_MAX_COLUMNS {
            pool *= 2;
        }
        let group = if cfg.row_hz > 0.0 {
            ((fs / spec.hop as f64 / cfg.row_hz).round() as u64).max(1)
        } else {
            1
        };
        let rtty = cfg
            .rtty
            .then(|| RttyBand::new(new_scout(&spec, fs), spec.n, spec.hop));
        Ok(LiveBand {
            cfg,
            model,
            fs,
            spec,
            det,
            hist: Vec::new(),
            hist_start: 0,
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
            scratch: Vec::new(),
            audio: Vec::new(),
            rows: Vec::new(),
            row_acc: Vec::new(),
            row_pool: pool,
            row_group: group,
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
        self.det.live_tracks_into(&mut self.scratch);
        let (min_snr, own, base) = (self.cfg.min_snr_db, self.cfg.own_bb_hz, self.id_base);
        let mut v = Vec::new();
        for info in self.scratch.iter() {
            if info.hits < MIN_HITS || min_snr.is_some_and(|m| info.snr_db_mean < m) {
                continue;
            }
            if let Some((lo, hi)) = own {
                let bb = self.det.live_median_hz(info.id).unwrap_or(info.freq_hz);
                if bb < lo || bb >= hi {
                    continue;
                }
            }
            if self
                .rtty
                .as_ref()
                .is_some_and(|r| r.covers(self.det.live_median_hz(info.id).unwrap_or(info.freq_hz)))
            {
                continue;
            }
            let id = base + info.id;
            v.push((id, info.snr_db_mean, self.active.contains_key(&id)));
        }
        if let Some(r) = &self.rtty {
            let (min_snr, own) = (self.cfg.min_snr_db, self.cfg.own_bb_hz);
            let _ = min_snr;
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

    /// The SNR of the weakest track decoded now, CW or RTTY.
    fn weakest_snr(&self) -> Option<f64> {
        self.active
            .values()
            .map(|a| a.snr)
            .chain(
                self.rtty
                    .iter()
                    .flat_map(|r| r.tracks.values().map(|t| t.snr)),
            )
            .min_by(f64::total_cmp)
    }

    /// Ends the weakest decoded tracks (reason [`CloseReason::Shed`]) until at most `n` are decoded.
    pub fn shed_to(&mut self, n: usize, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        while self.active_tracks() > n {
            let weakest = self
                .active
                .iter()
                .map(|(&id, a)| (id, a.snr))
                .chain(
                    self.rtty
                        .iter()
                        .flat_map(|r| r.tracks.iter().map(|(&id, t)| (id, t.snr))),
                )
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
                .map(|(id, _)| id);
            let Some(id) = weakest else { break };
            if id >= crate::rttyband::RTTY_ID_BASE {
                self.rtty_close(id, CloseReason::Shed, self.total, out)?;
                continue;
            }
            let lasts = self.last_hits();
            let lim = self.limit_of(&lasts, id);
            self.seen.insert(id, Seen::Skipped);
            self.close_track(id, CloseReason::Shed, Some(lim), self.total, out)?;
        }
        Ok(())
    }

    /// Seconds of the stream received so far.
    pub fn time_s(&self) -> f64 {
        self.total as f64 / self.fs
    }

    /// Number of tracks decoded now.
    pub fn active_tracks(&self) -> usize {
        self.active.len() + self.rtty.as_ref().map_or(0, |r| r.tracks.len())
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

    fn history_cap(&self) -> usize {
        (self.cfg.history_s * self.fs) as usize
    }

    /// Feeds frames; appends what happened to `out`.
    pub fn push(&mut self, frames: &[Frame], out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        if frames.is_empty() {
            return Ok(());
        }
        let first = self.total;
        self.hist.extend_from_slice(frames);
        self.total += frames.len() as u64;
        let cap = self.history_cap();
        if self.hist.len() > cap + cap / 2 {
            let drop = self.hist.len() - cap;
            self.hist.drain(..drop);
            self.hist_start += drop as u64;
        }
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
        let max_blocks = (LEVEL_SECONDS * self.fs / FEED_CHUNK as f64) as usize;
        for (k, &(i, q)) in frames.iter().enumerate() {
            let f = first + k as u64;
            let b = f / FEED_CHUNK;
            if b != self.block_now {
                if self.block_now >= self.block_base && self.blocks.len() < max_blocks {
                    self.blocks.push(self.partial);
                }
                self.partial = (0.0, 0);
                self.block_now = b;
            }
            if b >= self.block_base && self.blocks.len() < max_blocks && (i != 0.0 || q != 0.0) {
                self.partial.0 += f64::from(i) * f64::from(i) + f64::from(q) * f64::from(q);
                self.partial.1 += 1;
            }
        }
        // rows: the decisions are taken at the rows, so they do not depend on how the frames were cut
        let mut decisions: Vec<Decision> = Vec::new();
        let n = self.spec.n as u64;
        let (det, scratch, active, seen) = (
            &mut self.det,
            &mut self.scratch,
            &self.active,
            &mut self.seen,
        );
        let (max_tracks, min_snr, fs) = (self.cfg.max_tracks, self.cfg.min_snr_db, self.fs);
        let own = self.cfg.own_bb_hz;
        let hist_start = self.hist_start;
        let (blocks, block_base) = (&self.blocks, self.block_base);
        let mut slots: BTreeMap<u32, f64> = active.iter().map(|(&id, a)| (id, a.snr)).collect();
        let found = &mut self.found;
        let (rows, row_acc, pool, group, hop) = (
            &mut self.rows,
            &mut self.row_acc,
            self.row_pool,
            self.row_group,
            self.spec.hop as u64,
        );
        let with_rows = self.cfg.row_hz > 0.0;
        let center_hz = self.cfg.center_hz;
        let id_base = self.id_base;
        let max_id = &mut self.max_id;
        let mut rtty = self.rtty.take();
        let rtty_n = rtty.as_ref().map_or(0, |r| r.tracks.len());
        self.spec.process(frames, &mut |start, row| {
            det.push_row(start, row);
            let row_end = start + n;
            if let Some(r) = rtty.as_mut() {
                r.push_row(start, row);
                // a CW track under the tones of a pair is the RTTY signal's
                for (&id, a) in active.iter() {
                    if slots.contains_key(&id) && r.covers(a.work.bb_hz) {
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
                if (start / hop + 1) % group == 0 {
                    rows.push(WaterRow {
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
            det.live_tracks_into(scratch);
            for info in scratch.iter() {
                *max_id = (*max_id).max(info.id);
                let id = id_base + info.id;
                if info.hits < MIN_HITS
                    || seen.contains_key(&id) && !matches!(seen.get(&id), Some(Seen::Skipped))
                {
                    continue;
                }
                if min_snr.is_some_and(|m| info.snr_db_mean < m) {
                    continue;
                }
                let bb_hz = det.live_median_hz(info.id).unwrap_or(info.freq_hz);
                if own.is_some_and(|(lo, hi)| bb_hz < lo || bb_hz >= hi) {
                    continue;
                }
                if rtty.as_ref().is_some_and(|r| r.covers(bb_hz)) {
                    continue;
                }
                let was_skipped = seen.contains_key(&id);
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
                    let f0 = (((info.t_first - WINDOW_BEFORE_S).max(0.0) * fs).round() as u64)
                        .max(hist_start)
                        .min(start);
                    slots.insert(id, info.snr_db_mean);
                    seen.insert(id, Seen::Active);
                    decisions.push(Decision::Open {
                        id,
                        f0,
                        bb_hz,
                        snr: info.snr_db_mean,
                        t_first: info.t_first,
                        gain,
                    });
                } else {
                    let weakest = slots
                        .iter()
                        .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
                        .map(|(&i, &s)| (i, s));
                    match weakest {
                        Some((wid, ws))
                            if info.snr_db_mean > ws + SHED_MARGIN_DB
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
                            let f0 = (((info.t_first - WINDOW_BEFORE_S).max(0.0) * fs).round()
                                as u64)
                                .max(hist_start)
                                .min(start);
                            slots.insert(id, info.snr_db_mean);
                            seen.insert(id, Seen::Active);
                            decisions.push(Decision::Open {
                                id,
                                f0,
                                bb_hz,
                                snr: info.snr_db_mean,
                                t_first: info.t_first,
                                gain,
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
        });
        self.rtty = rtty;
        for d in decisions {
            self.apply(d, out)?;
        }
        self.feed_active(out)?;
        self.step_rtty(out)?;
        Ok(())
    }

    /// The time of the last hit of every live track of the detector, by (offset) id.
    fn last_hits(&mut self) -> BTreeMap<u32, f64> {
        self.det.live_tracks_into(&mut self.scratch);
        self.scratch
            .iter()
            .map(|t| (self.id_base + t.id, t.t_last))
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

    fn apply(&mut self, d: Decision, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        match d {
            Decision::Skip { id, bb_hz, snr } => {
                out.push(LiveEvent::Skipped {
                    track: id,
                    bb_hz,
                    snr_db: snr,
                });
            }
            Decision::Open {
                id,
                f0,
                bb_hz,
                snr,
                t_first,
                gain,
            } => {
                let work = Work::live(id, bb_hz, snr, f0);
                self.active.insert(
                    id,
                    Active {
                        work,
                        fed: f0,
                        snr,
                        gain,
                    },
                );
                out.push(LiveEvent::Opened {
                    track: id,
                    bb_hz,
                    rf_hz: self.cfg.center_hz.map(|c| c + bb_hz),
                    t_first,
                    snr_db: snr,
                });
            }
            Decision::Close { id, reason, f1, at } => self.close_track(id, reason, f1, at, out)?,
        }
        Ok(())
    }

    /// Feeds the history from `a.fed` up to `to` into the decoder of `a`.
    fn feed(&mut self, id: u32, to: u64, at: u64) -> Result<(), IqError> {
        let Some(mut a) = self.active.remove(&id) else {
            return Ok(());
        };
        let ctx = make_ctx(&self.model, &self.cfg, a.gain, at as f64 / self.fs);
        let mut audio = std::mem::take(&mut self.audio);
        if a.fed < self.hist_start {
            a.fed = self.hist_start; // starved: the history no longer holds it (cannot happen within the configured history)
        }
        while a.fed < to {
            let end = ((a.fed / FEED_CHUNK + 1) * FEED_CHUNK).min(to);
            let (s, e) = (
                (a.fed - self.hist_start) as usize,
                (end - self.hist_start) as usize,
            );
            a.work.advance(&ctx, a.fed, &self.hist[s..e], &mut audio)?;
            a.fed = end;
        }
        self.audio = audio;
        self.active.insert(id, a);
        Ok(())
    }

    fn feed_active(&mut self, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let ids: Vec<u32> = self.active.keys().copied().collect();
        let lasts = self.last_hits();
        for id in ids {
            // whole chunks only, on absolute frame numbers: the pieces a decoder gets do not depend on the cut of the input
            let lim = self.limit_of(&lasts, id) / FEED_CHUNK * FEED_CHUNK;
            let seg = (self.cfg.segment_s * self.fs) as u64 / FEED_CHUNK * FEED_CHUNK;
            // a segment ends on an aligned frame number, `seg` frames (rounded down to whole chunks) after its start
            while let Some(a) = self.active.get(&id) {
                let end = (a.work.f0 + seg) / FEED_CHUNK * FEED_CHUNK;
                if lim < end {
                    break;
                }
                let (bb_hz, snr, gain) = (a.work.bb_hz, a.snr, a.gain);
                self.close_track(id, CloseReason::Segment, Some(end), end, out)?;
                let work = Work::live(id, bb_hz, snr, end);
                self.active.insert(
                    id,
                    Active {
                        work,
                        fed: end,
                        snr,
                        gain,
                    },
                );
            }
            self.feed(id, lim, self.total)?;
            self.take_events(id, out);
        }
        Ok(())
    }

    fn take_events(&mut self, id: u32, out: &mut Vec<LiveEvent>) {
        if let Some(a) = self.active.get_mut(&id) {
            out.extend(
                std::mem::take(&mut a.work.pending)
                    .into_iter()
                    .map(LiveEvent::Engine),
            );
        }
    }

    /// Ends a track: feeds it up to `f1` (the end of its window; `None` = what was fed), finishes the decoder and reports.
    fn close_track(
        &mut self,
        id: u32,
        reason: CloseReason,
        f1: Option<u64>,
        at: u64,
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        let Some(a) = self.active.get(&id) else {
            return Ok(());
        };
        let end = f1.unwrap_or(a.fed).min(self.total).max(a.work.f0);
        if let Some(a) = self.active.get_mut(&id) {
            a.work.f1 = end;
        }
        self.feed(id, end, at)?;
        let Some(mut a) = self.active.remove(&id) else {
            return Ok(());
        };
        let ctx = make_ctx(&self.model, &self.cfg, a.gain, at as f64 / self.fs);
        let mut audio = std::mem::take(&mut self.audio);
        if a.work.done.is_none() {
            a.work.finish(&ctx, &mut audio);
        }
        self.audio = audio;
        out.extend(
            std::mem::take(&mut a.work.pending)
                .into_iter()
                .map(LiveEvent::Engine),
        );
        let tx = a.work.done.take().unwrap_or_default();
        out.push(LiveEvent::Closed {
            track: id,
            reason,
            tx,
        });
        Ok(())
    }

    /// Takes what the RTTY scout saw since the last call: opens and ends RTTY tracks and feeds them (T44.19).
    fn step_rtty(&mut self, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let Some(mut r) = self.rtty.take() else {
            return Ok(());
        };
        let notes = r.take_notes();
        self.rtty = Some(r);
        for note in notes {
            match note {
                Note::Appeared { id, find, at } => {
                    if let Some(r) = self.rtty.as_mut() {
                        r.pending.insert(id, (find, at));
                    }
                }
                Note::Vanished { id, at } => {
                    let waiting = self
                        .rtty
                        .as_mut()
                        .is_some_and(|r| r.pending.remove(&id).is_some());
                    if !waiting {
                        self.rtty_close(id, CloseReason::Ended, at, out)?;
                    }
                }
            }
        }
        // finds waiting for a slot or for the level
        let waiting: Vec<(u32, crate::rttyscout::RttyFind, u64)> = self
            .rtty
            .as_ref()
            .map(|r| {
                r.pending
                    .iter()
                    .map(|(&id, &(f, at))| (id, f, at))
                    .collect()
            })
            .unwrap_or_default();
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
                let weakest = self.weakest_snr();
                if self.cfg.max_tracks == 0
                    || !weakest.is_some_and(|w| {
                        f.snr_db + crate::rttyband::SNR_OFFSET_DB > w + SHED_MARGIN_DB
                    })
                {
                    continue;
                }
                let n = self.active_tracks() - 1;
                self.shed_to(n, out)?;
            }
            let f0 = (((f.t_first_s - crate::rttyband::LEAD_S).max(0.0) * self.fs).round() as u64)
                .max(self.hist_start)
                .min(at);
            if let Some(r) = self.rtty.as_mut() {
                r.pending.remove(&id);
                r.open(id, &f, f0, self.cfg.sample_rate, gain)?;
            }
            out.push(LiveEvent::Opened {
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
        for id in ids {
            self.rtty_feed(id, lim, out);
        }
        Ok(())
    }

    /// Feeds the history from where RTTY track `id` is up to frame `to` (in chunks on absolute frame numbers) and reports.
    fn rtty_feed(&mut self, id: u32, to: u64, out: &mut Vec<LiveEvent>) {
        let fs = self.fs;
        let Some(mut r) = self.rtty.take() else {
            return;
        };
        let to = to.min(self.total);
        while let Some(t) = r.tracks.get_mut(&id) {
            if t.fed < self.hist_start {
                t.fed = self.hist_start;
            }
            if t.fed >= to {
                break;
            }
            let from = t.fed;
            let end = ((from / FEED_CHUNK + 1) * FEED_CHUNK).min(to);
            let (a, b) = (
                (from - self.hist_start) as usize,
                (end - self.hist_start) as usize,
            );
            let step = r.feed(id, from, &self.hist[a..b], fs);
            Self::rtty_events(id, step, out);
        }
        self.rtty = Some(r);
    }

    fn rtty_events(id: u32, step: crate::rttyband::Step, out: &mut Vec<LiveEvent>) {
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
    fn rtty_close(
        &mut self,
        id: u32,
        reason: CloseReason,
        at: u64,
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        if !self
            .rtty
            .as_ref()
            .is_some_and(|r| r.tracks.contains_key(&id))
        {
            return Ok(());
        }
        self.rtty_feed(id, at, out);
        if let Some(r) = self.rtty.as_mut() {
            let step = r.close(id, self.fs);
            Self::rtty_events(id, step, out);
        }
        out.push(LiveEvent::Closed {
            track: id,
            reason,
            tx: Vec::new(),
        });
        Ok(())
    }

    fn end_all(&mut self, reason: CloseReason, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let ids: Vec<u32> = self.active.keys().copied().collect();
        let lasts = self.last_hits();
        for id in ids {
            let lim = self.limit_of(&lasts, id);
            self.close_track(id, reason, Some(lim), self.total, out)?;
        }
        self.end_all_rtty(reason, out)?;
        Ok(())
    }

    fn end_all_rtty(
        &mut self,
        reason: CloseReason,
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        let ids: Vec<u32> = self
            .rtty
            .as_ref()
            .map(|r| r.tracks.keys().copied().collect())
            .unwrap_or_default();
        for id in ids {
            self.rtty_close(id, reason, self.total, out)?;
        }
        Ok(())
    }

    fn restart(&mut self) {
        self.id_base += self.max_id;
        self.max_id = 0;
        self.spec.restart(self.total);
        self.det = new_detector(&self.spec, self.fs);
        self.hist.clear();
        self.hist_start = self.total;
        self.blocks.clear();
        self.partial = (0.0, 0);
        self.block_base = self.total.div_ceil(FEED_CHUNK);
        self.block_now = self.total / FEED_CHUNK;
        self.seen.clear();
        if self.rtty.is_some() {
            let sc = new_scout(&self.spec, self.fs);
            if let Some(r) = self.rtty.as_mut() {
                r.restart(sc);
            }
        }
    }

    /// `lost` frames (when known) were lost before the next frame: every track ends and the detector restarts.
    pub fn gap(&mut self, lost: Option<u64>, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        self.end_all(CloseReason::Gap, out)?;
        self.listen_stop();
        self.row_acc.clear();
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
        out.push(LiveEvent::Retune {
            at_s: self.time_s(),
            center_hz,
        });
        self.cfg.center_hz = Some(center_hz);
        self.restart();
        Ok(())
    }

    /// The stream ended: the detector closes its tracks and every decoder is finished.
    pub fn finish(&mut self, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let closed = self.det.finish();
        for t in closed {
            let id = self.id_base + t.id;
            if self.active.contains_key(&id) {
                let f1 = (((t.t_last + WINDOW_AFTER_S) * self.fs).round() as u64).min(self.total);
                self.close_track(id, CloseReason::Finish, Some(f1), self.total, out)?;
            }
        }
        let rest: Vec<u32> = self.active.keys().copied().collect();
        for id in rest {
            self.close_track(id, CloseReason::Finish, None, self.total, out)?;
        }
        self.end_all_rtty(CloseReason::Finish, out)?;
        Ok(())
    }
}
