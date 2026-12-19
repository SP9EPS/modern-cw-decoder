#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Audio capture from the sound card (T6.1).

pub mod beep;
pub mod capture;
pub mod error;
pub mod monitor;
pub mod playback;

pub use beep::{list_output_devices, pattern_samples, BeepPattern, Beeper};
pub use capture::{
    choose_rate, list_input_devices, push_mono_f32, push_mono_f32_select, push_mono_i16,
    push_mono_i16_select, rate_is_high, Capture, ChannelSelect, DeviceInfo, StreamError,
    StreamErrorKind, SUPPORTED_RATES,
};
pub use error::AudioError;
pub use playback::{Playback, Upsampler, INPUT_RATE};
