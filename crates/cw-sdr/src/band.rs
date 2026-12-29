//! Mode "Band" over a [`Receiver`] (T44.6, M44): the frames and markers of the receiver go to a [`cw_iq::live::LiveBand`].

use crate::{MarkKind, Piece, Receiver};
use cw_decode::Model;
use cw_engine::utc::StreamClock;
use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::IqError;
use std::sync::Arc;

/// The consumer of a receiver in mode "Band".
pub struct BandRunner {
    rx: Receiver,
    cfg: LiveConfig,
    model: Arc<Model>,
    band: LiveBand,
    error: Option<String>,
    clock: Option<StreamClock>,
}

impl BandRunner {
    /// Starts decoding what `rx` delivers; `cfg` carries the limits (the rate and centre follow the receiver's markers).
    pub fn new(rx: Receiver, mut cfg: LiveConfig, model: Arc<Model>) -> Result<Self, IqError> {
        let s = rx.settings();
        cfg.sample_rate = s.sample_rate;
        cfg.center_hz = Some(s.center_hz);
        let band = LiveBand::new(cfg.clone(), model.clone())?;
        Ok(BandRunner {
            rx,
            cfg,
            model,
            band,
            error: None,
            clock: None,
        })
    }

    /// The receiver (counters, link state, commands).
    pub fn receiver(&mut self) -> &mut Receiver {
        &mut self.rx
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
        self.band.finish(out)
    }

    /// Takes up to `max_frames` frames from the receiver (and the markers between them) into the decoder; appends the events
    /// to `out`. Returns the number of frames taken.
    pub fn pump(&mut self, max_frames: usize, out: &mut Vec<LiveEvent>) -> usize {
        if self.error.is_some() {
            return 0;
        }
        let (band, cfg, model, error, clock) = (
            &mut self.band,
            &mut self.cfg,
            &self.model,
            &mut self.error,
            &mut self.clock,
        );
        let mut sink = |p: Piece<'_>| {
            if error.is_some() {
                return;
            }
            let r = match p {
                Piece::Frames(f) => band.push(f, out),
                Piece::Mark(m) => match m.kind {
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
                            LiveBand::new(cfg.clone(), model.clone()).map(|b| *band = b)
                        }
                    }
                    MarkKind::State(_) => Ok(()),
                    MarkKind::Back { unix_s } => {
                        if let Some(c) = clock.as_mut() {
                            c.set(band.time_s(), unix_s);
                        }
                        Ok(())
                    }
                },
            };
            if let Err(e) = r {
                *error = Some(e.to_string());
            }
        };
        self.rx.drain(max_frames, &mut sink)
    }
}
