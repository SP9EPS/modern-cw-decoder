//! Device listing and capture into a lock-free ring buffer.

use crate::error::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Seconds of audio the capture ring holds before samples are dropped (and counted as overruns):
/// a stall of the processing thread shorter than this loses nothing (10 s at 192 kHz is 7.7 MB).
pub const RING_SECONDS: usize = 10;

/// Input sample rates accepted by the DSP (SPEC §6).
pub const SUPPORTED_RATES: [u32; 10] = [
    8000, 12000, 16000, 22050, 44100, 48000, 88200, 96000, 176400, 192000,
];

/// Rates tried, in this order, when the device default is above [`KEEP_DEFAULT_UP_TO`] and the
/// device offers a choice: moderate rates first (the decoder works at 8 kHz, so more is wasted
/// data), and the most common one, 48 kHz, before the unusual ones.
const RATE_PREFERENCE: [u32; 10] = [
    48000, 44100, 96000, 22050, 16000, 12000, 8000, 88200, 176400, 192000,
];
/// A device default up to this rate is kept as it is.
pub const KEEP_DEFAULT_UP_TO: u32 = 48000;

/// The sample rate to open the device at.
///
/// `default` is the device's default rate and `offered` the `(min, max)` rate ranges the device
/// says it supports (only ranges with a sample format that can be read). A default of
/// [`KEEP_DEFAULT_UP_TO`] or less is kept. A higher default (a card set to 192 kHz) is replaced by
/// the first rate of [`RATE_PREFERENCE`] that the device offers, when it offers one. Otherwise the
/// default stays (and is refused later if the decoder cannot take it).
pub fn choose_rate(default: u32, offered: &[(u32, u32)]) -> u32 {
    if default <= KEEP_DEFAULT_UP_TO {
        return default;
    }
    RATE_PREFERENCE
        .iter()
        .copied()
        .find(|r| offered.iter().any(|&(lo, hi)| lo <= *r && *r <= hi))
        .unwrap_or(default)
}

/// Whether the card runs much faster than the decoder needs ([`KEEP_DEFAULT_UP_TO`]): the program then suggests 48 kHz (the text
/// is the program's, in the language of the window).
pub fn rate_is_high(rate: u32) -> bool {
    rate > KEEP_DEFAULT_UP_TO
}

/// An input device.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    /// Human-readable device name.
    pub name: String,
    /// Whether this is the system default input device.
    pub is_default: bool,
}

fn backend<E: std::fmt::Display>(e: E) -> AudioError {
    AudioError::Backend(e.to_string())
}

/// Lists the input devices of the default audio host.
pub fn list_input_devices() -> Result<Vec<DeviceInfo>, AudioError> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.description().ok())
        .map(|d| d.name().to_string());
    let mut out = Vec::new();
    for d in host.input_devices().map_err(backend)? {
        if let Ok(desc) = d.description() {
            let name = desc.name().to_string();
            let is_default = default_name.as_deref() == Some(name.as_str());
            out.push(DeviceInfo { name, is_default });
        }
    }
    Ok(out)
}

/// Which channel of a multi-channel input becomes the mono signal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelSelect {
    /// The first channel (the left one of a stereo input); what the program always used.
    #[default]
    Left,
    /// The second channel (the right one); a one-channel input gives its only channel.
    Right,
    /// The mean of all channels.
    Mix,
}

impl ChannelSelect {
    /// The name stored in the settings (`left`, `right`, `mix`).
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelSelect::Left => "left",
            ChannelSelect::Right => "right",
            ChannelSelect::Mix => "mix",
        }
    }

    /// Reads the stored name; anything unknown is `Left`.
    pub fn parse(s: &str) -> ChannelSelect {
        match s.trim() {
            "right" => ChannelSelect::Right,
            "mix" => ChannelSelect::Mix,
            _ => ChannelSelect::Left,
        }
    }
}

/// Converts one interleaved buffer to mono as `select` says and pushes it to the ring; `convert`
/// scales a sample to `f32`. No allocation, no lock: it runs in the audio callback. Returns the
/// number of samples dropped because the ring was full. A channel that the input does not have
/// falls back to the first one.
fn push_selected<T: Copy>(
    input: &[T],
    channels: usize,
    select: ChannelSelect,
    convert: impl Fn(T) -> f32,
    producer: &mut rtrb::Producer<f32>,
) -> usize {
    let channels = channels.max(1);
    let pick = match select {
        ChannelSelect::Right if channels > 1 => 1,
        _ => 0,
    };
    let mut dropped = 0;
    for frame in input.chunks_exact(channels) {
        let s = if select == ChannelSelect::Mix && channels > 1 {
            let mut sum = 0.0f32;
            for &x in frame {
                sum += convert(x);
            }
            sum / channels as f32
        } else {
            convert(frame[pick])
        };
        if producer.push(s).is_err() {
            dropped += 1;
        }
    }
    dropped
}

/// Converts one interleaved `f32` buffer to mono (channel 0) and pushes it to the ring.
/// Returns the number of samples dropped because the ring was full.
pub fn push_mono_f32(input: &[f32], channels: usize, producer: &mut rtrb::Producer<f32>) -> usize {
    push_mono_f32_select(input, channels, ChannelSelect::Left, producer)
}

/// Like [`push_mono_f32`] for `i16` input (scaled by 1/32768).
pub fn push_mono_i16(input: &[i16], channels: usize, producer: &mut rtrb::Producer<f32>) -> usize {
    push_mono_i16_select(input, channels, ChannelSelect::Left, producer)
}

/// Like [`push_mono_f32`] with the channel chosen: left, right or the mean of all.
pub fn push_mono_f32_select(
    input: &[f32],
    channels: usize,
    select: ChannelSelect,
    producer: &mut rtrb::Producer<f32>,
) -> usize {
    push_selected(input, channels, select, |s| s, producer)
}

/// Like [`push_mono_i16`] with the channel chosen: left, right or the mean of all.
pub fn push_mono_i16_select(
    input: &[i16],
    channels: usize,
    select: ChannelSelect,
    producer: &mut rtrb::Producer<f32>,
) -> usize {
    push_selected(
        input,
        channels,
        select,
        |s| f32::from(s) / 32768.0,
        producer,
    )
}

/// How long an overload (a buffer underrun or overrun) stays shown after its last report: the backends go on recording
/// after it, so the error must not hang on for good (a lasting error stays until the capture is restarted).
pub const OVERLOAD_SHOWN: Duration = Duration::from_secs(10);

/// A stream error and the time it was reported.
#[derive(Clone, Debug)]
struct StampedError {
    error: StreamError,
    at: Instant,
}

/// The error to show at `now`: a lasting error as it is, an overload only while it is recent.
fn current_error(slot: Option<&StampedError>, now: Instant) -> Option<StreamError> {
    let s = slot?;
    let expired = s.error.kind == StreamErrorKind::Overrun
        && now.saturating_duration_since(s.at) > OVERLOAD_SHOWN;
    (!expired).then(|| s.error.clone())
}

/// The class of a stream error the audio backend reported, as far as the program words it itself (T39.62).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamErrorKind {
    /// A buffer underrun or overrun (`cpal::ErrorKind::Xrun`): samples were lost.
    Overrun,
    /// The device is temporarily busy (`DeviceBusy`).
    Busy,
    /// The device, its host or the stream is gone (`DeviceNotAvailable`, `HostUnavailable`, `StreamInvalidated`).
    Lost,
    /// The system denied the access (`PermissionDenied`).
    PermissionDenied,
    /// Any other error: the program has no short text for it.
    Other,
}

impl StreamErrorKind {
    /// The class of a `cpal` error kind (the list of kinds is that of `cpal` 0.18, `src/error.rs`).
    pub fn from_cpal(kind: cpal::ErrorKind) -> StreamErrorKind {
        use cpal::ErrorKind as K;
        match kind {
            K::Xrun => StreamErrorKind::Overrun,
            K::DeviceBusy => StreamErrorKind::Busy,
            K::DeviceNotAvailable | K::HostUnavailable | K::StreamInvalidated => {
                StreamErrorKind::Lost
            }
            K::PermissionDenied => StreamErrorKind::PermissionDenied,
            _ => StreamErrorKind::Other,
        }
    }
}

/// A stream error: its class and the text the backend wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamError {
    /// The class of the error.
    pub kind: StreamErrorKind,
    /// The backend's own (English) text.
    pub text: String,
}

/// A running capture; dropping it stops the stream.
pub struct Capture {
    _stream: Stream,
    sample_rate: u32,
    overruns: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<StampedError>>>,
}

impl Capture {
    /// Opens the named device (`None` = default; devices are matched by display name,
    /// so two endpoints with the same name cannot be told apart) with its default input config, or
    /// with a lower rate when the default is above 48 kHz and the device offers one
    /// ([`choose_rate`]), and starts capturing. Returns the capture handle and the consumer side of
    /// a ring buffer of mono samples ([`RING_SECONDS`] seconds).
    pub fn start(device_name: Option<&str>) -> Result<(Capture, rtrb::Consumer<f32>), AudioError> {
        Capture::start_with(device_name, ChannelSelect::Left)
    }

    /// Like [`Capture::start`] with the channel of a multi-channel input chosen.
    pub fn start_with(
        device_name: Option<&str>,
        select: ChannelSelect,
    ) -> Result<(Capture, rtrb::Consumer<f32>), AudioError> {
        let host = cpal::default_host();
        let device = match device_name {
            None => host
                .default_input_device()
                .ok_or_else(|| AudioError::DeviceNotFound("default".into()))?,
            Some(name) => host
                .input_devices()
                .map_err(backend)?
                .find(|d| d.description().is_ok_and(|x| x.name() == name))
                .ok_or_else(|| AudioError::DeviceNotFound(name.into()))?,
        };
        let default = device.default_input_config().map_err(backend)?;
        // a card set to a very high rate is asked for a lower one, if it offers any
        let ranges: Vec<_> = device
            .supported_input_configs()
            .map(|it| {
                it.filter(|r| matches!(r.sample_format(), SampleFormat::F32 | SampleFormat::I16))
                    .collect()
            })
            .unwrap_or_default();
        let offered: Vec<(u32, u32)> = ranges
            .iter()
            .map(|r| (r.min_sample_rate(), r.max_sample_rate()))
            .collect();
        let wanted = choose_rate(default.sample_rate(), &offered);
        let supported = if wanted == default.sample_rate() {
            default
        } else {
            ranges
                .into_iter()
                .find_map(|r| r.try_with_sample_rate(wanted))
                .unwrap_or(default)
        };
        let rate = supported.sample_rate();
        if !SUPPORTED_RATES.contains(&rate) {
            return Err(AudioError::UnsupportedSampleRate(rate));
        }
        let format = supported.sample_format();
        let channels = usize::from(supported.channels());
        let config = supported.config();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(rate as usize * RING_SECONDS);
        let overruns = Arc::new(AtomicU64::new(0));
        let last_error: Arc<Mutex<Option<StampedError>>> = Arc::new(Mutex::new(None));
        let err_slot = Arc::clone(&last_error);
        let on_error = move |e: cpal::Error| {
            // the text is built before the lock, and a slot the UI holds at this moment is skipped: the backend
            // reports a lasting error again, so nothing is lost and the callback never waits
            let stamped = StampedError {
                error: StreamError {
                    kind: StreamErrorKind::from_cpal(e.kind()),
                    text: e.to_string(),
                },
                at: Instant::now(),
            };
            if let Ok(mut g) = err_slot.try_lock() {
                *g = Some(stamped);
            }
        };
        let counter = Arc::clone(&overruns);
        let stream = match format {
            SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    let d = push_mono_f32_select(data, channels, select, &mut producer);
                    if d > 0 {
                        counter.fetch_add(d as u64, Ordering::Relaxed);
                    }
                },
                on_error,
                None,
            ),
            SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    let d = push_mono_i16_select(data, channels, select, &mut producer);
                    if d > 0 {
                        counter.fetch_add(d as u64, Ordering::Relaxed);
                    }
                },
                on_error,
                None,
            ),
            other => return Err(AudioError::UnsupportedFormat(format!("{other:?}"))),
        }
        .map_err(backend)?;
        stream.play().map_err(backend)?;
        Ok((
            Capture {
                _stream: stream,
                sample_rate: rate,
                overruns,
                last_error,
            },
            consumer,
        ))
    }

    /// Sample rate of the opened stream in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Samples dropped because the ring buffer was full.
    pub fn overruns(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    /// The last error reported by the audio backend's stream, if any.
    pub fn last_error(&self) -> Option<String> {
        self.last_stream_error().map(|e| e.text)
    }

    /// The last error reported by the audio backend's stream with its class (T39.62).
    /// An overload ([`StreamErrorKind::Overrun`]) is returned only for [`OVERLOAD_SHOWN`] after its last report.
    pub fn last_stream_error(&self) -> Option<StreamError> {
        let g = self.last_error.lock().ok()?;
        current_error(g.as_ref(), Instant::now())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_overload_expires_and_a_lasting_error_stays() {
        use super::*;
        let t0 = Instant::now();
        let mk = |kind| StampedError {
            error: StreamError {
                kind,
                text: "x".into(),
            },
            at: t0,
        };
        let soon = t0 + Duration::from_secs(5);
        let late = t0 + OVERLOAD_SHOWN + Duration::from_secs(1);
        let over = mk(StreamErrorKind::Overrun);
        assert!(current_error(Some(&over), soon).is_some());
        assert!(current_error(Some(&over), late).is_none());
        for k in [
            StreamErrorKind::Busy,
            StreamErrorKind::Lost,
            StreamErrorKind::PermissionDenied,
            StreamErrorKind::Other,
        ] {
            assert!(current_error(Some(&mk(k)), late).is_some(), "{k:?}");
        }
        assert!(current_error(None, late).is_none());
    }

    #[test]
    fn every_cpal_error_kind_has_a_class() {
        use super::StreamErrorKind as C;
        use cpal::ErrorKind as K;
        let table = [
            (K::Xrun, C::Overrun),
            (K::DeviceBusy, C::Busy),
            (K::DeviceNotAvailable, C::Lost),
            (K::HostUnavailable, C::Lost),
            (K::StreamInvalidated, C::Lost),
            (K::PermissionDenied, C::PermissionDenied),
            (K::DeviceChanged, C::Other),
            (K::InvalidInput, C::Other),
            (K::RealtimeDenied, C::Other),
            (K::ResourceExhausted, C::Other),
            (K::UnsupportedConfig, C::Other),
            (K::UnsupportedOperation, C::Other),
            (K::BackendError, C::Other),
            (K::Other, C::Other),
        ];
        for (k, c) in table {
            assert_eq!(C::from_cpal(k), c, "{k:?}");
        }
    }

    use super::*;

    #[test]
    fn a_device_that_does_not_exist_is_an_error_for_every_channel_choice() {
        // there may be no sound system at all (a build machine): an error either way, never a panic
        for select in [
            ChannelSelect::Left,
            ChannelSelect::Right,
            ChannelSelect::Mix,
        ] {
            let r = Capture::start_with(Some("no such device, 7f3a9c"), select);
            assert!(r.is_err(), "{select:?}");
        }
        assert!(Capture::start(Some("no such device, 7f3a9c")).is_err());
    }

    #[test]
    fn stereo_takes_left_channel() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(8);
        let d = push_mono_f32(&[0.1, -0.1, 0.2, -0.2], 2, &mut p);
        assert_eq!(d, 0);
        assert!((c.pop().unwrap() - 0.1).abs() < 1e-9);
        assert!((c.pop().unwrap() - 0.2).abs() < 1e-9);
        assert!(c.pop().is_err());
    }

    #[test]
    fn the_right_channel_the_mean_and_a_missing_channel() {
        let stereo = [0.2f32, 0.6, -0.2, -0.6];
        let run = |sel, ch, data: &[f32]| {
            let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(8);
            assert_eq!(push_mono_f32_select(data, ch, sel, &mut p), 0);
            let mut v = Vec::new();
            while let Ok(x) = c.pop() {
                v.push(x);
            }
            v
        };
        let close = |a: &[f32], b: &[f32]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
        };
        assert!(close(&run(ChannelSelect::Left, 2, &stereo), &[0.2, -0.2]));
        assert!(close(&run(ChannelSelect::Right, 2, &stereo), &[0.6, -0.6]));
        assert!(close(&run(ChannelSelect::Mix, 2, &stereo), &[0.4, -0.4]));
        // a one-channel input has only one channel, whatever was asked
        let mono = [0.1f32, 0.3];
        for sel in [
            ChannelSelect::Left,
            ChannelSelect::Right,
            ChannelSelect::Mix,
        ] {
            assert!(close(&run(sel, 1, &mono), &[0.1, 0.3]), "{sel:?}");
        }
        // three channels: the mean of all three; a partial frame at the end is ignored
        let three = [0.3f32, 0.6, 0.0, 0.1, 0.2, 0.3, 0.9];
        assert!(close(&run(ChannelSelect::Mix, 3, &three), &[0.3, 0.2]));
        // zero channels is treated as one and does not panic
        assert!(close(&run(ChannelSelect::Right, 0, &mono), &[0.1, 0.3]));
    }

    #[test]
    fn i16_channels_are_scaled_and_chosen() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(4);
        push_mono_i16_select(&[16384, -16384, 0, 32767], 2, ChannelSelect::Right, &mut p);
        assert!((c.pop().unwrap() + 0.5).abs() < 1e-6);
        assert!((c.pop().unwrap() - 32767.0 / 32768.0).abs() < 1e-6);
        push_mono_i16_select(&[16384, -16384], 2, ChannelSelect::Mix, &mut p);
        assert!(c.pop().unwrap().abs() < 1e-6);
    }

    #[test]
    fn the_names_round_trip_and_unknown_is_left() {
        for s in [
            ChannelSelect::Left,
            ChannelSelect::Right,
            ChannelSelect::Mix,
        ] {
            assert_eq!(ChannelSelect::parse(s.as_str()), s);
        }
        assert_eq!(ChannelSelect::parse("stereo"), ChannelSelect::Left);
        assert_eq!(ChannelSelect::default(), ChannelSelect::Left);
    }

    #[test]
    fn i16_is_scaled() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(4);
        push_mono_i16(&[-32768, 16384], 1, &mut p);
        assert!((c.pop().unwrap() + 1.0).abs() < 1e-9);
        assert!((c.pop().unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn i16_stereo_takes_channel_zero() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(4);
        push_mono_i16(&[16384, 0, -16384, 0], 2, &mut p);
        assert!((c.pop().unwrap() - 0.5).abs() < 1e-9);
        assert!((c.pop().unwrap() + 0.5).abs() < 1e-9);
    }

    #[test]
    fn overflow_drops_and_counts() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(4);
        let input: Vec<f32> = (0..10).map(|i| i as f32).collect();
        assert_eq!(push_mono_f32(&input, 1, &mut p), 6);
        for i in 0..4 {
            assert!((c.pop().unwrap() - i as f32).abs() < 1e-9);
        }
        assert!(c.pop().is_err());
    }

    #[test]
    fn zero_channels_does_not_panic() {
        let (mut p, _c) = rtrb::RingBuffer::<f32>::new(4);
        assert_eq!(push_mono_f32(&[1.0, 2.0], 0, &mut p), 0);
    }

    #[test]
    fn listing_without_devices_does_not_panic() {
        // may be Ok(empty) or Err on a machine without sound hardware
        let _ = list_input_devices();
    }

    #[test]
    fn start_unknown_device_is_an_error() {
        assert!(Capture::start(Some("no such device")).is_err());
    }

    #[test]
    fn a_default_up_to_48k_is_kept_and_a_higher_one_is_lowered_when_the_device_allows() {
        // the usual cases keep what the system set
        for d in [8000, 16000, 44100, 48000] {
            assert_eq!(choose_rate(d, &[(8000, 192_000)]), d);
        }
        // a card at 192 kHz that offers a range: 48 kHz
        assert_eq!(choose_rate(192_000, &[(8000, 192_000)]), 48000);
        assert_eq!(choose_rate(96_000, &[(44100, 192_000)]), 48000);
        // a device that offers no 48 kHz gets the next of the list it does offer
        assert_eq!(
            choose_rate(192_000, &[(44100, 44100), (192_000, 192_000)]),
            44100
        );
        assert_eq!(
            choose_rate(192_000, &[(96_000, 96_000), (192_000, 192_000)]),
            96_000
        );
        // a device that only has its default (WASAPI shared mode): the default stays
        assert_eq!(choose_rate(192_000, &[(192_000, 192_000)]), 192_000);
        assert_eq!(choose_rate(192_000, &[]), 192_000);
        // a rate the decoder does not know is never chosen
        assert_eq!(
            choose_rate(192_000, &[(47_000, 47_000), (192_000, 192_000)]),
            192_000
        );
    }

    #[test]
    fn the_hint_appears_only_above_48k() {
        assert!(!rate_is_high(48000) && !rate_is_high(8000));
        assert!(rate_is_high(48001) && rate_is_high(192_000));
    }

    #[test]
    fn the_ring_holds_ten_seconds() {
        assert_eq!(RING_SECONDS, 10);
    }

    #[test]
    fn supported_rates_match_spec() {
        assert_eq!(SUPPORTED_RATES.len(), 10);
        assert!(SUPPORTED_RATES.contains(&12000) && SUPPORTED_RATES.contains(&192_000));
    }
}
