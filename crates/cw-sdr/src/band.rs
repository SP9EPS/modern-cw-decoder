//! Mode "Band" over a [`Receiver`] (T44.6, M44): the frames and markers of the receiver go to a [`cw_iq::live::LiveBand`].

use crate::{MarkKind, Piece, Receiver};
use cw_decode::Model;
use cw_engine::utc::StreamClock;
use cw_iq::bandpool::{BandPool, BandStep};
use cw_iq::governor::Governor;
use cw_iq::live::{Frame, LiveBand, LiveConfig, LiveEvent};
use cw_iq::IqError;
use std::sync::Arc;

/// The consumer of a receiver in mode "Band".
pub struct BandRunner {
    rx: Receiver,
    cfg: LiveConfig,
    model: Option<Arc<Model>>,
    band: LiveBand,
    error: Option<String>,
    clock: Option<StreamClock>,
    steps: Steps,
    governor: Governor,
}

/// The one way of the frames into the band, whatever the number of threads: blocks of 0.1 s of signal go through the pool, so the events do not
/// depend on the machine.
struct Steps {
    pool: BandPool,
    pending: Vec<Frame>,
    events: Vec<(usize, LiveEvent)>,
}

impl Steps {
    fn flush(
        &mut self,
        band: &mut LiveBand,
        max_tracks: usize,
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let result = self.pool.step(
            vec![BandStep {
                band,
                frames: &self.pending,
                max_tracks,
            }],
            &mut self.events,
        );
        self.pending.clear();
        out.extend(self.events.drain(..).map(|(_, event)| event));
        result
    }

    fn push(
        &mut self,
        band: &mut LiveBand,
        cfg: &LiveConfig,
        budget: usize,
        mut frames: &[Frame],
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        let block = (cfg.sample_rate as usize / 10).max(1);
        while !frames.is_empty() {
            let count = frames.len().min(block - self.pending.len());
            let (now, rest) = frames.split_at(count);
            self.pending.extend_from_slice(now);
            frames = rest;
            if self.pending.len() == block {
                self.flush(band, budget, out)?;
            }
        }
        Ok(())
    }
}

impl BandRunner {
    /// Starts decoding what `rx` delivers; `cfg` carries the limits (the rate and centre follow the receiver's markers).
    pub fn new(rx: Receiver, cfg: LiveConfig, model: Arc<Model>) -> Result<Self, IqError> {
        Self::with_workers(rx, cfg, Some(model), 0)
    }

    /// Starts a band with `workers` decoding threads alongside the receiving thread.
    pub fn with_workers(
        rx: Receiver,
        mut cfg: LiveConfig,
        model: Option<Arc<Model>>,
        workers: usize,
    ) -> Result<Self, IqError> {
        let s = rx.settings();
        cfg.sample_rate = s.sample_rate;
        cfg.center_hz = Some(s.center_hz);
        let band = Self::decoder(&cfg, &model)?;
        let governor = Governor::new(cfg.max_tracks);
        Ok(BandRunner {
            rx,
            cfg,
            model,
            band,
            error: None,
            clock: None,
            steps: Steps {
                pool: BandPool::new(workers),
                pending: Vec::new(),
                events: Vec::new(),
            },
            governor,
        })
    }

    fn decoder(cfg: &LiveConfig, model: &Option<Arc<Model>>) -> Result<LiveBand, IqError> {
        if cfg.rtty_only {
            return LiveBand::new_rtty(cfg.clone());
        }
        let model = model
            .as_ref()
            .ok_or_else(|| IqError::Invalid("CW band requires a CW model".into()))?;
        LiveBand::new(cfg.clone(), model.clone())
    }

    /// The receiver (counters, link state, commands).
    pub fn receiver(&mut self) -> &mut Receiver {
        &mut self.rx
    }

    /// The configured limit of simultaneous decoders.
    pub fn max_tracks(&self) -> usize {
        self.cfg.max_tracks
    }

    /// The number of decoders in force: [`BandRunner::max_tracks`], less while the computer cannot keep up (see [`BandRunner::regulate`]).
    pub fn budget(&self) -> usize {
        self.governor.budget()
    }

    /// Takes the delay of the decoding at the time `now_s` (seconds of any clock that does not go back) and lowers or raises the number of
    /// decoders by the rules of [`Governor`]; the next steps use it. The delay is the signal that waits: the frames in the ring of the receiver
    /// that were not taken and those that wait for a whole block. A source that loses nothing (a file) is never regulated: it is read as fast
    /// as it can be decoded. Call it after each [`BandRunner::pump`].
    pub fn regulate(&mut self, now_s: f64) {
        if self.rx.is_lossless() {
            return;
        }
        let waiting = self.rx.waiting_frames() + self.steps.pending.len();
        let lag_s = waiting as f64 / f64::from(self.cfg.sample_rate.max(1));
        self.governor.update(now_s, lag_s);
    }

    /// The decoder.
    pub fn band(&self) -> &LiveBand {
        &self.band
    }

    /// The decoder, to set a listener and to take the rows of the picture.
    pub fn band_mut(&mut self) -> &mut LiveBand {
        &mut self.band
    }

    /// The centre frequency of the frames taken last, Hz (that of the receiver runs ahead of them after a retune).
    pub fn center_hz(&self) -> f64 {
        self.cfg.center_hz.unwrap_or_default()
    }

    /// The stream began at the Unix time `unix_s`: from now on [`BandRunner::clock`] knows the hour, also after an outage of the receiver.
    pub fn set_start(&mut self, unix_s: f64) {
        self.clock = Some(StreamClock::new(unix_s));
    }

    /// The clock of the stream after [`BandRunner::set_start`].
    pub fn clock(&self) -> Option<&StreamClock> {
        self.clock.as_ref()
    }

    /// The error that stopped the decoding, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The stream ended: finishes every decoder and appends the last events to `out`.
    pub fn finish(&mut self, out: &mut Vec<LiveEvent>) -> Result<(), IqError> {
        let budget = self.governor.budget();
        self.steps.flush(&mut self.band, budget, out)?;
        self.band.finish(out)
    }

    /// Takes up to `max_frames` frames from the receiver (and the markers between them) into the decoder; appends the events
    /// to `out`. Returns the number of frames taken.
    pub fn pump(&mut self, max_frames: usize, out: &mut Vec<LiveEvent>) -> usize {
        if self.error.is_some() {
            return 0;
        }
        let budget = self.governor.budget();
        let (band, cfg, model, error, clock, steps) = (
            &mut self.band,
            &mut self.cfg,
            &self.model,
            &mut self.error,
            &mut self.clock,
            &mut self.steps,
        );
        let mut sink = |p: Piece<'_>| {
            if error.is_some() {
                return;
            }
            let r = match p {
                Piece::Frames(f) => steps.push(band, cfg, budget, f, out),
                Piece::Mark(m) => (|| {
                    // what waits for a whole block is older than the mark, so it goes in first
                    if !matches!(m.kind, MarkKind::State(_)) {
                        steps.flush(band, budget, out)?;
                    }
                    match m.kind {
                        MarkKind::Gap { lost } => band.gap(lost, out),
                        MarkKind::Retune { center_hz } => {
                            if cfg.center_hz == Some(center_hz) {
                                Ok(())
                            } else {
                                cfg.center_hz = Some(center_hz);
                                band.retune(center_hz, out)
                            }
                        }
                        MarkKind::Rate { sample_rate } => {
                            if sample_rate == cfg.sample_rate {
                                Ok(())
                            } else {
                                let mut e = Vec::new();
                                let _ = band.finish(&mut e);
                                out.extend(e);
                                cfg.sample_rate = sample_rate;
                                Self::decoder(cfg, model).map(|b| *band = b)
                            }
                        }
                        MarkKind::State(_) => Ok(()),
                        MarkKind::Back { unix_s } => {
                            if let Some(c) = clock.as_mut() {
                                c.set(band.time_s(), unix_s);
                            }
                            Ok(())
                        }
                    }
                })(),
            };
            if let Err(e) = r {
                *error = Some(e.to_string());
            }
        };
        self.rx.drain(max_frames, &mut sink)
    }
}
