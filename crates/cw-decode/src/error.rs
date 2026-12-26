//! Errors of the neural decoder.

use thiserror::Error;

/// Errors from loading or running a model.
#[derive(Debug, Error)]
pub enum DecodeError {
    /// A file could not be read.
    #[error("cannot read {path}: {message}")]
    Io {
        /// File that failed.
        path: String,
        /// OS error text.
        message: String,
    },
    /// `model.json` is not valid.
    #[error("invalid model.json: {0}")]
    Json(String),
    /// The model does not match the constants compiled into the program.
    #[error("incompatible model: {field} is {found}, expected {expected}")]
    Incompatible {
        /// Name of the mismatching `model.json` field.
        field: &'static str,
        /// Value required by `cw_core`.
        expected: u64,
        /// Value found in the model.
        found: u64,
    },
    /// An input slice has the wrong length.
    #[error("{what}: expected {expected} values, got {found}")]
    BadLength {
        /// Which argument.
        what: &'static str,
        /// Required length.
        expected: usize,
        /// Actual length.
        found: usize,
    },
    /// A setting is out of its range.
    #[error("{name} = {value} is out of range")]
    Setting {
        /// Name of the setting.
        name: &'static str,
        /// The value found.
        value: f64,
    },
    /// The inference backend failed.
    #[error("backend error: {0}")]
    Backend(String),
}
