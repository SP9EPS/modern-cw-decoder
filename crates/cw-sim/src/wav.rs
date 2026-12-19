//! WAV reading and writing (SPEC §12.1).

use crate::error::SimError;
use hound::{SampleFormat, WavSpec, WavWriter};
use std::path::Path;

/// Write mono 16-bit PCM: `round(clamp(x, -1, 1) * 32767)`.
pub fn write_wav_i16(path: &Path, samples: &[f32], sample_rate: u32) -> Result<(), SimError> {
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec)?;
    for &x in samples {
        let v = (f64::from(x).clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_sample(v)?;
    }
    w.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_testkit::tone;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cw-sim-{}-{name}", std::process::id()))
    }

    #[test]
    fn roundtrip_i16() {
        let mut x = tone(500.0, 0.8, 4000);
        x.push(2.0); // clipped
        x.push(-2.0);
        let p = tmp("rt.wav");
        write_wav_i16(&p, &x, 8000).unwrap();
        // read back with hound directly: reading WAV files for decoding lives in cw-engine
        let mut r = hound::WavReader::open(&p).unwrap();
        let sr = r.spec().sample_rate;
        let y: Vec<f32> = r
            .samples::<i16>()
            .map(|v| f32::from(v.unwrap()) / 32768.0)
            .collect();
        std::fs::remove_file(&p).ok();
        assert_eq!(sr, 8000);
        assert_eq!(y.len(), x.len());
        for (a, b) in x.iter().zip(&y) {
            assert!((a.clamp(-1.0, 1.0) - b).abs() <= 1.0 / 32767.0 + 1e-6);
        }
    }
}
