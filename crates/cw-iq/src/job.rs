//! The scan and the decoding of the tracks of an IQ file as one job in steps (T43.4a, M43): [`IqJob`] scans a file (the
//! spectrum pass, from the statistics the caller already has), then decodes the tracks of a selection and hands the events of
//! the engines of the tracks out as they come, in the time of the file, so that a program can play them as if the channels
//! were live. The caller steps it from a thread (a flag between the steps stops it) or, where there are no threads, from a
//! timer. The transmissions are those of [`crate::decode::decode_tracks`] (`iq scan` then `iq decode`): the same code runs.

use crate::decode::{mark_gaps, DecodeOptions, DecodeRun, TrackEvent, TracksDecoded};
use crate::error::IqError;
use crate::iqfile::{IqMeta, IqReader};
use crate::progress::{no_progress, Phase, Progress};
use crate::scan::{track_line, ScanRun, TrackLine};
use crate::stats::FileStats;
use crate::trackdec::{AfcRange, TrackContext};
use cw_decode::Model;
use std::io::{Read, Seek};
use std::sync::Arc;

/// What a call of [`IqJob::step`] says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JobStep {
    /// More to do; the pass that is running and how far it is ([`Phase::Spectrum`] for the scan, [`Phase::Decode`] or
    /// [`Phase::Chains`] for the decoding).
    More(Progress),
    /// Everything is done; call [`IqJob::finish`].
    Done,
}

/// What a job scans and decodes.
#[derive(Clone, Debug, Default)]
pub struct JobOptions {
    /// Only tracks overlapping this stretch, decoded within it (seconds from the first frame).
    pub from_s: Option<f64>,
    /// See `from_s`.
    pub to_s: Option<f64>,
    /// Only tracks whose baseband frequency lies in this range, Hz (the selected sub-band); the scan is always of the whole band.
    pub band_hz: Option<(f64, f64)>,
    /// Only tracks with a peak-to-floor ratio of at least this many dB.
    pub min_snr_db: Option<f64>,
    /// Threads for the tracks of a block (the result does not depend on it); 0 is taken as 1.
    pub jobs: usize,
    /// Context of the decoders; `None` = decoding without context.
    pub context: Option<Arc<TrackContext>>,
    /// Keep the events of the engines of the tracks for [`IqJob::take_events`].
    pub keep_events: bool,
}

enum State {
    Scan(Box<ScanRun>),
    Decode(Box<DecodeRun>),
    Done,
}

/// A scan and a decoding in steps. Create with [`IqJob::new`], call [`IqJob::step`] until it says [`JobStep::Done`] (or stop
/// earlier), take the events with [`IqJob::take_events`] after every step, end with [`IqJob::finish`].
pub struct IqJob<R: Read + Seek + Send> {
    reader: IqReader<R>,
    meta: IqMeta,
    stats: FileStats,
    model: Arc<Model>,
    opts: JobOptions,
    state: State,
    tracks: Vec<TrackLine>,
    scanned: bool,
    events: Vec<TrackEvent>,
}

/// How many of the `tracks` the decoding has been through up to `frontier_s` (the track ends at or before that time): what a stopped
/// run can say it decoded.
pub fn tracks_done(tracks: &[TrackLine], frontier_s: f64) -> usize {
    tracks.iter().filter(|t| t.t_last <= frontier_s).count()
}

/// Frames the next step works on at least, when the caller gives none (about 1.5 s of a 96 kHz file).
pub const MIN_STEP_FRAMES: u64 = 1 << 17;

impl<R: Read + Seek + Send> IqJob<R> {
    /// Starts a job on `reader` with the statistics of the same file (`file_stats`, or those of the index pass of the pyramid).
    /// Nothing is read yet but the first frame position.
    pub fn new(
        mut reader: IqReader<R>,
        stats: FileStats,
        model: Arc<Model>,
        opts: JobOptions,
    ) -> Result<Self, IqError> {
        let meta = reader.meta().clone();
        let scan = ScanRun::new(&mut reader, stats.clone())?;
        Ok(IqJob {
            reader,
            meta,
            stats,
            model,
            opts,
            state: State::Scan(Box::new(scan)),
            tracks: Vec::new(),
            scanned: false,
            events: Vec::new(),
        })
    }

    /// Works on about `max_frames` frames of the file (at least one block) and says how far the job is.
    pub fn step(&mut self, max_frames: u64) -> Result<JobStep, IqError> {
        let mut worked = 0u64;
        loop {
            match &mut self.state {
                State::Scan(run) => {
                    let before = run.progress().0;
                    let done = run.step(&mut self.reader)?;
                    let (d, total) = run.progress();
                    worked += d - before;
                    if done {
                        self.end_scan()?;
                        continue;
                    }
                    if worked >= max_frames {
                        return Ok(JobStep::More(Progress {
                            phase: Phase::Spectrum,
                            done: d,
                            total,
                        }));
                    }
                }
                State::Decode(run) => {
                    let before = run.progress().0;
                    let done = run.step(&mut self.reader, &mut no_progress)?;
                    let (d, total) = run.progress();
                    worked += d.saturating_sub(before);
                    if self.opts.keep_events {
                        self.events.extend(run.take_events());
                    }
                    if done {
                        return Ok(JobStep::Done);
                    }
                    if worked >= max_frames {
                        return Ok(JobStep::More(Progress {
                            phase: Phase::Decode,
                            done: d,
                            total,
                        }));
                    }
                }
                State::Done => return Ok(JobStep::Done),
            }
        }
    }

    /// Ends the scan: the tracks (all of them) and the decoding of the selected ones starts.
    fn end_scan(&mut self) -> Result<(), IqError> {
        let State::Scan(run) = std::mem::replace(&mut self.state, State::Done) else {
            return Ok(());
        };
        let found = run.finish();
        self.tracks = found
            .tracks
            .iter()
            .map(|t| track_line(t, &self.meta, &self.stats.gaps))
            .collect();
        self.scanned = true;
        let selected: Vec<TrackLine> = self
            .tracks
            .iter()
            .filter(|t| {
                self.opts
                    .band_hz
                    .is_none_or(|(lo, hi)| t.bb_hz >= lo && t.bb_hz <= hi)
            })
            .cloned()
            .collect();
        let dec = DecodeOptions {
            from_s: self.opts.from_s,
            to_s: self.opts.to_s,
            min_snr_db: self.opts.min_snr_db,
            jobs: self.opts.jobs,
            context: self.opts.context.clone(),
            nbest: false,
            keep_events: self.opts.keep_events,
            afc: AfcRange::default(),
        };
        let run = DecodeRun::new(&mut self.reader, &selected, &self.model, &dec)?;
        self.state = State::Decode(Box::new(run));
        Ok(())
    }

    /// The tracks of the whole band, once the scan is over (`None` before): what `iq scan` writes.
    pub fn tracks(&self) -> Option<&[TrackLine]> {
        self.scanned.then_some(self.tracks.as_slice())
    }

    /// The tracks that are decoded (the selection: stretch, sub-band, level, at least [`crate::decode::MIN_HITS`] hits); empty
    /// before the scan is over.
    pub fn decoding_tracks(&self) -> &[TrackLine] {
        match &self.state {
            State::Decode(run) => run.tracks(),
            _ => &[],
        }
    }

    /// The time in the file, seconds, up to which the events of the tracks are final (0 before the decoding starts); a revision
    /// of a transmission can still come for an earlier time.
    pub fn decode_frontier_s(&self) -> f64 {
        match &self.state {
            State::Decode(run) => run.frontier_s(),
            _ => 0.0,
        }
    }

    /// The events of the engines of the tracks that came since the last call (with [`JobOptions::keep_events`]), in file time:
    /// as the tracks gave them, so sort by `(time_s, track)` to play them.
    pub fn take_events(&mut self) -> Vec<TrackEvent> {
        std::mem::take(&mut self.events)
    }

    /// The transmissions of what is decoded, as `iq decode` writes them (also after a stop: the tracks that were not
    /// finished have none), with the recording gaps marked. Before the scan is over there is nothing.
    pub fn finish(self) -> TracksDecoded {
        let State::Decode(run) = self.state else {
            return TracksDecoded {
                tx: Vec::new(),
                decoded: 0,
                few_hits: 0,
                unmatched: 0,
                memory: crate::decode::MemoryChains::default(),
                nbest: Vec::new(),
            };
        };
        let mut out = run.finish();
        mark_gaps(&mut out.tx, &self.stats.gaps, self.meta.sample_rate);
        out
    }
}
