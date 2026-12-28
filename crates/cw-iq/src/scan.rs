//! Detection of the tracks of a whole IQ file (T20.6, SPEC §12.9): the streaming scan. Writing the `*.tracks.jsonl` and
//! `*.scan.json` files and the test-day guard stay in `cw-wide`.

use crate::detect::{WideDetector, WideTrack, INSTANT_GATE_DB};
use crate::error::IqError;
use crate::iqfile::{IqMeta, IqReader};
use crate::progress::{Flow, Phase, Progress};
use crate::spectrum::{WideSpectrum, USABLE_FRACTION};
use crate::stats::{
    file_stats_progress, gaps_overlapping, overlaps, zero_intervals, FileStats, Gap,
};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek};

/// Frames read per block.
const BLOCK: usize = 1 << 17;

/// The usable half-band from the `filter` attribute (`-49000,+49000`) less 500 Hz, if present.
pub fn usable_from_filter(m: &IqMeta) -> Option<f64> {
    let f = m.xattr.get("filter")?;
    let (lo, hi) = f.split_once(',')?;
    let lo: f64 = lo.trim().parse().ok()?;
    let hi: f64 = hi.trim().parse().ok()?;
    let u = lo.abs().min(hi.abs()) - 500.0;
    (u > 0.0).then_some(u)
}

/// A track line (`ev` first).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackLine {
    /// Always `track`.
    pub ev: String,
    /// Identifier.
    pub id: u32,
    /// First hit, seconds from the first frame.
    pub t_first: f64,
    /// Last hit, seconds.
    pub t_last: f64,
    /// Median baseband frequency, Hz.
    pub bb_hz: f64,
    /// Lowest baseband frequency, Hz.
    pub bb_min_hz: f64,
    /// Highest baseband frequency, Hz.
    pub bb_max_hz: f64,
    /// Nominal radio frequency `center_hz + bb_hz` (no clock correction).
    pub rf_hz: Option<f64>,
    /// Largest peak-to-floor ratio, dB.
    pub snr_db_max: f64,
    /// Mean peak-to-floor ratio, dB.
    pub snr_db_mean: f64,
    /// Number of hits.
    pub hits: u32,
    /// The recording gaps (SPEC §12.8) that overlap `[t_first, t_last]`, as
    /// `[start, length]` in seconds from the first frame; absent from the file when there is none
    /// (T20.18).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<[f64; 2]>,
    /// The tone over time when the station moved, `[seconds, Hz]` ([`WideTrack::moves`]); absent from the file when it stood still, as in
    /// the files of before (T70.6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<[f64; 2]>,
}

/// Gives `tracks` the nominal radio frequencies of a centre frequency that is not in the file (the user typed it), or takes them away (`None`).
pub fn set_center(tracks: &mut [TrackLine], center_hz: Option<f64>) {
    for t in tracks {
        t.rf_hz = center_hz.map(|c| c + t.bb_hz);
    }
}

/// The gaps overlapping `[t_first, t_last]` as `[start, length]` pairs in seconds.
pub fn gaps_of_track(gaps: &[Gap], sample_rate: u32, t_first: f64, t_last: f64) -> Vec<[f64; 2]> {
    let fs = f64::from(sample_rate);
    gaps.iter()
        .filter(|g| gaps_overlapping(std::slice::from_ref(g), sample_rate, t_first, t_last).0 > 0)
        .map(|g| [g.frame as f64 / fs, g.frames as f64 / fs])
        .collect()
}

/// The track line of a detected track (what `iq scan` writes): the nominal radio frequency from the file's centre and the gaps
/// that overlap the track.
pub fn track_line(t: &WideTrack, meta: &IqMeta, gaps: &[Gap]) -> TrackLine {
    TrackLine {
        ev: "track".into(),
        id: t.id,
        t_first: t.t_first,
        t_last: t.t_last,
        bb_hz: t.bb_hz,
        bb_min_hz: t.bb_min_hz,
        bb_max_hz: t.bb_max_hz,
        rf_hz: meta.center_hz.map(|c| c + t.bb_hz),
        snr_db_max: t.snr_db_max,
        snr_db_mean: t.snr_db_mean,
        hits: t.hits,
        gaps: gaps_of_track(gaps, meta.sample_rate, t.t_first, t.t_last),
        moves: t.moves.clone(),
    }
}

/// What a scan found.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanResult {
    /// The tracks, sorted by `(t_first, bb_hz, id)`.
    pub tracks: Vec<WideTrack>,
    /// FFT length.
    pub fft: usize,
    /// Hop, frames.
    pub hop: usize,
    /// Rows analysed.
    pub rows_used: u64,
    /// Rows skipped.
    pub rows_skipped: u64,
    /// The gaps of the file as `iq check` lists them (first `MAX_GAPS_LISTED`).
    pub gaps: Vec<Gap>,
    /// Number of all gaps.
    pub gap_count: u64,
    /// Frames in all gaps.
    pub gap_frames: u64,
}

/// Detects the tracks of the whole file (two passes: zero runs, then the spectrum). `progress` is called after every
/// block of both passes ([`Phase::Stats`], then [`Phase::Spectrum`]); [`Flow::Cancel`] ends the scan with
/// [`IqError::Cancelled`] (use [`crate::progress::no_progress`] for none). Nothing is read but the file; the result does
/// not depend on the source of the reader or on `progress`.
pub fn scan_reader<R: Read + Seek>(
    reader: &mut IqReader<R>,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<ScanResult, IqError> {
    scan_reader_gate(reader, INSTANT_GATE_DB, progress)
}

/// [`scan_reader`] with another instantaneous gate of the detector (T70.6, for measurements).
pub fn scan_reader_gate<R: Read + Seek>(
    reader: &mut IqReader<R>,
    gate_db: f64,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<ScanResult, IqError> {
    let stats = file_stats_progress(reader, progress)?;
    let mut run = ScanRun::new(reader, stats)?;
    run.det.set_instant_gate_db(gate_db);
    while !run.step(reader)? {
        let (done, total) = run.progress();
        if progress(Progress {
            phase: Phase::Spectrum,
            done,
            total,
        }) == Flow::Cancel
        {
            return Err(IqError::Cancelled);
        }
    }
    Ok(run.finish())
}

/// The spectrum pass of the scan in steps (T43.4a): one block of the file per [`ScanRun::step`], so that a caller that
/// cannot wait for a whole pass (a page) can go on between the steps. [`scan_reader`] is this run to its end after the
/// statistics pass; the result is the same whatever the caller does between the steps.
pub struct ScanRun {
    meta: IqMeta,
    stats: FileStats,
    intervals: Vec<(u64, u64)>,
    spec: WideSpectrum,
    det: WideDetector,
    used: u64,
    skipped: u64,
    tracks: Vec<WideTrack>,
    done: u64,
    buf: Vec<(f32, f32)>,
    eof: bool,
}

impl ScanRun {
    /// Starts the pass over the file `reader` reads, with the statistics of the same file (`file_stats`, or the ones the index
    /// pass of the pyramid made); the reader is put at the first frame.
    pub fn new<R: Read + Seek>(
        reader: &mut IqReader<R>,
        stats: FileStats,
    ) -> Result<Self, IqError> {
        let meta = reader.meta().clone();
        let intervals = zero_intervals(&stats, meta.frames);
        let mut spec = WideSpectrum::new(meta.sample_rate)?;
        let fs = f64::from(meta.sample_rate);
        let usable = usable_from_filter(&meta).unwrap_or(USABLE_FRACTION * fs);
        let det = WideDetector::new(fs, spec.n, spec.hop, usable);
        reader.seek(0)?;
        spec.restart(0);
        Ok(ScanRun {
            meta,
            stats,
            intervals,
            spec,
            det,
            used: 0,
            skipped: 0,
            tracks: Vec::new(),
            done: 0,
            buf: Vec::with_capacity(BLOCK),
            eof: false,
        })
    }

    /// Frames read so far and frames in the file.
    pub fn progress(&self) -> (u64, u64) {
        (self.done, self.meta.frames)
    }

    /// Reads and analyses the next block; `true` when the file is at its end (call [`ScanRun::finish`] then).
    pub fn step<R: Read + Seek>(&mut self, reader: &mut IqReader<R>) -> Result<bool, IqError> {
        if self.eof {
            return Ok(true);
        }
        self.buf.clear();
        if reader.read(&mut self.buf, BLOCK)? == 0 {
            self.eof = true;
            return Ok(true);
        }
        self.done += self.buf.len() as u64;
        let n = self.spec.n as u64;
        let (intervals, det) = (&self.intervals, &mut self.det);
        let (used, skipped) = (&mut self.used, &mut self.skipped);
        self.spec.process(&self.buf, &mut |start, row| {
            if overlaps(intervals, start, start + n) {
                *skipped += 1;
            } else {
                *used += 1;
                det.push_row(start, row);
            }
        });
        self.tracks.extend(self.det.take_closed());
        Ok(false)
    }

    /// The tracks that are closed so far (not sorted): what the pass has found until now.
    pub fn found(&self) -> &[WideTrack] {
        &self.tracks
    }

    /// Ends the pass (also before the end of the file: the tracks still open are closed where the data stop).
    pub fn finish(mut self) -> ScanResult {
        self.tracks.extend(self.det.finish());
        self.tracks.sort_by(|a, b| {
            a.t_first
                .total_cmp(&b.t_first)
                .then(a.bb_hz.total_cmp(&b.bb_hz))
                .then(a.id.cmp(&b.id))
        });
        ScanResult {
            tracks: self.tracks,
            fft: self.spec.n,
            hop: self.spec.hop,
            rows_used: self.used,
            rows_skipped: self.skipped,
            gaps: self.stats.gaps,
            gap_count: self.stats.gap_count,
            gap_frames: self.stats.gap_frames,
        }
    }
}
