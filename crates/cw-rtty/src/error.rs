//! Error type of `cw-rtty`.

use thiserror::Error;

/// Errors of the RTTY decoder.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum RttyError {
    /// A configuration value is out of range.
    #[error("invalid RTTY configuration: {0}")]
    Config(String),
}
