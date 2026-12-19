//! Engine errors.

use cw_decode::DecodeError;
use cw_dsp::error::DspError;
use thiserror::Error;

/// Errors from creating an engine.
#[derive(Debug, Error)]
pub enum EngineError {
    /// The RTTY demodulator rejected the tone or timing settings.
    #[error(transparent)]
    Rtty(#[from] cw_rtty::RttyError),
    /// The DSP layer rejected the configuration (e.g. sample rate).
    #[error(transparent)]
    Dsp(#[from] DspError),
    /// The neural model could not be loaded.
    #[error(transparent)]
    Model(#[from] DecodeError),
    /// Writing a recording failed.
    #[error("recording: {0}")]
    Recording(String),
    /// The language model or the callsign book could not be loaded.
    #[error("context: {0}")]
    Context(String),
    /// The worker thread could not be started.
    #[error("cannot start thread: {0}")]
    Thread(String),
}

/// Errors from reading a WAV file.
#[derive(Debug, Error)]
pub enum WavError {
    /// The file could not be opened or decoded.
    #[error("wav error: {0}")]
    Wav(#[from] hound::Error),
    /// The sample format is not 16-bit PCM or 32-bit float.
    #[error("unsupported wav format: {0}")]
    Unsupported(String),
    /// The header is not usable (sample rate 0) or the file is longer than the in-memory limit.
    #[error("invalid wav file: {0}")]
    Invalid(String),
}
