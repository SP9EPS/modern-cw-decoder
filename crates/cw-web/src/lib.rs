#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! The decoder for the browser (M13): a session over `cw-engine` that works on data in memory.
//!
//! This crate holds the logic and is tested natively; the thin layer for JavaScript
//! (`wasm-bindgen`) is the file `bindings.rs`, compiled for wasm only. No file system, clock, thread or
//! network is used: the page supplies the model and the language data as bytes and the audio
//! as blocks of samples.

pub mod assets;
#[cfg(target_family = "wasm")]
mod bindings;
pub mod cards;
pub mod config;
pub mod contests;
pub mod diag;
pub mod error;
pub mod iqinfo;
pub mod iqjob;
pub mod iqlisten;
pub mod journal;
pub mod json;
pub mod letters;
pub mod paragraphs;
pub mod replay;
pub mod senders;
pub mod session;
pub mod spectrum;
pub mod spots;
pub mod wideindex;
pub mod words;
pub mod zoom;

pub use assets::Assets;
pub use config::{check_my_call, parse_config, WebConfig, WebContext, WebDecoder, WebMode};
pub use error::WebError;
pub use json::{channels_to_json, events_to_json};
pub use session::{peak_dbfs, Second, Session};
