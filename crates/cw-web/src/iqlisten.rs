//! Listening to one track of the file of a wide-band index on the page (T43.8, M43): [`ListenRun`] is a [`cw_iq::listen::Listener`]
//! with a reader over the index's shared bytes. The page asks for blocks of 8 kHz audio and plays them (Web Audio); the rules and the
//! audio are those of the program (`cw-app/src/iqlisten.rs`).

use crate::wideindex::{SharedReader, WideIndex};
use cw_iq::iqfile::IqReader;
use cw_iq::listen::Listener;

/// A listener and its reader.
pub struct ListenRun {
    reader: IqReader<SharedReader>,
    listener: Listener,
}

impl ListenRun {
    /// Listens to the baseband frequency `bb_hz` from `start_s` seconds of the file of `index` (which must be complete), with the tone
    /// at `pitch_hz` and a channel filter `width_hz` wide. Errors as text.
    pub fn new(
        index: &WideIndex,
        bb_hz: f64,
        start_s: f64,
        pitch_hz: f64,
        width_hz: f64,
    ) -> Result<Self, String> {
        let (reader, _) = index.job_inputs()?;
        let meta = reader.meta();
        let listener = Listener::new(
            meta.sample_rate,
            meta.frames,
            bb_hz,
            start_s,
            pitch_hz,
            width_hz,
            None,
        )
        .map_err(|e| e.to_string())?;
        Ok(ListenRun { reader, listener })
    }

    /// Up to `max` samples of audio (fewer at the end of the file).
    pub fn read(&mut self, max: usize) -> Result<Vec<f32>, String> {
        self.listener
            .read(&mut self.reader, max)
            .map_err(|e| e.to_string())
    }

    /// The time of the file the next audio is from, seconds.
    pub fn position_s(&self) -> f64 {
        self.listener.position_s()
    }

    /// Whether the audio has come to the end of the file.
    pub fn finished(&self) -> bool {
        self.listener.finished()
    }
}
