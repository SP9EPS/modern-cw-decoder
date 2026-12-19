//! Error type of `cw-sim`.

use thiserror::Error;

/// Errors from WAV input/output.
#[derive(Debug, Error)]
pub enum SimError {
    /// WAV encoding or decoding error.
    #[error("wav error: {0}")]
    Wav(#[from] hound::Error),
    /// Unsupported WAV sample format.
    #[error("unsupported wav format: {0}")]
    Unsupported(String),
    /// A scenario parameter is invalid.
    #[error("invalid scenario: {0}")]
    Invalid(String),
}
