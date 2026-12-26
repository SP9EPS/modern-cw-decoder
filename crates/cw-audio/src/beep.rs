//! A short beep on an output device (T15.10): the sound of the "my callsign" alarm.
//!
//! The samples of a pattern are computed before they are queued; the output callback only moves
//! them from a lock-free ring to the device (no allocation, no lock, no I/O in the callback).

use crate::capture::{StreamError, StreamErrorKind};
use crate::error::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use std::f64::consts::PI;
use std::sync::{Arc, OnceLock};

/// The alarm tones sit above the usual CW tone (400-900 Hz) so they are not mistaken for a signal.
pub const TONE_LOW_HZ: f64 = 1318.0;
/// Second tone of the exact-alarm pattern.
pub const TONE_HIGH_HZ: f64 = 1760.0;
/// Length of one tone, seconds.
pub const TONE_S: f64 = 0.090;
/// Silence between the two tones of the exact pattern, seconds.
pub const TONE_GAP_S: f64 = 0.040;
/// Raised-cosine fade in and out of every tone, seconds.
pub const RAMP_S: f64 = 0.008;
/// Seconds of audio the ring holds.
const RING_S: usize = 2;

/// What to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeepPattern {
    /// Two tones, 1318 Hz then 1760 Hz.
    Exact,
    /// One tone, 1318 Hz.
    Soft,
}

fn tone(out: &mut Vec<f32>, rate: u32, hz: f64, volume: f32) {
    let n = (TONE_S * f64::from(rate)).round() as usize;
    let ramp = ((RAMP_S * f64::from(rate)).round() as usize).max(1);
    for i in 0..n {
        let fade = |k: usize| 0.5 * (1.0 - (PI * k as f64 / ramp as f64).cos());
        let gain = if i < ramp {
            fade(i)
        } else if i >= n - ramp {
            fade(n - 1 - i)
        } else {
            1.0
        };
        let s = (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() * gain;
        out.push((s as f32) * volume);
    }
}

/// The samples of a pattern at `rate` Hz, peak amplitude `volume` (0 to 1; values outside are
/// limited).
pub fn pattern_samples(pattern: BeepPattern, rate: u32, volume: f32) -> Vec<f32> {
    let volume = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut out = Vec::new();
    tone(&mut out, rate, TONE_LOW_HZ, volume);
    if pattern == BeepPattern::Exact {
        out.extend(std::iter::repeat_n(
            0.0,
            (TONE_GAP_S * f64::from(rate)).round() as usize,
        ));
        tone(&mut out, rate, TONE_HIGH_HZ, volume);
    }
    out
}

/// Lists the names of the output devices of the default audio host.
pub fn list_output_devices() -> Result<Vec<String>, AudioError> {
    let host = cpal::default_host();
    let mut out = Vec::new();
    for d in host
        .output_devices()
        .map_err(|e| AudioError::Backend(e.to_string()))?
    {
        if let Ok(desc) = d.description() {
            out.push(desc.name().to_string());
        }
    }
    Ok(out)
}

/// Whether the stream is over after an error of this kind; an underrun or a busy device passes by itself.
fn ends_the_beeps(kind: StreamErrorKind) -> bool {
    !matches!(kind, StreamErrorKind::Overrun | StreamErrorKind::Busy)
}

/// An open output stream that plays patterns; dropping it stops the stream.
pub struct Beeper {
    _stream: Stream,
    producer: rtrb::Producer<f32>,
    sample_rate: u32,
    error: Arc<OnceLock<StreamError>>,
}

impl Beeper {
    /// Opens the named output device (`None` = the system default) and starts a silent stream.
    pub fn new(device: Option<&str>) -> Result<Beeper, AudioError> {
        let host = cpal::default_host();
        let backend = |e: &dyn std::fmt::Display| AudioError::Backend(e.to_string());
        let dev = match device {
            None => host
                .default_output_device()
                .ok_or_else(|| AudioError::OutputDeviceNotFound("default output".into()))?,
            Some(name) => host
                .output_devices()
                .map_err(|e| backend(&e))?
                .find(|d| d.description().is_ok_and(|x| x.name() == name))
                .ok_or_else(|| AudioError::OutputDeviceNotFound(name.into()))?,
        };
        let supported = dev.default_output_config().map_err(|e| backend(&e))?;
        let rate = supported.sample_rate();
        let format = supported.sample_format();
        let channels = usize::from(supported.channels()).max(1);
        let config = supported.config();
        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(rate as usize * RING_S);
        let error = Arc::new(OnceLock::new());
        let slot = Arc::clone(&error);
        let on_error = move |e: cpal::Error| {
            let e = StreamError {
                kind: StreamErrorKind::from_cpal(e.kind()),
                text: e.to_string(),
            };
            if ends_the_beeps(e.kind) {
                let _ = slot.set(e); // the first one counts; no lock, this may be the audio thread
            }
        };
        let stream = match format {
            SampleFormat::F32 => dev.build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(channels) {
                        let s = consumer.pop().unwrap_or(0.0);
                        frame.fill(s);
                    }
                },
                on_error,
                None,
            ),
            SampleFormat::I16 => dev.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    for frame in data.chunks_mut(channels) {
                        let s = consumer.pop().unwrap_or(0.0);
                        frame.fill((s * 32767.0) as i16);
                    }
                },
                on_error,
                None,
            ),
            other => return Err(AudioError::UnsupportedFormat(format!("{other:?}"))),
        }
        .map_err(|e| backend(&e))?;
        stream.play().map_err(|e| backend(&e))?;
        Ok(Beeper {
            _stream: stream,
            producer,
            sample_rate: rate,
            error,
        })
    }

    /// The error that ended the stream (the device was unplugged, say): nothing is heard until a new `Beeper` is opened.
    pub fn error(&self) -> Option<StreamError> {
        self.error.get().cloned()
    }

    /// Queues a pattern at `volume` (0 to 1). Samples that do not fit in the ring are dropped.
    pub fn play(&mut self, pattern: BeepPattern, volume: f32) {
        for s in pattern_samples(pattern, self.sample_rate, volume) {
            if self.producer.push(s).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_underrun_does_not_end_the_beeps_and_a_lost_device_does() {
        assert!(!ends_the_beeps(StreamErrorKind::Overrun));
        assert!(!ends_the_beeps(StreamErrorKind::Busy));
        assert!(ends_the_beeps(StreamErrorKind::Lost));
        assert!(ends_the_beeps(StreamErrorKind::Other));
    }

    #[test]
    fn lengths_follow_the_pattern() {
        let rate = 48000;
        let one = (0.090 * 48000.0) as usize;
        assert_eq!(pattern_samples(BeepPattern::Soft, rate, 0.3).len(), one);
        let two = pattern_samples(BeepPattern::Exact, rate, 0.3).len();
        assert_eq!(two, 2 * one + (0.040 * 48000.0) as usize);
    }

    #[test]
    fn no_click_at_the_ends_and_the_peak_is_the_volume() {
        for pattern in [BeepPattern::Soft, BeepPattern::Exact] {
            for rate in [8000u32, 44100, 48000] {
                let s = pattern_samples(pattern, rate, 0.3);
                assert!(s[0].abs() < 0.01, "first sample {}", s[0]);
                assert!(
                    s[s.len() - 1].abs() < 0.01,
                    "last sample {}",
                    s[s.len() - 1]
                );
                let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(
                    (peak - 0.3).abs() < 0.003,
                    "{pattern:?} {rate}: peak {peak}"
                );
            }
        }
    }

    #[test]
    fn the_exact_pattern_is_silent_between_the_tones() {
        let rate = 48000;
        let s = pattern_samples(BeepPattern::Exact, rate, 0.5);
        let tone_n = (0.090 * 48000.0) as usize;
        let gap_n = (0.040 * 48000.0) as usize;
        assert!(s[tone_n..tone_n + gap_n].iter().all(|&x| x == 0.0));
        assert!(s[tone_n + gap_n..].iter().any(|&x| x.abs() > 0.3));
    }

    #[test]
    fn the_second_tone_is_higher() {
        // count zero crossings of each tone: 1760 Hz crosses more often than 1318 Hz
        let rate = 48000;
        let s = pattern_samples(BeepPattern::Exact, rate, 0.5);
        let tone_n = (0.090 * 48000.0) as usize;
        let gap_n = (0.040 * 48000.0) as usize;
        let crossings = |x: &[f32]| x.windows(2).filter(|w| w[0] * w[1] < 0.0).count();
        let low = crossings(&s[..tone_n]);
        let high = crossings(&s[tone_n + gap_n..]);
        assert!(high > low + 10, "{low} {high}");
    }

    #[test]
    fn volume_is_limited_to_the_range() {
        let loud = pattern_samples(BeepPattern::Soft, 8000, 5.0);
        assert!(loud.iter().all(|x| x.abs() <= 1.0001));
        let silent = pattern_samples(BeepPattern::Soft, 8000, f32::NAN);
        assert!(silent.iter().all(|&x| x == 0.0));
        let negative = pattern_samples(BeepPattern::Soft, 8000, -1.0);
        assert!(negative.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn a_missing_device_is_an_error_not_a_panic() {
        // either no output device exists (a container) or the name is unknown: an error
        assert!(Beeper::new(Some("no such device, really")).is_err());
    }
}
