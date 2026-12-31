#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! The thin public layer of wideband IQ recordings (T43.1a, M43): the file reader and writer, the conversion of a
//! signal to 8 kHz audio, the wideband spectrum, track detection, the scan of a whole file and the decoding of the
//! tracks into transmissions. Tools of the laboratory (`iq check`, KiwiSDR, noise windows, result files, the test-day
//! guard) stay in `cw-wide`, which re-exports these modules under their old paths.

pub mod band_level;
pub mod bandpool;
pub mod capacity;
pub mod ddc;
pub mod decode;
pub mod detect;
pub mod ears;
pub mod error;
pub mod governor;
mod history;
pub mod info;
pub mod iqfile;
pub mod job;
pub mod listen;
pub mod live;
pub mod play;
pub mod progress;
pub mod pyramid;
pub mod rttyband;
pub mod rttyscout;
pub mod scan;
#[cfg(feature = "skimmer")]
pub mod skimmer;
pub mod spectrum;
pub mod stats;
pub mod trackdec;
mod trackjob;
pub mod wideview;

pub use error::IqError;
