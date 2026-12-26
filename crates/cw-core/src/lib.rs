#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Core definitions shared by all crates: constants, tokens, Morse table,
//! deterministic RNG, scoring and decoder interfaces.

pub mod consts;
pub mod decoder;
pub mod error;
pub mod ita2;
pub mod limits;
pub mod morse;
pub mod pcm;
pub mod rng;
pub mod safe_name;
pub mod score;
pub mod timing;
pub mod token;
