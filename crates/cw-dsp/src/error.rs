//! Error type of `cw-dsp`.

use thiserror::Error;

/// Errors of the DSP crate.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DspError {
    /// Input sample rate not listed in SPEC §6.
    #[error("unsupported sample rate {0} Hz")]
    UnsupportedSampleRate(u32),
}
