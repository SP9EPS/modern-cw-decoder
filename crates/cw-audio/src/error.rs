//! Audio errors.

use thiserror::Error;

/// Errors from audio capture.
#[derive(Debug, Error)]
pub enum AudioError {
    /// The audio backend reported an error.
    #[error("audio backend: {0}")]
    Backend(String),
    /// No input device with the requested name (or no default device).
    #[error("input device not found: {0}")]
    DeviceNotFound(String),
    /// No output device with the requested name (or no default output device).
    #[error("output device not found: {0}")]
    OutputDeviceNotFound(String),
    /// The device delivers samples in a format other than `f32` or `i16`.
    #[error("unsupported sample format: {0}")]
    UnsupportedFormat(String),
    /// The device sample rate is not one of the rates the DSP accepts (SPEC §6).
    #[error("unsupported sample rate: {0} Hz")]
    UnsupportedSampleRate(u32),
}
