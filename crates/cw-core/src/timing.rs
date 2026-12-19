//! Frame timing (SPEC §9).

/// Centre time (s) of feature frame `i` relative to the first audio sample.
pub fn frame_time(i: u64) -> f64 {
    (32.0 * i as f64 - 136.0) / 8000.0
}

/// Centre time (s) of model output frame `j`.
pub fn out_time(j: u64) -> f64 {
    frame_time(54 + 4 * j)
}

/// Number of feature frames produced from `n_audio` samples at 8 kHz.
pub fn frames_for_samples(n_audio: usize) -> usize {
    let m = n_audio.div_ceil(16);
    if m < 32 {
        0
    } else {
        (m - 32) / 2 + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert!((frame_time(0) + 0.017).abs() < 1e-12);
        assert!((frame_time(250) - 0.983).abs() < 1e-12);
        assert!((out_time(0) - 0.199).abs() < 1e-12);
        assert!((out_time(1) - out_time(0) - 0.016).abs() < 1e-12);
    }

    #[test]
    fn frame_counts() {
        assert_eq!(frames_for_samples(24000), 735);
        assert_eq!(frames_for_samples(0), 0);
        assert_eq!(frames_for_samples(496), 0);
        assert_eq!(frames_for_samples(497), 1);
    }
}
