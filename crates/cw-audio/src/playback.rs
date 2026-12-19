//! Playing a stream of 8 kHz audio on an output device (T43.8): the sound of a track of an IQ recording.
//!
//! The producer (a thread of the program) hands 8 kHz samples to [`Playback::push`]; they are brought to the rate of the device by
//! [`Upsampler`] (windowed-sinc interpolation) and queued in a lock-free ring; the output callback only moves them to the device (no
//! allocation, no lock, no I/O in the callback). A callback that finds the ring empty while the stream is armed counts one
//! underrun ([`Playback::underruns`]).

use crate::capture::{StreamError, StreamErrorKind};
use crate::error::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The rate of the audio that is pushed, Hz.
pub const INPUT_RATE: u32 = 8000;
/// Seconds of device audio the ring holds.
const RING_S: usize = 2;
/// Input samples on each side of the interpolation point (the kernel is `2 * HALF` taps).
const HALF: usize = 12;
/// Positions of the interpolation point the kernel is tabulated at (linear between them).
const PHASES: usize = 256;

/// Interpolates audio from [`INPUT_RATE`] to another rate with a windowed-sinc kernel (cut-off at the Nyquist rate of the input).
pub struct Upsampler {
    step: f64,
    /// Number of output samples made so far: the position of the next one is `HALF - 1 + made * step` input samples from the start of the
    /// stream (computed afresh each time, so the result does not depend on how the input is cut into blocks).
    made: u64,
    /// Input samples dropped from the front of `hist`.
    dropped: usize,
    hist: Vec<f32>,
    table: Vec<f32>,
}

impl Upsampler {
    /// An interpolator to `rate` Hz (the output rate must not be below the input rate).
    pub fn new(rate: u32) -> Self {
        let mut table = Vec::with_capacity((PHASES + 1) * 2 * HALF);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            for k in 0..2 * HALF {
                // tap k sits at distance (k - (HALF - 1)) - frac from the interpolation point
                let x = k as f64 - (HALF as f64 - 1.0) - frac;
                let sinc = if x.abs() < 1e-12 {
                    1.0
                } else {
                    (PI * x).sin() / (PI * x)
                };
                let w = 0.42
                    + 0.5 * (PI * x / HALF as f64).cos()
                    + 0.08 * (2.0 * PI * x / HALF as f64).cos();
                table.push((sinc * w.max(0.0)) as f32);
            }
        }
        Upsampler {
            step: f64::from(INPUT_RATE) / f64::from(rate.max(INPUT_RATE)),
            made: 0,
            dropped: 0,
            hist: vec![0.0; 2 * HALF],
            table,
        }
    }

    /// The number of samples [`Upsampler::process`] makes at most from `n` input samples.
    pub fn max_out(&self, n: usize) -> usize {
        (n as f64 / self.step).ceil() as usize + 1
    }

    /// Interpolates `input`, appends the output to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.hist.extend_from_slice(input);
        // the output sample at `g` needs the input samples g - (HALF - 1) ..= g + HALF (stream indices)
        loop {
            let g = (HALF - 1) as f64 + self.made as f64 * self.step;
            let base_global = g.floor() as usize;
            if base_global + HALF + 1 > self.dropped + self.hist.len() {
                break;
            }
            let base = base_global - self.dropped;
            let ph = (g - base_global as f64) * PHASES as f64;
            let (p0, w1) = (ph.floor() as usize, (ph - ph.floor()) as f32);
            let t0 = &self.table[p0 * 2 * HALF..(p0 + 1) * 2 * HALF];
            let t1 = &self.table[(p0 + 1) * 2 * HALF..(p0 + 2) * 2 * HALF];
            let win = &self.hist[base + 1 - HALF..base + 1 + HALF];
            let mut acc = 0.0f32;
            for k in 0..2 * HALF {
                acc += win[k] * (t0[k] + (t1[k] - t0[k]) * w1);
            }
            out.push(acc);
            self.made += 1;
        }
        // forget what no later output needs
        let g = (HALF - 1) as f64 + self.made as f64 * self.step;
        let keep_from = (g.floor() as usize + 1).saturating_sub(HALF);
        if keep_from > self.dropped + 4096 {
            self.hist.drain(..keep_from - self.dropped);
            self.dropped = keep_from;
        }
    }
}

/// Samples the callback of a 16-bit device converts at a time; the buffer is made before the stream starts, so the callback never
/// allocates (a larger device buffer is done in several pieces).
const I16_CHUNK: usize = 1 << 15;

/// What the output callback and the producer share.
struct Shared {
    underruns: AtomicU64,
    armed: AtomicBool,
    /// The number of flushes asked for by the producer.
    flush_asked: AtomicU64,
    /// The number of flushes the callback has done (the ring is empty of what was queued before it).
    flush_done: AtomicU64,
    /// The last error the stream reported (set by the error callback, never in the audio callback).
    error: Mutex<Option<StreamError>>,
}

/// What the callback does with the ring: moves samples to `data` (`channels` interleaved, the same sample in each); on an empty
/// ring writes silence and, when armed, counts one underrun per callback.
fn fill(consumer: &mut rtrb::Consumer<f32>, shared: &Shared, data: &mut [f32], channels: usize) {
    let asked = shared.flush_asked.load(Ordering::Acquire);
    if asked != shared.flush_done.load(Ordering::Relaxed) {
        while consumer.pop().is_ok() {}
        shared.flush_done.store(asked, Ordering::Release);
    }
    let mut starved = false;
    for frame in data.chunks_mut(channels) {
        match consumer.pop() {
            Ok(s) => frame.fill(s),
            Err(_) => {
                starved = true;
                frame.fill(0.0);
            }
        }
    }
    if starved && shared.armed.load(Ordering::Relaxed) {
        shared.underruns.fetch_add(1, Ordering::Relaxed);
    }
}

/// The callback of a 16-bit device: [`fill`] in pieces of `tmp` (made before the stream starts), converted to `i16`.
fn fill_i16(
    consumer: &mut rtrb::Consumer<f32>,
    shared: &Shared,
    data: &mut [i16],
    tmp: &mut [f32],
    channels: usize,
) {
    let piece = (tmp.len() / channels) * channels;
    for chunk in data.chunks_mut(piece.max(1)) {
        let t = &mut tmp[..chunk.len()];
        fill(consumer, shared, t, channels);
        for (o, s) in chunk.iter_mut().zip(t.iter()) {
            *o = (s * 32767.0) as i16;
        }
    }
}

/// An open output stream that plays audio pushed at 8 kHz; dropping it stops the stream.
pub struct Playback {
    _stream: Stream,
    producer: rtrb::Producer<f32>,
    up: Upsampler,
    rate: u32,
    volume: f32,
    shared: Arc<Shared>,
    scratch: Vec<f32>,
    device: String,
}

impl Playback {
    /// Opens the named output device (`None` = the system default) and starts a silent stream.
    pub fn new(device: Option<&str>) -> Result<Playback, AudioError> {
        let host = cpal::default_host();
        let backend = |e: &dyn std::fmt::Display| AudioError::Backend(e.to_string());
        // a device that is not there (or a host that is not) is the "no such output device" of the name asked for, whatever the backend says
        let asked = device.unwrap_or("default output");
        let lost = |e: cpal::Error| {
            if StreamErrorKind::from_cpal(e.kind()) == StreamErrorKind::Lost {
                AudioError::OutputDeviceNotFound(asked.to_string())
            } else {
                AudioError::Backend(e.to_string())
            }
        };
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
        let device_name = dev
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_default();
        let supported = dev.default_output_config().map_err(lost)?;
        let rate = supported.sample_rate();
        let format = supported.sample_format();
        let channels = usize::from(supported.channels()).max(1);
        let config = supported.config();
        let shared = Arc::new(Shared {
            underruns: AtomicU64::new(0),
            armed: AtomicBool::new(false),
            flush_asked: AtomicU64::new(0),
            flush_done: AtomicU64::new(0),
            error: Mutex::new(None),
        });
        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(rate as usize * RING_S);
        let err_sh = Arc::clone(&shared);
        let on_error = move |e: cpal::Error| {
            if let Ok(mut slot) = err_sh.error.lock() {
                *slot = Some(StreamError {
                    kind: StreamErrorKind::from_cpal(e.kind()),
                    text: e.to_string(),
                });
            }
        };
        let sh = Arc::clone(&shared);
        let stream = match format {
            SampleFormat::F32 => dev.build_output_stream(
                config,
                move |data: &mut [f32], _| fill(&mut consumer, &sh, data, channels),
                on_error,
                None,
            ),
            SampleFormat::I16 => {
                // allocated here, not in the callback
                let mut tmp: Vec<f32> = vec![0.0; I16_CHUNK];
                dev.build_output_stream(
                    config,
                    move |data: &mut [i16], _| {
                        fill_i16(&mut consumer, &sh, data, &mut tmp, channels)
                    },
                    on_error,
                    None,
                )
            }
            other => return Err(AudioError::UnsupportedFormat(format!("{other:?}"))),
        }
        .map_err(lost)?;
        stream.play().map_err(lost)?;
        Ok(Playback {
            _stream: stream,
            producer,
            up: Upsampler::new(rate),
            rate,
            volume: 1.0,
            shared,
            scratch: Vec::new(),
            device: device_name,
        })
    }

    /// The name of the device the stream plays on (also when the system default was asked for).
    pub fn device_name(&self) -> &str {
        &self.device
    }

    /// The error the stream reported since it was opened (a device that went away, for one), if any; the stream does not recover
    /// from it: the caller opens a new one.
    pub fn error(&self) -> Option<StreamError> {
        self.shared.error.lock().ok().and_then(|e| e.clone())
    }

    /// The sample rate of the device, Hz.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The volume of what is pushed from now on (0 to 1; values outside are limited).
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Seconds of audio waiting in the ring (none while a flush waits for the callback).
    pub fn queued_s(&self) -> f64 {
        if !self.flushed() {
            // what is in the ring is of before the flush and is about to be dropped
            return 0.0;
        }
        (self.producer.buffer().capacity() - self.producer.slots()) as f64 / f64::from(self.rate)
    }

    /// Whether the callback has emptied the ring after the last [`Playback::flush`]; until then [`Playback::push`] takes nothing (what
    /// was queued before the flush must not mix with what comes after it, and the ring is emptied by the callback only).
    pub fn flushed(&self) -> bool {
        self.shared.flush_done.load(Ordering::Acquire)
            == self.shared.flush_asked.load(Ordering::Acquire)
    }

    /// Queues as much of `audio` (8 kHz) as the ring takes and returns how many input samples were taken (none before a flush is
    /// done, see [`Playback::flushed`]); the rest is for the next call.
    pub fn push(&mut self, audio: &[f32]) -> usize {
        if !self.flushed() {
            return 0;
        }
        let free = self.producer.slots();
        let mut n = audio.len();
        while n > 0 && self.up.max_out(n) > free {
            n = n * 3 / 4;
        }
        if n == 0 {
            return 0;
        }
        self.scratch.clear();
        self.up.process(&audio[..n], &mut self.scratch);
        for s in &self.scratch {
            // `max_out` guarantees the room
            let _ = self.producer.push(s * self.volume);
        }
        n
    }

    /// Whether a callback that finds the ring empty counts an underrun (off while the playback is paused or waits for audio).
    pub fn arm(&mut self, on: bool) {
        self.shared.armed.store(on, Ordering::Relaxed);
    }

    /// Drops what is queued and forgets the filter state (a jump or a new track).
    pub fn flush(&mut self) {
        self.shared.flush_asked.fetch_add(1, Ordering::AcqRel);
        self.up = Upsampler::new(self.rate);
    }

    /// The callbacks that found the ring empty while armed, since the stream was opened.
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * PI * hz * i as f64 / rate).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_level_and_the_number_of_samples_follows_the_ratio() {
        for rate in [8000u32, 44_100, 48_000, 96_000] {
            let mut up = Upsampler::new(rate);
            let input = tone(600.0, 8000.0, 8000);
            let mut out = Vec::new();
            for block in input.chunks(333) {
                up.process(block, &mut out);
            }
            let want = (8000.0 * f64::from(rate) / 8000.0) as usize;
            assert!(
                out.len().abs_diff(want) <= 2 * HALF * (rate as usize / 8000 + 1),
                "{rate}: {} vs {want}",
                out.len()
            );
            let mid = &out[out.len() / 4..out.len() * 3 / 4];
            assert!(
                (rms(mid) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01,
                "{rate}: rms {}",
                rms(mid)
            );
            // the pitch: zero crossings per second
            let crossings = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
            let secs = mid.len() as f64 / f64::from(rate);
            assert!(
                (crossings / secs - 600.0).abs() < 8.0,
                "{rate}: {}",
                crossings / secs
            );
        }
    }

    #[test]
    fn the_output_does_not_depend_on_the_size_of_the_input_blocks() {
        let input = tone(700.0, 8000.0, 5000);
        let run = |size: usize| {
            let mut up = Upsampler::new(44_100);
            let mut out = Vec::new();
            for b in input.chunks(size) {
                up.process(b, &mut out);
            }
            out
        };
        assert_eq!(run(1), run(5000));
        assert_eq!(run(97), run(4096));
    }

    #[test]
    fn the_images_of_the_8_khz_audio_are_far_below_the_tone() {
        // a 3 kHz tone at 8 kHz has its image at 5 kHz in the output: it must be low
        let mut up = Upsampler::new(48_000);
        let mut out = Vec::new();
        up.process(&tone(3000.0, 8000.0, 8000), &mut out);
        let mid = &out[out.len() / 4..out.len() * 3 / 4];
        let dft = |hz: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in mid.iter().enumerate() {
                let ph = 2.0 * PI * hz * i as f64 / 48_000.0;
                re += f64::from(*v) * ph.cos();
                im += f64::from(*v) * ph.sin();
            }
            (re * re + im * im).sqrt() / mid.len() as f64
        };
        let (wanted, image) = (dft(3000.0), dft(5000.0));
        assert!(image < wanted * 0.01, "tone {wanted}, image {image}");
    }

    fn shared() -> Shared {
        Shared {
            underruns: AtomicU64::new(0),
            armed: AtomicBool::new(false),
            flush_asked: AtomicU64::new(0),
            flush_done: AtomicU64::new(0),
            error: Mutex::new(None),
        }
    }

    #[test]
    fn the_callback_moves_samples_fills_every_channel_and_counts_a_starved_callback_once_when_armed(
    ) {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(16);
        for i in 0..6 {
            p.push(i as f32).unwrap();
        }
        let sh = shared();
        let mut data = [9.0f32; 8]; // 4 frames of 2 channels
        fill(&mut c, &sh, &mut data, 2);
        assert_eq!(data, [0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0]);
        assert_eq!(sh.underruns.load(Ordering::Relaxed), 0);
        sh.armed.store(false, Ordering::Relaxed);
        let mut data = [9.0f32; 8]; // two samples left, then silence: starved but not armed
        fill(&mut c, &sh, &mut data, 2);
        assert_eq!(data, [4.0, 4.0, 5.0, 5.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(sh.underruns.load(Ordering::Relaxed), 0);
        sh.armed.store(true, Ordering::Relaxed);
        fill(&mut c, &sh, &mut data, 2);
        fill(&mut c, &sh, &mut data, 2);
        assert_eq!(sh.underruns.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_flush_drops_what_is_queued() {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(16);
        for _ in 0..10 {
            p.push(1.0).unwrap();
        }
        let sh = shared();
        sh.flush_asked.store(1, Ordering::Relaxed);
        let mut data = [9.0f32; 4];
        fill(&mut c, &sh, &mut data, 1);
        assert_eq!(data, [0.0; 4]);
        assert!(c.is_empty());
        // the callback says it did it: the producer may queue again, and a second callback does not empty the ring again
        assert_eq!(sh.flush_done.load(Ordering::Relaxed), 1);
        p.push(2.0).unwrap();
        fill(&mut c, &sh, &mut data, 1);
        assert_eq!(data, [2.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_16_bit_callback_with_a_buffer_larger_than_its_piece_converts_all_of_it_without_growing_its_buffer(
    ) {
        let (mut p, mut c) = rtrb::RingBuffer::<f32>::new(64);
        for i in 0..20 {
            p.push(i as f32 / 100.0).unwrap();
        }
        let sh = shared();
        let mut tmp = vec![0.0f32; 6]; // 3 frames of 2 channels per piece
        let cap = tmp.capacity();
        let mut data = [7i16; 14]; // 7 frames: pieces of 6, 6 and 2 samples
        fill_i16(&mut c, &sh, &mut data, &mut tmp, 2);
        assert_eq!(tmp.capacity(), cap);
        for (frame, want) in data.chunks(2).zip(0..7) {
            let v = (want as f32 / 100.0 * 32767.0) as i16;
            assert_eq!(frame, [v, v]);
        }
    }

    #[test]
    fn a_missing_device_is_an_error_not_a_panic() {
        assert!(Playback::new(Some("no such device, really")).is_err());
    }
}
