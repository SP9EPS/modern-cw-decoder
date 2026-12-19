//! Errors of the web layer.

use thiserror::Error;

/// Everything that can go wrong when a page configures or starts a session.
#[derive(Debug, Error)]
pub enum WebError {
    /// The configuration JSON is malformed or a value is out of range.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// A required asset (model, language data) is missing or damaged.
    #[error("invalid assets: {0}")]
    Assets(String),
    /// The engine could not be created.
    #[error(transparent)]
    Engine(#[from] cw_engine::EngineError),
}
