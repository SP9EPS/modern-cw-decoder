#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! DSP chain: resampler, channelizer, features, spectrum, detector, AFC.

pub mod afc;
pub mod channel;
pub mod channelizer;
pub mod detector;
pub mod error;
pub mod features;
pub mod resample;
pub mod spectrum;
pub mod wav;
