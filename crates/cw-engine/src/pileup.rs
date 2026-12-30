//! The callers of a DX station, read next to it (FUNC3.3, SPEC §33): a second engine in the `Multi` mode over the same audio. The
//! engine of the DX station runs first and knows nothing of this one, so its text is the same with and without it, and the pile-up can
//! never take its decoder. The callsigns read here go to `cw_lang::dxlisten::DxListenTracker`, which finds where the DX station listens.

use crate::engine::{DecoderKind, Engine, EngineConfig, EngineEvent, EngineParts, Mode};
use crate::error::EngineError;
use cw_core::decoder::DecodedChar;
use cw_lang::wordfeed::{ChannelWords, Word};
use cw_lang::words::{classify_masked, WordKind};
use std::collections::BTreeMap;

/// The most callers read at once (the engine's most), whatever the setting of the `Multi` mode says.
pub const PILEUP_CHANNELS: usize = 32;
/// The clock of the words, as the 0.5 s status of the worker and of the page.
const TICK_S: f64 = 0.5;

/// A callsign read in the pile-up.
#[derive(Clone, Debug, PartialEq)]
pub struct PileupWord {
    /// The word, with stream times.
    pub word: Word,
    /// Its frequency above the DX station's at that moment, Hz.
    pub offset_hz: f64,
}

/// Reads the callers. Made only by [`PileupReader::sync`]: while there is none, nothing is computed and nothing is held.
pub struct PileupReader {
    engine: Engine,
    words: ChannelWords,
    freqs: BTreeMap<u32, f64>,
    /// The stream time at which this engine began.
    start_s: f64,
    next_tick_s: f64,
    /// The last known frequency of the DX station.
    dx_hz: Option<f64>,
    /// The sound had a hole ([`PileupReader::sound_hole`]): the words that it cut are no callsigns.
    holed: bool,
    events: Vec<EngineEvent>,
}

/// Whether the callers can be read next to an engine of this configuration: one CW station with the neural decoder.
pub fn reads_callers(cfg: &EngineConfig) -> bool {
    cfg.rtty.is_none()
        && matches!(cfg.decoder, DecoderKind::Neural { .. })
        && !matches!(cfg.mode, Mode::Multi { .. })
}

impl PileupReader {
    /// Makes or drops the reader in `slot`, so that there is one exactly while it is wanted (`on`) and possible next to `dx`, the engine
    /// of the DX station; the model is shared with it. `now_s` is the stream time. A running reader is left alone.
    pub fn sync(
        slot: &mut Option<PileupReader>,
        on: bool,
        dx: &Engine,
        now_s: f64,
    ) -> Result<(), EngineError> {
        if !on || !reads_callers(dx.config()) {
            *slot = None;
        } else if slot.is_none() {
            *slot = Some(PileupReader::new(dx, now_s)?);
        }
        Ok(())
    }

    /// As [`PileupReader::sync`] after the engine of the DX station was replaced: the reader starts anew, and the frequency of the station
    /// stays known, because the tone is the same.
    pub fn restart(
        slot: &mut Option<PileupReader>,
        on: bool,
        dx: &Engine,
        now_s: f64,
    ) -> Result<(), EngineError> {
        let dx_hz = slot.take().and_then(|p| p.dx_hz);
        PileupReader::sync(slot, on, dx, now_s)?;
        if let Some(p) = slot {
            p.dx_hz = dx_hz;
        }
        Ok(())
    }

    fn new(dx: &Engine, start_s: f64) -> Result<Self, EngineError> {
        let cfg = EngineConfig {
            rtty: None,
            sample_rate: dx.config().sample_rate,
            mode: Mode::Multi {
                max_channels: PILEUP_CHANNELS,
            },
            decoder: dx.config().decoder.clone(),
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        };
        let parts = EngineParts {
            model: dx.model(),
            ..EngineParts::default()
        };
        Ok(PileupReader {
            engine: Engine::with_parts(cfg, parts)?,
            words: ChannelWords::new(),
            freqs: BTreeMap::new(),
            start_s,
            next_tick_s: TICK_S,
            dx_hz: None,
            holed: false,
            events: Vec::new(),
        })
    }

    /// The channels open now.
    pub fn open_channels(&self) -> usize {
        self.engine.channels().len()
    }

    /// The operator tuned to another tone: the frequency of the DX station is unknown until it is found on the new one.
    pub fn retuned(&mut self) {
        self.dx_hz = None;
    }

    /// The whole spectrum was shifted ([`Engine::shift_tracks`]).
    pub fn shift_tracks(&mut self, delta_hz: f64) {
        self.engine.shift_tracks(delta_hz);
        self.dx_hz = self.dx_hz.map(|f| f + delta_hz);
        for f in self.freqs.values_mut() {
            *f += delta_hz;
        }
    }

    /// The sound has a hole here ([`Engine::sound_hole`]).
    pub fn sound_hole(&mut self, filled_s: f64) {
        self.holed |= self.engine.sound_hole(filled_s);
    }

    /// Reads a block the engine `dx` of the DX station has already had, and appends the callsigns that were finished in it.
    pub fn push_audio(&mut self, audio: &[f32], dx: &Engine, out: &mut Vec<PileupWord>) {
        // `Single` opens its channel at the tone that was set, before there is a station: only a detected signal gives the frequency
        let fixed = matches!(dx.config().mode, Mode::Fixed { .. });
        if let Some(c) = dx
            .channels()
            .first()
            .filter(|c| fixed || c.snr_db.is_some())
        {
            self.dx_hz = Some(c.freq_hz);
        }
        self.events.clear();
        self.engine.push_audio(audio, &mut self.events);
        let open = self.engine.channels();
        for c in &open {
            self.freqs.insert(c.channel, c.freq_hz);
        }
        let mut done = Vec::new();
        let mut closed = Vec::new();
        for e in &self.events {
            match e {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => {
                    self.freqs.entry(*channel).or_insert(*freq_hz);
                }
                EngineEvent::Char { channel, ch } => {
                    done.extend(
                        self.words
                            .push(*channel, ch)
                            .into_iter()
                            .map(|w| (*channel, w)),
                    );
                }
                EngineEvent::WordCut {
                    channel, time_s, ..
                } if self.holed => {
                    let _ = self.words.push(*channel, &DecodedChar::word_cut(*time_s));
                }
                EngineEvent::ChannelClosed { channel, .. } => {
                    done.extend(self.words.end_channel(*channel).map(|w| (*channel, w)));
                    closed.push(*channel);
                }
                _ => {}
            }
        }
        let now = self.engine.stream_time_s();
        if now >= self.next_tick_s {
            self.next_tick_s = (now / TICK_S).floor() * TICK_S + TICK_S;
            for c in &open {
                self.words.set_key_silence(c.channel, c.key_silence_s);
            }
            done.extend(self.words.tick(now));
        }
        for (channel, mut word) in done {
            let (Some(f), Some(dx_hz)) = (self.freqs.get(&channel), self.dx_hz) else {
                continue;
            };
            if classify_masked(&word.text, &word.masked) != WordKind::Call {
                continue;
            }
            word.t_start += self.start_s;
            word.t_end += self.start_s;
            out.push(PileupWord {
                word,
                offset_hz: f - dx_hz,
            });
        }
        for c in closed {
            self.freqs.remove(&c);
        }
    }
}
