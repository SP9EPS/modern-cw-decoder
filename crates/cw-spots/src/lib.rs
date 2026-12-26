//! Spots for a logger over a local telnet connection (M41, T41.1): the format of one DX-cluster
//! line and the login conversation as a state machine. No sockets, no threads, no clock: bytes
//! go in, text and actions come out, so everything here is testable and deterministic.
//!
//! Everything that reaches the wire is printable ASCII plus `\r\n`; text from the client never
//! comes back (no echo) and never leaves the automaton except as a cleaned callsign for display.

pub mod feed;
mod format;
mod live;
mod login;
mod merge;
#[cfg(not(target_arch = "wasm32"))]
pub mod server;
mod stream;

pub use format::{
    clean_call, clean_node, format_spot, format_spot_unix, SpotLine, FREQ_MAX_HZ, FREQ_MIN_HZ,
};
pub use live::{LiveReadings, MAX_CHANNELS, MAX_TX_CHARS, TX_GAP_S, TX_MIN_CHARS};
pub use login::{Action, Login, Reason, MAX_ATTEMPTS, MAX_LINE, PROMPT, WELCOME};
pub use merge::{
    band_of_hz, call_follows_cq, merge_readings, Reading, Spot, MERGE_MAX_GAP_S, MERGE_MAX_HZ,
};
pub use stream::{
    PublishRule, Published, SpotLimits, SpotStream, MAX_OPEN_SPOTS, MAX_READINGS_PER_SPOT,
    REPUBLISH_HZ, REPUBLISH_S, SPAN_SLACK_S,
};
