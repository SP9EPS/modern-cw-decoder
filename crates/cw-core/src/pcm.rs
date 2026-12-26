//! 16-bit PCM quantisation of the files the workspace writes (SPEC §12.1; one function since T34.22).

/// One `f32` sample as 16-bit PCM for a WAV file: clamped to -1..=1, times 32767, rounded half away from zero, in `f64` so the
/// product is exact. NaN gives 0. A caller that wants another value for an infinite sample (the engine's recorder writes 0)
/// checks it first. Playback (`cw-audio`), the 32768-scaled IQ formats and the `f32` arithmetic of the page's clip generators
/// are other conversions on purpose and do not use it.
pub fn f32_to_i16(x: f32) -> i16 {
    (f64::from(x).clamp(-1.0, 1.0) * 32767.0).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantisation_rounds_clamps_and_maps_nan_to_zero() {
        assert_eq!(f32_to_i16(0.0), 0);
        assert_eq!(f32_to_i16(1.0), 32767);
        assert_eq!(f32_to_i16(-1.0), -32767);
        assert_eq!(f32_to_i16(2.5), 32767);
        assert_eq!(f32_to_i16(-7.0), -32767);
        assert_eq!(f32_to_i16(f32::INFINITY), 32767);
        assert_eq!(f32_to_i16(f32::NEG_INFINITY), -32767);
        assert_eq!(f32_to_i16(f32::NAN), 0);
        // half a step rounds away from zero: 0.5 · 32767 = 16383.5 exactly
        assert_eq!(f32_to_i16(0.5), 16384);
        assert_eq!(f32_to_i16(-0.5), -16384);
        assert_eq!(f32_to_i16(0.6 / 32767.0), 1);
        assert_eq!(f32_to_i16(0.4 / 32767.0), 0);
        assert_eq!(f32_to_i16(0.25), 8192);
    }
}
