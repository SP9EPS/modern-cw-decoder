//! Errors of the language layer.

use thiserror::Error;

/// Errors of reading or writing language data.
#[derive(Debug, Error)]
pub enum LangError {
    /// The file could not be read or written.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The data is damaged or not what was expected.
    #[error("invalid language data: {0}")]
    Invalid(String),
}
