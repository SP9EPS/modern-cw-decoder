//! Recording of the audio input to a WAV file (mono, 16-bit): at 8 kHz, the rate the decoder works at
//! (about 1 MB per minute whatever the sound card runs at), or at the device rate.

use crate::error::EngineError;
use cw_dsp::resample::Resampler;
use hound::{SampleFormat, WavSpec, WavWriter};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

/// Writes samples to a WAV file; call [`Recorder::finish`] to finalise the header.
pub struct Recorder {
    writer: WavWriter<BufWriter<File>>,
    /// Sample rate of the file.
    sample_rate: u32,
    /// Samples written to the file.
    samples: u64,
    /// Converts the input to 8 kHz first (the decoder's own resampler, so a replay of the file
    /// gives the decoder exactly the samples it had live).
    resampler: Option<Resampler>,
    scratch: Vec<f32>,
}

fn rec_err<E: std::fmt::Display>(e: E) -> EngineError {
    EngineError::Recording(e.to_string())
}

impl Recorder {
    /// Creates (or overwrites) the file.
    pub fn create(path: &Path, sample_rate: u32) -> Result<Self, EngineError> {
        let spec = WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let writer = WavWriter::create(path, spec).map_err(rec_err)?;
        Ok(Recorder {
            writer,
            sample_rate,
            samples: 0,
            resampler: None,
            scratch: Vec::new(),
        })
    }

    /// Creates (or overwrites) a file at 8 kHz for input at `input_rate` (any rate the decoder
    /// accepts, SPEC section 6): the samples are resampled with the decoder's own filter before
    /// they are written, so the file is about 24 times smaller than a 192 kHz capture. An input
    /// that already is 8 kHz is written unchanged.
    pub fn create_8k(path: &Path, input_rate: u32) -> Result<Self, EngineError> {
        let resampler = Resampler::new(input_rate).map_err(rec_err)?;
        let mut r = Self::create(path, 8000)?;
        if input_rate != 8000 {
            r.resampler = Some(resampler);
        }
        Ok(r)
    }

    /// Sample rate of the file in Hz.
    pub fn file_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Appends samples: `round(clamp(x, -1, 1) * 32767)` as 16-bit PCM.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), EngineError> {
        if let Some(rs) = &mut self.resampler {
            self.scratch.clear();
            rs.process(samples, &mut self.scratch);
            let out = std::mem::take(&mut self.scratch);
            let r = self.write_native(&out);
            self.scratch = out;
            return r;
        }
        self.write_native(samples)
    }

    fn write_native(&mut self, samples: &[f32]) -> Result<(), EngineError> {
        for &x in samples {
            // an infinite sample is written as silence, not as full scale (on purpose, before T34.22 too)
            let v = if x.is_finite() {
                cw_core::pcm::f32_to_i16(x)
            } else {
                0
            };
            self.writer.write_sample(v).map_err(rec_err)?;
        }
        self.samples += samples.len() as u64;
        Ok(())
    }

    /// Seconds of audio written so far (the part still held back by the resampler is not counted).
    pub fn seconds(&self) -> f64 {
        self.samples as f64 / f64::from(self.sample_rate.max(1))
    }

    /// Number of samples written so far.
    pub fn samples_written(&self) -> u64 {
        self.samples
    }

    /// Writes what is buffered and updates the WAV header with the length so far, so that a file
    /// of a process that is killed later still opens and holds everything up to this call.
    pub fn flush(&mut self) -> Result<(), EngineError> {
        self.writer.flush().map_err(rec_err)
    }

    /// Flushes and finalises the file.
    pub fn finish(self) -> Result<(), EngineError> {
        self.writer.finalize().map_err(rec_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::read_wav;

    fn tmp(name: &str) -> std::path::PathBuf {
        cw_testkit::temp_dir().join(format!("cw-engine-rec-{}-{name}", std::process::id()))
    }

    #[test]
    fn one_second_sine_round_trips() {
        let rate = 12000u32;
        let x: Vec<f32> = (0..rate)
            .map(|i| {
                (0.8 * (2.0 * std::f64::consts::PI * 700.0 * f64::from(i) / f64::from(rate)).sin())
                    as f32
            })
            .collect();
        let p = tmp("sine.wav");
        let mut r = Recorder::create(&p, rate).unwrap();
        // in several blocks, as the worker does
        for b in x.chunks(1000) {
            r.write(b).unwrap();
        }
        assert!((r.seconds() - 1.0).abs() < 1e-9);
        assert_eq!(r.samples_written(), u64::from(rate));
        r.finish().unwrap();
        let (y, sr) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(sr, rate);
        assert_eq!(y.len(), x.len());
        for (a, b) in x.iter().zip(&y) {
            // exactly the quantised value: write rounds a * 32767, read divides by 32768
            let want = ((f64::from(*a) * 32767.0).round() / 32768.0) as f32;
            assert!((want - b).abs() < 1e-6, "{a}: {want} vs {b}");
            // and close to the input (the scale factors differ by 1/32768)
            assert!((a - b).abs() <= 1.6 / 32767.0, "{a} vs {b}");
        }
    }

    #[test]
    fn eight_khz_recording_of_a_192k_input_keeps_the_tone_and_is_small() {
        use std::f64::consts::PI;
        let rate = 192_000u32;
        let x: Vec<f32> = (0..rate * 2)
            .map(|i| (0.5 * (2.0 * PI * 700.0 * f64::from(i) / f64::from(rate)).sin()) as f32)
            .collect();
        let p = tmp("hr.wav");
        let mut r = Recorder::create_8k(&p, rate).unwrap();
        assert_eq!(r.file_rate(), 8000);
        for b in x.chunks(4096) {
            r.write(b).unwrap();
        }
        let secs = r.seconds();
        r.finish().unwrap();
        let bytes = std::fs::metadata(&p).unwrap().len();
        let (y, sr) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(sr, 8000);
        assert!((secs - 2.0).abs() < 0.01 && (y.len() as i64 - 16_000).abs() <= 2);
        assert!(bytes < 40_000, "{bytes} bytes for 2 s"); // 192 kHz would take 768 000
                                                          // the middle of the file is a 700 Hz tone of the same level (rms 0.5/sqrt 2)
        let mid = &y[1000..15_000];
        let rms =
            (mid.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / mid.len() as f64).sqrt();
        assert!((rms * 2f64.sqrt() / 0.5 - 1.0).abs() < 0.01, "{rms}");
        let zc = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
        assert!(
            (zc / (mid.len() as f64 / 8000.0) - 700.0).abs() < 5.0,
            "{zc}"
        );
    }

    #[test]
    fn eight_khz_input_is_written_unchanged_and_bad_rates_are_refused() {
        let p = tmp("same.wav");
        let x: Vec<f32> = (0..800).map(|i| (i as f32 / 800.0) - 0.5).collect();
        let mut r = Recorder::create_8k(&p, 8000).unwrap();
        r.write(&x).unwrap();
        assert_eq!(r.samples_written(), 800);
        r.finish().unwrap();
        let (y, sr) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!((sr, y.len()), (8000, 800));
        assert!(Recorder::create_8k(&tmp("bad.wav"), 12345).is_err());
    }

    #[test]
    fn replaying_the_8k_file_decodes_like_the_live_input() {
        use crate::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
        use cw_core::decoder::chars_to_string;
        use cw_sim::keying::Fist;
        use cw_sim::scenario::{Scenario, Station};
        use cw_sim::{fading::Fading, render::render, rx::RxParams, tx::TxParams};
        let sc = Scenario {
            seed: 4,
            lead_in_s: 1.0,
            lead_out_s: 1.0,
            min_content_s: 0.0,
            primary: Station {
                text: "CQ TEST SP9ABC SP9ABC 5NN 14".into(),
                fist: Fist::machine(25.0),
                tx: TxParams::clean(620.0),
                fading: Fading::None,
            },
            callsigns: vec![],
            snr_db: 12.0,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        let (a8, _) = render(&sc);
        // a 48 kHz capture of the same signal (linear interpolation is good enough here)
        let a48: Vec<f32> = a8
            .windows(2)
            .flat_map(|w| (0..6).map(move |k| w[0] + (w[1] - w[0]) * k as f32 / 6.0))
            .collect();
        let decode = |audio: &[f32], rate: u32| {
            let mut e = Engine::new(EngineConfig {
                rtty: None,
                sample_rate: rate,
                mode: Mode::Fixed { freq_hz: 620.0 },
                decoder: DecoderKind::Classic,
                afc: true,
                emit_spectrum: false,
                capture_features: false,
                context: None,
            })
            .unwrap();
            let mut ev = Vec::new();
            for b in audio.chunks(1024) {
                e.push_audio(b, &mut ev);
            }
            e.finish(&mut ev);
            let chars: Vec<_> = ev
                .into_iter()
                .filter_map(|x| match x {
                    EngineEvent::Char { ch, .. } => Some(ch),
                    _ => None,
                })
                .collect();
            chars_to_string(&chars)
        };
        let live = decode(&a48, 48_000);
        let p = tmp("replay.wav");
        let mut r = Recorder::create_8k(&p, 48_000).unwrap();
        for b in a48.chunks(1000) {
            r.write(b).unwrap();
        }
        r.finish().unwrap();
        let (y, sr) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(sr, 8000);
        let replay = decode(&y, 8000);
        assert!(live.contains("SP9ABC"), "{live}");
        assert_eq!(live.trim(), replay.trim());
    }

    #[test]
    fn out_of_range_and_non_finite_samples_do_not_break_the_file() {
        let p = tmp("odd.wav");
        let mut r = Recorder::create(&p, 8000).unwrap();
        r.write(&[2.0, -2.0, f32::NAN, f32::INFINITY, 0.0]).unwrap();
        r.finish().unwrap();
        let (y, _) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(y.len(), 5);
        assert!((y[0] - 32767.0 / 32768.0).abs() < 1e-6);
        assert!((y[1] + 32767.0 / 32768.0).abs() < 1e-6);
        assert!(y[2].abs() < 1e-9 && y[3].abs() < 1e-9);
    }

    #[test]
    fn unwritable_path_is_an_error() {
        assert!(Recorder::create(Path::new("/nonexistent-dir/x.wav"), 8000).is_err());
    }
}
