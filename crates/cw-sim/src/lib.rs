#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! CW signal simulator: keying, transmitter, channel and receiver models.

pub mod bench;
pub mod callrep;
pub mod clean;
pub mod crop;
pub mod dist;
pub mod error;
pub mod fading;
pub mod fist;
pub mod gap;
pub mod glue;
pub mod iq;
pub mod keying;
pub mod leak;
pub mod mycall;
pub mod noise;
pub mod noise_lib;
pub mod pause;
pub mod pileup;
pub mod plain;
pub mod profile_text;
pub mod qrn;
pub mod qsogen;
pub mod qsogen_v2;
pub mod ragchew_long;
pub mod ragchew_open;
pub mod render;
pub mod rtty;
pub mod rtty_sets;
pub mod rx;
pub mod scenario;
pub mod stress;
pub mod textgen;
pub mod tokens;
pub mod tx;
pub mod wav;
