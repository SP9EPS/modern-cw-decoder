//! Listening to one track of an IQ recording (T43.8, M43): [`Listener`] reads the file from a time, converts the signal at a baseband
//! frequency to audio with the converter of the decoders ([`crate::ddc::Ddc`], SPEC §7a: mix to zero, channel filter, move to a fixed
//! pitch) and keeps the level in a range a person can listen to (a slow automatic gain). The audio is 8 kHz, mono, `f32` in -1..1.
//! A jump is a new `Listener`: the filters of the converter need [`DDC_DELAY`](crate::ddc::DDC_DELAY) samples (23 ms) to settle.
//! The result does not depend on how many samples are asked for at a time.

use crate::ddc::Ddc;
use crate::error::IqError;
use crate::iqfile::IqReader;
use std::io::{Read, Seek};

/// The sample rate of the audio, Hz (the rate of the decoders' input).
pub const LISTEN_RATE: u32 = 8000;
/// The default pitch of the tone, Hz.
pub const DEFAULT_PITCH_HZ: f64 = 600.0;
/// The default width of the channel filter, Hz.
pub const DEFAULT_WIDTH_HZ: f64 = 400.0;
/// The level the automatic gain aims at for the peaks of the signal (linear, about -12 dBFS).
pub const AGC_TARGET: f64 = 0.25;
/// The largest gain of the automatic gain, linear (90 dB): only a safety; the floor below limits the gain much earlier.
pub const AGC_MAX_GAIN: f64 = 31_623.0;
/// The mean level the quiet parts of the audio (the noise between the keying) may be raised to, linear (as the quietest smoothed level
/// of the last seconds is measured, its peaks stay under -30 dBFS): a track with no signal, or the pauses of a weak one, are not made loud.
pub const AGC_FLOOR_OUT: f64 = 0.0007;
/// The envelope of the peaks follows a rise in this many seconds and a fall in [`AGC_RELEASE_S`].
const AGC_ATTACK_S: f64 = 0.005;
/// See [`AGC_ATTACK_S`].
pub const AGC_RELEASE_S: f64 = 1.0;
/// The floor is the lowest level of the smoothed audio in [`FLOOR_BLOCKS`] blocks of [`FLOOR_BLOCK`] samples (3 s).
const FLOOR_BLOCK: usize = 2000;
/// See [`FLOOR_BLOCK`].
const FLOOR_BLOCKS: usize = 12;
/// Until the first block of the floor is complete the gain is limited to this (60 dB).
const AGC_START_MAX_GAIN: f64 = 1000.0;

/// The automatic gain: the envelope of the peaks rises fast and falls slowly; the gain is the target over the envelope, but not more
/// than raises the floor of the audio (its quietest level in the last seconds) to [`AGC_FLOOR_OUT`].
pub struct Agc {
    env: f64,
    attack: f64,
    release: f64,
    smooth: f64,
    smooth_k: f64,
    block_min: f64,
    in_block: usize,
    mins: Vec<f64>,
}

impl Default for Agc {
    fn default() -> Self {
        Self::new()
    }
}

impl Agc {
    /// A gain control in its start state (no history).
    pub fn new() -> Self {
        let k = |s: f64| 1.0 - (-1.0 / (s * f64::from(LISTEN_RATE))).exp();
        Agc {
            env: 0.0,
            attack: k(AGC_ATTACK_S),
            release: k(AGC_RELEASE_S),
            smooth: -1.0,
            smooth_k: k(0.02),
            block_min: f64::INFINITY,
            in_block: 0,
            mins: Vec::new(),
        }
    }

    /// Multiplies all that is remembered of the sound by a ratio of amplitudes: when the input changes its level by it, the output goes on
    /// as if nothing had changed.
    pub fn scale(&mut self, ratio: f64) {
        self.env *= ratio;
        // (below zero: no sample yet)
        if self.smooth >= 0.0 {
            self.smooth *= ratio;
        }
        self.block_min *= ratio;
        self.mins.iter_mut().for_each(|m| *m *= ratio);
    }

    /// Applies the gain to `x` in place, sample by sample (the result does not depend on how the audio is cut into blocks).
    pub fn process(&mut self, x: &mut [f32]) {
        for s in x {
            let a = f64::from(*s).abs();
            let k = if a > self.env {
                self.attack
            } else {
                self.release
            };
            self.env += (a - self.env) * k;
            // the smoothed level starts at the first sample: a start from zero would be taken for a floor
            if self.smooth < 0.0 {
                self.smooth = a;
            }
            self.smooth += (a - self.smooth) * self.smooth_k;
            self.block_min = self.block_min.min(self.smooth);
            self.in_block += 1;
            if self.in_block == FLOOR_BLOCK {
                self.mins.push(self.block_min);
                if self.mins.len() > FLOOR_BLOCKS {
                    self.mins.remove(0);
                }
                self.block_min = f64::INFINITY;
                self.in_block = 0;
            }
            let mut gain = (AGC_TARGET / self.env.max(1e-9)).min(AGC_MAX_GAIN);
            if self.mins.is_empty() {
                gain = gain.min(AGC_START_MAX_GAIN);
            } else {
                let floor = self.mins.iter().copied().fold(self.block_min, f64::min);
                gain = gain.min(AGC_FLOOR_OUT / floor.max(1e-12));
            }
            *s = (f64::from(*s) * gain).clamp(-1.0, 1.0) as f32;
        }
    }
}

/// The audio of one signal of a recording from a time on.
pub struct Listener {
    ddc: Ddc,
    agc: Option<Agc>,
    frame: u64,
    frames: u64,
    rate: u32,
    frames_per_sample: usize,
    pending: Vec<f32>,
    flushed: bool,
}

impl Listener {
    /// A listener for the signal at baseband frequency `bb_hz` of a file with `rate` frames per second and `frames` frames, from
    /// `start_s` seconds, with the tone at `pitch_hz` and the channel filter `width_hz` wide (200..=1000, the pitch must leave room
    /// for the filter, as [`Ddc::new`] says). `agc` = the automatic gain; without it the audio has the level of the converter times
    /// `gain` (what the decoders get).
    pub fn new(
        rate: u32,
        frames: u64,
        bb_hz: f64,
        start_s: f64,
        pitch_hz: f64,
        width_hz: f64,
        gain: Option<f64>,
    ) -> Result<Self, IqError> {
        let ddc = Ddc::new(rate, bb_hz, pitch_hz, width_hz, gain.unwrap_or(1.0))?;
        let frame = ((start_s.max(0.0) * f64::from(rate)) as u64).min(frames);
        Ok(Listener {
            ddc,
            agc: gain.is_none().then(Agc::new),
            frame,
            frames,
            rate,
            frames_per_sample: (rate / LISTEN_RATE) as usize,
            pending: Vec::new(),
            flushed: false,
        })
    }

    /// The time of the file the next frame to read is at, seconds.
    pub fn position_s(&self) -> f64 {
        self.frame as f64 / f64::from(self.rate)
    }

    /// Whether the file has been read to its end and the audio given out.
    pub fn finished(&self) -> bool {
        self.flushed && self.pending.is_empty()
    }

    /// Reads from `reader` and returns up to `max` samples of audio (fewer at the end of the file; an empty answer once
    /// [`Listener::finished`]). The reader may be shared with others: the position is set here.
    pub fn read<R: Read + Seek>(
        &mut self,
        reader: &mut IqReader<R>,
        max: usize,
    ) -> Result<Vec<f32>, IqError> {
        let mut frames = Vec::new();
        while self.pending.len() < max && self.frame < self.frames {
            let want = ((max - self.pending.len()) * self.frames_per_sample)
                .clamp(self.frames_per_sample, 1 << 17);
            let want = want.min((self.frames - self.frame) as usize);
            reader.seek(self.frame)?;
            frames.clear();
            let n = reader.read(&mut frames, want)?;
            if n == 0 {
                self.frame = self.frames;
                break;
            }
            self.frame += n as u64;
            let mut audio = Vec::new();
            self.ddc.process(&frames, &mut audio);
            if let Some(agc) = self.agc.as_mut() {
                agc.process(&mut audio);
            }
            self.pending.extend(audio);
        }
        if self.frame >= self.frames && !self.flushed {
            let mut audio = Vec::new();
            self.ddc.finish(&mut audio);
            if let Some(agc) = self.agc.as_mut() {
                agc.process(&mut audio);
            }
            self.pending.extend(audio);
            self.flushed = true;
        }
        let n = max.min(self.pending.len());
        Ok(self.pending.drain(..n).collect())
    }
}
