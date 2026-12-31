use crate::budget::share_capped;
use crate::config::SkimSetConfig;
use crate::error::SkimError;
use cw_decode::Model;
use cw_iq::bandpool::{rank_bands, BandPool, BandStep};
use cw_iq::governor::Governor;
use cw_iq::live::{Frame, LiveBand, LiveConfig, LiveEvent};
use cw_iq::IqError;
use std::collections::VecDeque;
use std::sync::Arc;

/// Steps per second of a stream: a block is 0.1 s.
pub const BLOCKS_PER_S: u32 = 10;
/// Most seconds of a stream that wait in the queue of a band.
pub const MAX_QUEUE_S: f64 = 30.0;
/// In [`SkimSet::step_live`]: a band whose block is missing this long after another band's block is left out of the step.
pub const LATE_AFTER_S: f64 = 0.3;
/// In [`SkimSet::step_live`]: a band without data this long has its tracks ended and its decoders returned to the budget.
pub const SILENT_AFTER_S: f64 = 3.0;
/// Most hits kept per track for its median frequency: exact for the first 8.7 minutes of a track, bounded after.
pub const HITS_KEPT: usize = cw_iq::live::CONTINUOUS_HITS_KEPT;
/// Tolerance of the comparisons of the caller's times, s.
const TIME_EPS_S: f64 = 1e-6;

/// An event of one band.
#[derive(Clone, Debug)]
pub struct SetEvent {
    /// Number of the band (position in [`SkimSetConfig::bands`]).
    pub band: usize,
    /// What the band reported (tracks are numbered per band).
    pub event: LiveEvent,
}

/// What one band is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct BandStatus {
    /// Name of the band.
    pub name: String,
    /// Tracks that are heard now and could be decoded (`waiting + decoded`).
    pub found: usize,
    /// Of them, the ones without a decoder.
    pub waiting: usize,
    /// Tracks decoded now.
    pub decoded: usize,
    /// Seconds of the stream that wait to be decoded.
    pub queued_s: f64,
    /// The time of the caller ([`SkimSet::step_live`]) of the last data, when the band has been silent for [`SILENT_AFTER_S`].
    pub silent_since: Option<f64>,
    /// The band has ended and is finished.
    pub ended: bool,
}

/// What the set is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct SetStatus {
    /// Decoders allowed now (below the configured number while the machine is overloaded).
    pub budget: usize,
    /// One entry per band, in the order of the configuration.
    pub bands: Vec<BandStatus>,
}

/// One band with its queue.
struct Stream {
    name: String,
    band: LiveBand,
    rate: u32,
    /// Frames of a block (0.1 s).
    block: usize,
    queue: VecDeque<Frame>,
    /// Gaps still to be applied: `(number of the frame they come before, frames lost)`, ascending.
    gaps: VecDeque<(u64, Option<u64>)>,
    /// Frames pushed and taken out of the queue so far.
    pushed: u64,
    taken: u64,
    /// The block of the current step.
    buf: Vec<Frame>,
    ended: bool,
    finished: bool,
    /// Live stepping: frames seen at the last call, the time of the last data, since when it is silent, whether the steps no
    /// longer wait for it, and since when it has a block ready.
    seen: u64,
    last_data: Option<f64>,
    silent_since: Option<f64>,
    late: bool,
    ready_since: Option<f64>,
}

/// What a step takes from a band.
#[derive(Clone, Copy, Default)]
struct Take {
    /// Frames looked at.
    frames: usize,
    /// A gap after them.
    gap: Option<Option<u64>>,
    /// The stream is over: the band is finished.
    finish: bool,
}

impl Stream {
    /// Frames before the next gap.
    fn before_gap(&self) -> u64 {
        self.gaps
            .front()
            .map_or(self.pushed, |g| g.0)
            .saturating_sub(self.taken)
    }

    /// There is something for a step: a whole block, what is left before a gap, or the end of an ended stream.
    fn ready(&self) -> bool {
        !self.finished
            && (self.before_gap() >= self.block as u64 || !self.gaps.is_empty() || self.ended)
    }

    fn queued_s(&self) -> f64 {
        self.queue.len() as f64 / f64::from(self.rate)
    }

    fn take(&mut self) -> Take {
        self.buf.clear();
        if !self.ready() {
            return Take::default();
        }
        let n = self.before_gap().min(self.block as u64) as usize;
        self.buf.extend(self.queue.drain(..n));
        self.taken += n as u64;
        let mut take = Take {
            frames: n,
            ..Take::default()
        };
        // a gap after a whole block waits for the next step: it may not have been known when the block was taken
        if n < self.block && self.gaps.front().is_some_and(|g| g.0 == self.taken) {
            take.gap = self.gaps.pop_front().map(|g| g.1);
        }
        take.finish = n == 0 && take.gap.is_none() && self.ended;
        take
    }

    fn add_gap(&mut self, lost: Option<u64>) {
        match self.gaps.back_mut() {
            // two gaps with nothing between them are one
            Some(g) if g.0 == self.pushed => {
                g.1 = g.1.zip(lost).map(|(a, b)| a.saturating_add(b));
            }
            _ => self.gaps.push_back((self.pushed, lost)),
        }
    }
}

/// Decoders of several streams with one budget; see the [crate documentation](crate).
pub struct SkimSet {
    max_tracks: usize,
    per_band_max: usize,
    streams: Vec<Stream>,
    pool: BandPool,
    governor: Governor,
    /// The budget of the last step.
    budget: usize,
}

impl SkimSet {
    /// A set for the streams of `cfg`, each from frame 0.
    pub fn new(cfg: SkimSetConfig, model: Arc<Model>) -> Result<SkimSet, SkimError> {
        Self::build(cfg, Some(model))
    }

    /// Opens an RTTY-only set without a CW model.
    pub fn new_rtty(mut cfg: SkimSetConfig) -> Result<SkimSet, SkimError> {
        cfg.rtty = true;
        Self::build(cfg, None)
    }

    fn build(cfg: SkimSetConfig, model: Option<Arc<Model>>) -> Result<SkimSet, SkimError> {
        cfg.validate()?;
        let mut streams = Vec::with_capacity(cfg.bands.len());
        for b in &cfg.bands {
            let mut live = LiveConfig::new(b.sample_rate, Some(b.center_hz));
            live.max_tracks = 0;
            live.rtty_only = cfg.rtty;
            live.hits_kept = Some(HITS_KEPT);
            live.min_snr_db = cfg.min_snr_db;
            live.context = cfg.context.clone();
            live.own_bb_hz = b
                .owned_hz
                .map(|(lo, hi)| (lo - b.center_hz, hi - b.center_hz));
            let block = (b.sample_rate / BLOCKS_PER_S) as usize;
            streams.push(Stream {
                name: b.name.clone(),
                band: if cfg.rtty {
                    LiveBand::new_rtty(live)?
                } else {
                    let model = model.as_ref().ok_or_else(|| {
                        SkimError::Config("CW skimmer requires a CW model".into())
                    })?;
                    LiveBand::new(live, model.clone())?
                },
                rate: b.sample_rate,
                block,
                queue: VecDeque::new(),
                gaps: VecDeque::new(),
                pushed: 0,
                taken: 0,
                buf: Vec::with_capacity(block),
                ended: false,
                finished: false,
                seen: 0,
                last_data: None,
                silent_since: None,
                late: false,
                ready_since: None,
            });
        }
        Ok(SkimSet {
            max_tracks: cfg.max_tracks,
            per_band_max: cfg.per_band_max.unwrap_or(cfg.max_tracks),
            streams,
            pool: BandPool::new(cfg.workers),
            governor: Governor::new(cfg.max_tracks),
            budget: cfg.max_tracks,
        })
    }

    fn open(&mut self, band: usize) -> Result<&mut Stream, SkimError> {
        let s = self
            .streams
            .get_mut(band)
            .ok_or(SkimError::UnknownBand(band))?;
        if s.ended {
            return Err(SkimError::Ended(band));
        }
        Ok(s)
    }

    /// Queues the next frames of a band. At most [`MAX_QUEUE_S`] seconds wait; frames that do not fit are refused as a whole
    /// ([`SkimError::QueueFull`]), so memory does not grow while nobody steps.
    pub fn push(&mut self, band: usize, frames: &[Frame]) -> Result<(), SkimError> {
        let s = self.open(band)?;
        if s.queue.len() + frames.len() > (MAX_QUEUE_S * f64::from(s.rate)) as usize {
            return Err(SkimError::QueueFull {
                band,
                queued_s: s.queued_s(),
            });
        }
        s.queue.extend(frames.iter().copied());
        s.pushed += frames.len() as u64;
        Ok(())
    }

    /// `lost` frames (when known) are missing after those queued so far: the frames before are decoded, a partial block
    /// included, and then the band has a gap ([`LiveBand::gap`]).
    pub fn gap(&mut self, band: usize, lost: Option<u64>) -> Result<(), SkimError> {
        self.open(band)?.add_gap(lost);
        Ok(())
    }

    /// The stream of a band ended: what is queued is decoded and its tracks are finished, in the steps that follow.
    pub fn end(&mut self, band: usize) -> Result<(), SkimError> {
        let s = self
            .streams
            .get_mut(band)
            .ok_or(SkimError::UnknownBand(band))?;
        s.ended = true;
        Ok(())
    }

    /// Ends every band and steps until nothing is left.
    pub fn finish(&mut self, out: &mut Vec<SetEvent>) -> Result<(), SkimError> {
        for s in &mut self.streams {
            s.ended = true;
        }
        let mut res = Ok(());
        while self.streams.iter().any(|s| !s.finished) {
            res = res.and(self.run(self.max_tracks, out));
        }
        res
    }

    /// One step of a replay: every band that has not ended must have a whole block (or a gap) queued, else nothing is done and
    /// `false` comes back. The result does not depend on the number of threads nor on how the input was cut into calls of
    /// [`SkimSet::push`]. The budget is the configured one.
    ///
    /// An error of a band is returned after all events of the step have been appended to `out`.
    pub fn step(&mut self, out: &mut Vec<SetEvent>) -> Result<bool, SkimError> {
        let mut open = self.streams.iter().filter(|s| !s.finished).peekable();
        if open.peek().is_none() || !open.all(Stream::ready) {
            return Ok(false);
        }
        self.run(self.max_tracks, out)?;
        Ok(true)
    }

    /// One step of a live receiver. `now_s` is any monotonic time in seconds (the library reads no clock); call it often and push
    /// everything that has arrived before. A step runs when all bands that are expected have a block, or one has waited for
    /// [`LATE_AFTER_S`] (the missing ones are left out until they have a block again), or a band has two blocks or more waiting
    /// (it catches up without waiting for anybody). A band without data for [`SILENT_AFTER_S`] has a gap recorded, so its
    /// decoders return to the budget. The budget follows the delay ([`Governor`]). Returns whether a step ran.
    pub fn step_live(&mut self, now_s: f64, out: &mut Vec<SetEvent>) -> Result<bool, SkimError> {
        for s in &mut self.streams {
            if s.pushed != s.seen {
                s.seen = s.pushed;
                s.last_data = Some(now_s);
                s.silent_since = None;
            }
            let last = *s.last_data.get_or_insert(now_s);
            if !s.ended
                && s.silent_since.is_none()
                && !s.ready()
                && now_s - last >= SILENT_AFTER_S - TIME_EPS_S
            {
                if s.pushed > 0 {
                    s.add_gap(None);
                }
                s.silent_since = Some(last);
                s.late = true;
            }
            if s.ready() {
                // a silent band has only its own gap to work off: nobody waits for it again until it brings data
                s.late = s.late && s.silent_since.is_some();
                s.ready_since.get_or_insert(now_s);
            } else {
                s.ready_since = None;
            }
        }
        let ready = || self.streams.iter().filter(|s| s.ready());
        if ready().next().is_none() {
            return Ok(false);
        }
        let all_in = self
            .streams
            .iter()
            .all(|s| s.finished || s.late || s.ready());
        let waited = ready().any(|s| {
            s.ready_since
                .is_some_and(|t| now_s - t >= LATE_AFTER_S - TIME_EPS_S)
        });
        let behind = ready().any(|s| s.before_gap() >= 2 * s.block as u64);
        if !(all_in || waited || behind) {
            return Ok(false);
        }
        if waited && !all_in {
            for s in self.streams.iter_mut().filter(|s| !s.ready()) {
                s.late = true;
            }
        }
        // the delay of the set: the middle one of the queues of the bands that deliver, so a band that catches up after a
        // stall does not look like an overload
        let mut queued: Vec<f64> = self
            .streams
            .iter()
            .filter(|s| !s.finished && s.silent_since.is_none() && !s.late)
            .map(Stream::queued_s)
            .collect();
        queued.sort_by(f64::total_cmp);
        let lag = queued.get(queued.len() / 2).copied().unwrap_or(0.0);
        let budget = self.governor.update(now_s, lag);
        for s in self.streams.iter_mut().filter(|s| s.ready()) {
            s.ready_since = None;
        }
        self.run(budget, out)?;
        Ok(true)
    }

    /// Takes a block of every band that has one, shares `budget` decoders, decodes, applies the gaps and finishes the ended
    /// bands. Events: those of the step, then the gaps, then the ends, each in the order of the bands.
    fn run(&mut self, budget: usize, out: &mut Vec<SetEvent>) -> Result<(), SkimError> {
        self.budget = budget;
        let takes: Vec<Take> = self.streams.iter_mut().map(Stream::take).collect();
        let working: Vec<bool> = self
            .streams
            .iter()
            .zip(&takes)
            .map(|(s, t)| !s.finished && !t.finish)
            .collect();
        let mut tracks = Vec::new();
        for (k, s) in self.streams.iter_mut().enumerate() {
            if working[k] {
                let listed = s.band.track_snrs().into_iter();
                tracks.extend(listed.map(|(id, snr, a)| (k, id, snr, a)));
            }
        }
        let free_to: Vec<bool> = takes.iter().map(|t| t.frames > 0 && !t.finish).collect();
        let free_to = if free_to.iter().any(|&f| f) {
            free_to
        } else {
            working.clone()
        };
        let caps = share_capped(&rank_bands(tracks), &free_to, budget, self.per_band_max);

        let mut events: Vec<(usize, LiveEvent)> = Vec::new();
        let mut index = Vec::new();
        let mut bands = Vec::new();
        for (k, s) in self.streams.iter_mut().enumerate() {
            if working[k] {
                index.push(k);
                let Stream { band, buf, .. } = s;
                bands.push(BandStep {
                    band,
                    frames: buf,
                    max_tracks: caps[k],
                });
            }
        }
        let mut res = self.pool.step(bands, &mut events);
        for e in &mut events {
            e.0 = index[e.0];
        }
        for (k, (s, t)) in self.streams.iter_mut().zip(&takes).enumerate() {
            if let Some(lost) = t.gap {
                let mut of_band = Vec::new();
                res = res.and(s.band.gap(lost, &mut of_band));
                events.extend(of_band.into_iter().map(|e| (k, e)));
            }
        }
        res = res.and(self.finish_bands(&takes, &mut events));
        out.extend(
            events
                .into_iter()
                .map(|(band, event)| SetEvent { band, event }),
        );
        res.map_err(SkimError::Iq)
    }

    fn finish_bands(
        &mut self,
        takes: &[Take],
        events: &mut Vec<(usize, LiveEvent)>,
    ) -> Result<(), IqError> {
        let mut index = Vec::new();
        let mut bands = Vec::new();
        for (k, (s, t)) in self.streams.iter_mut().zip(takes).enumerate() {
            if t.finish {
                s.finished = true;
                index.push(k);
                bands.push(&mut s.band);
            }
        }
        if bands.is_empty() {
            return Ok(());
        }
        let start = events.len();
        let res = self.pool.finish(bands, events);
        for e in &mut events[start..] {
            e.0 = index[e.0];
        }
        res
    }

    /// Seconds of the stream of a band that were decoded (frames lost in gaps of known length included).
    pub fn stream_s(&self, band: usize) -> Option<f64> {
        self.streams.get(band).map(|s| s.band.time_s())
    }

    /// Seconds of the stream of a band that wait in its queue.
    pub fn queued_s(&self, band: usize) -> Option<f64> {
        self.streams.get(band).map(Stream::queued_s)
    }

    /// [`LiveBand::track_wpm`] of a band.
    pub fn track_wpm(&self, band: usize, track: u32) -> Option<f64> {
        self.streams.get(band)?.band.track_wpm(track)
    }

    /// What every band does now, and the budget of the last step.
    pub fn status(&mut self) -> SetStatus {
        let bands = self
            .streams
            .iter_mut()
            .map(|s| {
                let decoded = s.band.active_tracks();
                let waiting = if s.finished {
                    0
                } else {
                    s.band.track_snrs().iter().filter(|t| !t.2).count()
                };
                BandStatus {
                    name: s.name.clone(),
                    found: decoded + waiting,
                    waiting,
                    decoded,
                    queued_s: s.queued_s(),
                    silent_since: s.silent_since,
                    ended: s.finished,
                }
            })
            .collect();
        SetStatus {
            budget: self.budget,
            bands,
        }
    }
}
