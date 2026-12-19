//! Error type of `cw-core`.

use thiserror::Error;

/// Errors from token parsing and lookup.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// A character that is not in the alphabet.
    #[error("unknown character {0:?}")]
    UnknownChar(char),
    /// A `<...>` group that is not a known prosign.
    #[error("unknown prosign <{0}>")]
    UnknownProsign(String),
    /// A token id outside the vocabulary or not usable here.
    #[error("invalid token id {0}")]
    InvalidToken(u8),
}
