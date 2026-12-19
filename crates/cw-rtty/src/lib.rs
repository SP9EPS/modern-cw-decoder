#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! RTTY decoder (M36): demodulator with soft bit decisions, character framing and ITA2 decoding
//! (SPEC §17). Input is 8 kHz audio; the channel uses the channelizer of SPEC §7.

pub mod config;
pub mod decoder;
pub mod demod;
pub mod error;
pub mod search;
pub mod squelch;
pub mod sync;

pub use config::{RttyChar, RttyConfig};
pub use decoder::{
    decode_clip, decode_clip_opts, decode_clip_with, tokens_of, RttyDecoder, RttyStats,
};
pub use demod::Decision;
pub use error::RttyError;
