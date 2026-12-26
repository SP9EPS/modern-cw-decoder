#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Synchronization with the radio (M40): clients that read the frequency, mode and transmit state of a radio and set its frequency,
//! through Hamlib `rigctld` (T40.1) or `flrig` over XML-RPC (T40.2). The clients take what the server says as untrusted: lines are limited in
//! length, values are checked against ranges, and every failure is an error, never a panic. Only the operator's explicit action may
//! call [`RigClient::set_freq`] (the rule is the caller's, see `docs/tasks/M40-radio.md`).

pub mod convert;
pub mod dial;
pub mod error;
pub mod flrig;
pub mod rigctld;
pub mod types;

pub use convert::{audio_to_rf, tune_target, Convention, DisplayKind};
pub use dial::{DialWatch, Turned, DIAL_FAR_HZ, DIAL_GAP_S, DIAL_NEAR_HZ, DIAL_STEP_HZ};
pub use error::RigError;
pub use flrig::FlrigClient;
pub use rigctld::RigctldClient;
pub use types::{RigClient, RigMode, RigState};

use std::time::Duration;

/// The longest line (or HTTP body) read from a server, bytes; a longer one is an error and is not parsed.
pub const MAX_LINE: usize = 4096;
/// The time allowed to open a connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// The time allowed for one read or write on an open connection.
pub const IO_TIMEOUT: Duration = Duration::from_secs(1);
/// The lowest frequency a radio may report or be set to, Hz.
pub const FREQ_MIN_HZ: f64 = 100_000.0;
/// The highest frequency a radio may report or be set to, Hz.
pub const FREQ_MAX_HZ: f64 = 60_000_000.0;
