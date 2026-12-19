//! Errors of the wideband IQ tools.

use thiserror::Error;

/// Errors from reading, writing and analysing IQ recordings.
#[derive(Debug, Error)]
pub enum IqError {
    /// A file could not be opened, read or written.
    #[error("{context}: {source}")]
    Io {
        /// What was being done (usually includes the path).
        context: String,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a WAV file the reader understands (bad RIFF structure).
    #[error("bad file: {0}")]
    Format(String),
    /// A valid WAV file in a layout the tools do not support (mono, 8 bit, format 6/7, ...).
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A parameter is outside its allowed range.
    #[error("invalid parameter: {0}")]
    Invalid(String),
    /// The pass was stopped by the progress callback ([`crate::progress::Flow::Cancel`]).
    #[error("cancelled")]
    Cancelled,
    /// Another build of the same index is running (the pyramid cache; try again later or wait for it).
    #[error("busy: {0}")]
    Busy(String),
    /// The decoder or its model could not be created.
    #[error("decoder: {0}")]
    Decoder(String),
}

impl IqError {
    /// Wraps an I/O error with a description of what was being done.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        IqError::Io {
            context: context.into(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_error_shows_context() {
        let e = IqError::io(
            "reading x.wav",
            std::io::Error::new(std::io::ErrorKind::NotFound, "gone"),
        );
        assert!(e.to_string().starts_with("reading x.wav: "));
    }
}
