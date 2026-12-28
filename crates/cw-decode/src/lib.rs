#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Neural decoder: ONNX model loading and streaming inference with `tract`; the second reading of a transmission that is over.

pub mod context;
pub mod error;
pub mod greedy;
pub mod jobs;
pub mod model;
pub mod neural;
pub mod pace;
pub mod parity;
pub mod second;
pub mod stream;
mod vecstate;

pub use error::DecodeError;
pub use greedy::GreedyCtc;
pub use model::{ChunkOutput, Model, ModelMeta, STREAM_FILE, WINDOWED_ENV};
pub use neural::{NeuralDecoder, OutTrace};
pub use parity::{parity_check, parity_check_data, ParityReport};
pub use stream::{ModelStream, OutFrame};
