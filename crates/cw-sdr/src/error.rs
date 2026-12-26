//! Errors of the devices and of the receiver.

use thiserror::Error;

/// What a device reports from `start`, `read` or `apply`.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum DeviceError {
    /// The device or the driver lost samples; `lost` is the number of frames when it is known.
    #[error("overflow ({} frames lost)", .lost.map_or("unknown number of".to_string(), |n| n.to_string()))]
    Overflow {
        /// Frames lost, when the driver says.
        lost: Option<u64>,
    },
    /// No data within the read time-out. Not an error until it repeats ([`crate::TIMEOUT_LIMIT`] times in a row).
    #[error("read time-out")]
    Timeout,
    /// The device is gone (unplugged, driver error); the receiver closes it and opens it again.
    #[error("device disconnected")]
    Disconnected,
    /// The device refuses a value (a sample rate it does not offer, a frequency out of range).
    #[error("refused: {0}")]
    Refused(String),
    /// The device cannot do this at all.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// The source ended (a file source at its last frame). The receiver stops without reconnecting.
    #[error("end of stream")]
    EndOfStream,
    /// Any other driver error, as text.
    #[error("{0}")]
    Other(String),
}

impl DeviceError {
    /// Why, for the person: the text without the word of the error's kind (it may already come from another program that added its own).
    pub fn reason(&self) -> String {
        match self {
            DeviceError::Refused(m) | DeviceError::Unsupported(m) => m.clone(),
            other => other.to_string(),
        }
    }
}

/// Errors of the receiver API.
#[derive(Debug, Error)]
pub enum SdrError {
    /// The receiver thread could not be started.
    #[error("cannot start the receiver thread: {0}")]
    Thread(String),
    /// The command queue is full (the device thread has not caught up).
    #[error("the command queue is full")]
    QueueFull,
    /// The receiver thread has ended, commands are no longer accepted.
    #[error("the receiver has stopped")]
    Stopped,
    /// An invalid configuration value.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// A file source error.
    #[error("{0}")]
    File(String),
}
