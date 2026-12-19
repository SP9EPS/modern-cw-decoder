//! Global constants (SPEC §1).

/// Internal audio sample rate in Hz.
pub const FS: u32 = 8000;
/// Decimation factor of the channelizer (audio -> baseband).
pub const BB_DECIM: usize = 16;
/// Baseband sample rate in Hz.
pub const FS_BB: u32 = 500;
/// Feature frame hop in baseband samples.
pub const FRAME_HOP_BB: usize = 2;
/// Feature frames per second.
pub const FRAMES_PER_SECOND: f64 = 250.0;
/// Number of features per frame (FeatV1).
pub const N_FEAT: usize = 23;
/// Model receptive field in feature frames.
pub const MODEL_RF: usize = 109;
/// Model time stride.
pub const MODEL_STRIDE: usize = 4;
/// Output frames per model call.
pub const MODEL_CHUNK: usize = 4;
/// Token vocabulary size.
pub const VOCAB: usize = 49;
/// Initial channel frames ignored by the classic decoder.
pub const WARMUP_FRAMES: u64 = 125;
/// Feature layout version.
pub const FEATURE_VERSION: u32 = 1;
/// Feature index of the centre bin of the 16-sample window.
pub const FEAT_IDX_N16_CENTER: usize = 1;
/// Feature index of the centre bin of the 32-sample window.
pub const FEAT_IDX_N32_CENTER: usize = 6;
/// Feature index of the centre bin of the 64-sample window.
pub const FEAT_IDX_N64_CENTER: usize = 16;
/// Feature value scale.
pub const FEAT_SCALE: f32 = 4.0;
