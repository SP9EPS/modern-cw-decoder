//! RTTY in the live band (T44.19): the scout ([`RttyScout`]) finds pairs of tones in the wide spectrum; every pair found is
//! converted to audio ([`Ddc`], the pair centred on [`PITCH_HZ`], not turned over: the mark, the upper tone on the air, stays the upper one) and decoded by [`cw_rtty::RttyDecoder`]s of the usual baud rates
//! until the one that frames best is chosen. Off by default ([`crate::live::LiveConfig::rtty`]); [`crate::live::LiveBand`] owns one
//! [`RttyBand`] when it is on, keeps CW detections away from the tones of a pair and counts the RTTY tracks in its budget.

use crate::ddc::Ddc;
use crate::error::IqError;
use crate::history::History;
use crate::rttyscout::{RttyFind, RttyScout};
use crate::spectrum::{RowBuffers, WideSpectrum};
use cw_core::decoder::DecodedChar;
use cw_rtty::{Decision, RttyChar, RttyConfig, RttyDecoder};
use std::collections::BTreeMap;

/// Track numbers of RTTY tracks start here (CW track numbers stay far below).
pub const RTTY_ID_BASE: u32 = 0x4000_0000;
/// Centre of the pair in the converted audio, Hz.
pub const PITCH_HZ: f64 = 2000.0;
/// Width of the converter's filter, Hz (wide enough for 170 Hz shift at 75 Bd).
pub const WIDTH_HZ: f64 = 800.0;
/// Baud rates tried until one is chosen.
pub const BAUDS: [f64; 3] = [45.45, 50.0, 75.0];
/// Audio seconds after which the baud rate is chosen.
pub const DECIDE_S: f64 = 10.0;
/// A lower baud rate wins unless a higher one frames better by more than this fraction.
pub const BAUD_MARGIN: f64 = 0.05;
/// A CW detection this close to the middle of a pair (half the shift plus this many Hz) belongs to the RTTY signal.
pub const CW_KEEP_OUT_HZ: f64 = 40.0;
/// What the scout's SNR of a pair (the weaker tone's mean power over the floor, a tone is on half the time and smeared by the
/// keying) is raised by to be compared with the mean peak-to-floor ratio of CW tracks: the same level of a tone in a bin reads this much lower
/// (calibrated on synthetic stations, `tests/rttyband.rs`). Only the order of tracks for the shared budget depends on it.
pub const SNR_OFFSET_DB: f64 = 13.0;
/// How far before its first window a track is decoded from, seconds.
pub const LEAD_S: f64 = 3.0;

/// The decoding of one pair.
pub struct RttyTrack {
    /// Track number.
    pub id: u32,
    /// Number of the find.
    pub find: u32,
    /// Baseband frequency of the middle of the pair, Hz.
    pub bb_hz: f64,
    /// Shift, Hz.
    pub shift_hz: f64,
    /// The weaker tone over the floor when found, dB.
    pub snr: f64,
    /// First frame fed.
    pub f0: u64,
    /// First frame not yet fed.
    pub fed: u64,
    /// Gain of the converter.
    pub gain: f64,
    ddc: Ddc,
    decs: Vec<RttyDecoder>,
    /// Characters of the decoders until one is chosen.
    held: Vec<Vec<RttyChar>>,
    chosen: Option<usize>,
    audio_s: f64,
}

impl RttyTrack {
    /// The baud rate once chosen.
    pub fn baud(&self) -> Option<f64> {
        self.chosen.map(|i| BAUDS[i])
    }
}

/// What a step of a track produced.
pub struct Step {
    /// Characters in stream time (seconds).
    pub chars: Vec<DecodedChar>,
    /// The baud rate when it was chosen in this step.
    pub chosen: Option<f64>,
}

/// What the scout saw, in the order of the rows (so the outcome does not depend on how the input was cut).
#[derive(Clone, Debug)]
pub enum Note {
    /// A pair was confirmed.
    Appeared {
        /// Track number.
        id: u32,
        /// The find.
        find: RttyFind,
        /// The frame at the end of the row.
        at: u64,
    },
    /// A pair is gone.
    Vanished {
        /// Track number.
        id: u32,
        /// The frame at the end of the row.
        at: u64,
    },
}

/// The RTTY part of a band.
pub struct RttyBand {
    scout: RttyScout,
    /// The rows of the scout, from the same frames as those of the CW detector.
    spec: WideSpectrum,
    row: RowBuffers,
    finds: Vec<RttyFind>,
    ids: BTreeMap<u32, u32>,
    /// What happened since the last [`RttyBand::take_notes`].
    notes: Vec<Note>,
    /// Finds waiting for a free slot or the level: `(track number) -> (find, frame it was confirmed at)`.
    pub pending: BTreeMap<u32, (RttyFind, u64)>,
    pub(crate) resume_at: BTreeMap<u32, u64>,
    /// Tracks decoded now by track number.
    pub tracks: BTreeMap<u32, RttyTrack>,
    next_id: u32,
    usable_hz: f64,
    max_pairs: usize,
}

impl RttyBand {
    /// For a stream of `sample_rate`, looking only at `|f| <= usable_hz`.
    pub fn new(sample_rate: u32, usable_hz: f64) -> Result<Self, IqError> {
        Self::with_max_pairs(sample_rate, usable_hz, crate::rttyscout::MAX_PAIRS)
    }

    pub(crate) fn with_max_pairs(
        sample_rate: u32,
        usable_hz: f64,
        max_pairs: usize,
    ) -> Result<Self, IqError> {
        let spec = RttyScout::spectrum(sample_rate)?;
        Ok(RttyBand {
            scout: RttyScout::with_max_pairs(&spec, usable_hz, max_pairs),
            max_pairs,
            usable_hz,
            spec,
            row: RowBuffers::default(),
            finds: Vec::new(),
            ids: BTreeMap::new(),
            notes: Vec::new(),
            pending: BTreeMap::new(),
            resume_at: BTreeMap::new(),
            tracks: BTreeMap::new(),
            next_id: RTTY_ID_BASE,
        })
    }

    /// A new scout from frame `at` on, after a gap or a retune (the tracks must have been ended).
    pub(crate) fn restart(&mut self, at: u64) {
        self.scout = RttyScout::with_max_pairs(&self.spec, self.usable_hz, self.max_pairs);
        self.spec.restart(at);
        self.finds.clear();
        self.ids.clear();
        self.notes.clear();
        self.pending.clear();
        self.resume_at.clear();
        self.tracks.clear();
    }

    /// The rows of the scout that end by frame `until`, from the frames in `hist`.
    pub(crate) fn follow(&mut self, hist: &History, until: u64) {
        while self.spec.next_start() + self.spec.n as u64 <= until {
            let Some(start) = self.spec.next_row(hist, &mut self.row) else {
                break;
            };
            if self.scout.push_row(start, &self.row.row) {
                self.note(start + self.spec.n as u64);
            }
        }
    }

    /// Compares the finds at frame `at` with those before.
    fn note(&mut self, at: u64) {
        let now = self.scout.finds();
        let current: std::collections::BTreeSet<_> = now.iter().map(|f| f.id).collect();
        for f in &self.finds {
            if !current.contains(&f.id) {
                if let Some(id) = self.ids.remove(&f.id) {
                    self.notes.push(Note::Vanished { id, at });
                }
            }
        }
        for f in &now {
            if !self.ids.contains_key(&f.id) {
                self.next_id += 1;
                self.ids.insert(f.id, self.next_id);
                self.notes.push(Note::Appeared {
                    id: self.next_id,
                    find: *f,
                    at,
                });
            }
        }
        self.finds = now;
    }

    /// Takes what the scout saw.
    pub fn take_notes(&mut self) -> Vec<Note> {
        std::mem::take(&mut self.notes)
    }

    pub(crate) fn refresh_levels(&mut self) {
        for find in &self.finds {
            let Some(id) = self.ids.get(&find.id) else {
                continue;
            };
            if let Some((pending, _)) = self.pending.get_mut(id) {
                pending.snr_db = find.snr_db;
            }
            if let Some(track) = self.tracks.get_mut(id) {
                track.snr = find.snr_db + SNR_OFFSET_DB;
            }
        }
    }

    pub(crate) fn queue_again(&mut self, id: u32, at: u64) {
        if let Some(find) = self.finds.iter().find(|f| self.ids.get(&f.id) == Some(&id)) {
            self.pending.insert(id, (*find, at));
            self.resume_at.insert(id, at);
        }
    }

    /// The pairs confirmed now: `(track number, weaker tone over the floor in dB, middle in baseband Hz)`.
    pub fn listing(&self) -> Vec<(u32, f64, f64)> {
        self.finds
            .iter()
            .filter_map(|f| {
                self.ids
                    .get(&f.id)
                    .map(|&id| (id, f.snr_db + SNR_OFFSET_DB, f.center_bb_hz))
            })
            .collect()
    }

    /// Whether baseband frequency `bb_hz` lies on a pair (a CW detection there is the RTTY signal's).
    pub fn covers(&self, bb_hz: f64) -> bool {
        self.finds
            .iter()
            .any(|f| (bb_hz - f.center_bb_hz).abs() <= f.shift_hz / 2.0 + CW_KEEP_OUT_HZ)
    }

    /// Starts decoding a find from frame `f0`.
    pub fn open(
        &mut self,
        id: u32,
        f: &RttyFind,
        f0: u64,
        sample_rate: u32,
        gain: f64,
    ) -> Result<(), IqError> {
        let ddc = Ddc::new(sample_rate, f.center_bb_hz, PITCH_HZ, WIDTH_HZ, gain)?;
        let mut decs = Vec::new();
        for &baud in &BAUDS {
            let cfg = RttyConfig {
                center_hz: PITCH_HZ,
                shift_hz: f.shift_hz,
                baud,
                // the decoder has the mark below the space, as on the lower sideband; on the air it is above
                reverse: true,
                usos: true,
            };
            decs.push(
                RttyDecoder::new(&cfg, Decision::default())
                    .map_err(|e| IqError::Invalid(format!("RTTY decoder: {e}")))?,
            );
        }
        self.tracks.insert(
            id,
            RttyTrack {
                id,
                find: f.id,
                bb_hz: f.center_bb_hz,
                shift_hz: f.shift_hz,
                snr: f.snr_db + SNR_OFFSET_DB,
                f0,
                fed: f0,
                gain,
                ddc,
                decs,
                held: vec![Vec::new(); BAUDS.len()],
                chosen: None,
                audio_s: 0.0,
            },
        );
        Ok(())
    }

    /// Feeds `frames` (starting at frame `at`) to track `id`.
    pub fn feed(&mut self, id: u32, at: u64, frames: &[(f32, f32)], fs: f64) -> Step {
        let Some(t) = self.tracks.get_mut(&id) else {
            return Step {
                chars: Vec::new(),
                chosen: None,
            };
        };
        t.feed(at, frames, fs, &mut Vec::new())
    }

    /// Ends track `id`: flushes the converter and the decoders.
    pub fn close(&mut self, id: u32, fs: f64) -> Step {
        let mut step = Step {
            chars: Vec::new(),
            chosen: None,
        };
        let Some(mut t) = self.tracks.remove(&id) else {
            return step;
        };
        let mut audio = Vec::new();
        t.ddc.finish(&mut audio);
        let t0 = t.f0 as f64 / fs;
        t.run(&audio, &mut step, t0, true);
        step
    }
}

impl RttyTrack {
    pub(crate) fn feed(
        &mut self,
        at: u64,
        frames: &[(f32, f32)],
        fs: f64,
        audio: &mut Vec<f32>,
    ) -> Step {
        let mut step = Step {
            chars: Vec::new(),
            chosen: None,
        };
        audio.clear();
        self.ddc.process(frames, audio);
        self.fed = at + frames.len() as u64;
        self.run(audio, &mut step, self.f0 as f64 / fs, false);
        step
    }

    /// Runs `audio` through the decoders; `end` = the stream ended, so the baud rate is chosen now and the rest is flushed.
    fn run(&mut self, audio: &[f32], step: &mut Step, t0: f64, end: bool) {
        self.audio_s += audio.len() as f64 / 8000.0;
        for (i, d) in self.decs.iter_mut().enumerate() {
            if self.chosen.is_some_and(|c| c != i) {
                continue;
            }
            let mut out = Vec::new();
            d.process(audio, &mut out);
            if end {
                d.flush(&mut out);
            }
            self.held[i].extend(out);
        }
        if self.chosen.is_none() && (self.audio_s >= DECIDE_S || end) {
            let mut best = 0usize;
            let mut best_score = f64::MIN;
            for (i, d) in self.decs.iter().enumerate() {
                let s = d.stats();
                let total = (s.frames + s.framing_errors) as f64;
                let score = if total > 0.0 {
                    s.frames as f64 / total
                } else {
                    0.0
                };
                if i == 0 || score > best_score + BAUD_MARGIN {
                    best = i;
                    best_score = score;
                }
            }
            self.chosen = Some(best);
            step.chosen = Some(BAUDS[best]);
        }
        if let Some(c) = self.chosen {
            for ch in self.held[c].drain(..) {
                if let Some(mut d) = ch.decoded() {
                    d.time_s += t0;
                    step.chars.push(d);
                }
            }
            for (i, h) in self.held.iter_mut().enumerate() {
                if i != c {
                    h.clear();
                }
            }
        }
    }
}
