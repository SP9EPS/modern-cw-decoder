#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Support library of the `cw-cli` program: the benchmarks (`bench`, used by `gate`, `perf` and
//! `selftest`), the decoder options shared by the commands, and small helpers.

pub mod alt_stats;
mod bench_callrep;
mod bench_clean;
mod bench_ctx;
mod bench_dxpile;
mod bench_fist;
mod bench_gap;
mod bench_glue;
mod bench_leak;
mod bench_mycall;
mod bench_pause;
mod bench_pileup;
mod bench_qrn;
mod bench_real;
mod bench_shown;
mod bench_stress;
mod bench_tokens;
pub mod cmd_bench;
pub use bench_ctx::{suite_clips, SuiteClip};
pub mod cmd_contests;
pub mod cmd_decode;
pub mod cmd_log_check;
pub mod corpus;
pub mod engine_args;
pub mod sha256;
pub mod spots_out;
