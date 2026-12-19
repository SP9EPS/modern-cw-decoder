//! A simulated device: a deterministic scene of keyed carriers in noise, with injectable faults. No clock is used: the
//! stream is a function of the seed, the settings and the frame index, so the same frames come out for any read size.

use crate::{Command, DeviceError, DeviceInfo, Frame, IqDevice, Settings};
use cw_core::rng::Rng;
use std::f64::consts::TAU;

/// One keyed carrier at an absolute radio frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct SimTone {
    /// Radio frequency in Hz.
    pub rf_hz: f64,
    /// Amplitude (full scale = 1.0).
    pub amp: f32,
    /// Key down time in frames at the start rate; 0 = always on.
    pub on_frames: u64,
    /// Key up time in frames; 0 = always on.
    pub off_frames: u64,
}

/// The content of a simulated device.
#[derive(Clone, Debug, PartialEq)]
pub struct SimScene {
    /// Seed of the noise.
    pub seed: u64,
    /// Noise standard deviation per component.
    pub noise: f32,
    /// Carriers.
    pub tones: Vec<SimTone>,
    /// Sample rates offered (`start` and `Rate` refuse others).
    pub rates: Vec<u32>,
}

/// Faults to inject. All positions count frames delivered since the device was created, so a device made again by the
/// factory (after a reconnect) starts clean unless the factory sets faults again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimFaults {
    /// After every `n` delivered frames the next read reports an overflow that lost `lost` frames: `(n, lost)`.
    pub overflow_every: Option<(u64, u64)>,
    /// At frame `at` the next `count` reads time out: `(at, count)`.
    pub timeout_burst: Option<(u64, u32)>,
    /// At frame `at` the device disconnects (every read after it fails).
    pub disconnect_at: Option<u64>,
    /// `start` fails this many times before it works.
    pub refuse_start: u32,
    /// The stream ends at this frame (`EndOfStream`).
    pub end_at: Option<u64>,
}

/// The simulated device.
pub struct SimDevice {
    scene: SimScene,
    faults: SimFaults,
    settings: Option<Settings>,
    rng: Rng,
    /// Frames of the stream so far, lost frames included (the signal advances over a gap).
    index: u64,
    /// Frames delivered to the reader.
    delivered: u64,
    since_overflow: u64,
    timeouts_left: u32,
    timeout_done: bool,
    disconnected: bool,
    start_failures: u32,
    realtime: bool,
    started: Option<std::time::Instant>,
}

impl SimDevice {
    /// Creates a device with a scene and faults.
    pub fn new(scene: SimScene, faults: SimFaults) -> Self {
        let rng = Rng::from_seed(scene.seed);
        let start_failures = faults.refuse_start;
        SimDevice {
            scene,
            faults,
            settings: None,
            rng,
            index: 0,
            delivered: 0,
            since_overflow: 0,
            timeouts_left: 0,
            timeout_done: false,
            disconnected: false,
            start_failures,
            realtime: false,
            started: None,
        }
    }

    /// Paces the stream at the sample rate (real time) instead of delivering frames as fast as they are asked for.
    pub fn realtime(mut self, on: bool) -> Self {
        self.realtime = on;
        self
    }

    /// Generates the frame at the current stream index and advances it.
    fn frame(&mut self, s: &Settings) -> Frame {
        let rate = f64::from(s.sample_rate);
        let mut i = f64::from(self.scene.noise) * self.rng.normal();
        let mut q = f64::from(self.scene.noise) * self.rng.normal();
        for t in &self.scene.tones {
            let period = t.on_frames + t.off_frames;
            if period > 0 && self.index % period >= t.on_frames {
                continue;
            }
            let off = t.rf_hz - s.center_hz;
            if off.abs() >= rate / 2.0 {
                continue;
            }
            // phase from the absolute index: no drift and no dependence on how the stream was cut
            let cycles = (off * (self.index % s.sample_rate as u64) as f64 / rate).fract();
            let (sn, cs) = (TAU * cycles).sin_cos();
            i += f64::from(t.amp) * cs;
            q += f64::from(t.amp) * sn;
        }
        self.index += 1;
        (i as f32, q as f32)
    }

    fn check_rate(&self, rate: u32) -> Result<(), DeviceError> {
        if self.scene.rates.is_empty() || self.scene.rates.contains(&rate) {
            Ok(())
        } else {
            Err(DeviceError::Refused(format!(
                "sample rate {rate} Hz is not offered"
            )))
        }
    }
}

impl IqDevice for SimDevice {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: format!("sim:{}", self.scene.seed),
            sample_rates: self.scene.rates.clone(),
            center_range_hz: (0.0, 30.0e6),
        }
    }

    fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError> {
        if self.start_failures > 0 {
            self.start_failures -= 1;
            return Err(DeviceError::Other("simulated start failure".to_string()));
        }
        self.check_rate(settings.sample_rate)?;
        self.settings = Some(settings.clone());
        self.started = Some(std::time::Instant::now());
        Ok(settings.clone())
    }

    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let Some(s) = self.settings.clone() else {
            return Err(DeviceError::Other("the stream is not open".to_string()));
        };
        if self.disconnected
            || self
                .faults
                .disconnect_at
                .is_some_and(|at| self.delivered >= at)
        {
            self.disconnected = true;
            return Err(DeviceError::Disconnected);
        }
        if self.faults.end_at.is_some_and(|at| self.delivered >= at) {
            return Err(DeviceError::EndOfStream);
        }
        if let Some((at, count)) = self.faults.timeout_burst {
            if !self.timeout_done && self.delivered >= at {
                self.timeouts_left = count;
                self.timeout_done = true;
            }
        }
        if self.timeouts_left > 0 {
            self.timeouts_left -= 1;
            return Err(DeviceError::Timeout);
        }
        if let Some((every, lost)) = self.faults.overflow_every {
            if every > 0 && self.since_overflow >= every {
                self.since_overflow = 0;
                for _ in 0..lost {
                    self.frame(&s);
                }
                return Err(DeviceError::Overflow { lost: Some(lost) });
            }
        }
        // stop at the next fault position so that faults land on the same frame for any read size
        let mut n = out.len() as u64;
        if let Some((every, _)) = self.faults.overflow_every {
            n = n.min((every.max(1)).saturating_sub(self.since_overflow).max(1));
        }
        for at in [
            self.faults
                .timeout_burst
                .filter(|_| !self.timeout_done)
                .map(|t| t.0),
            self.faults.disconnect_at,
            self.faults.end_at,
        ]
        .into_iter()
        .flatten()
        {
            if at > self.delivered {
                n = n.min(at - self.delivered);
            }
        }
        let n = n as usize;
        if self.realtime {
            if let Some(t0) = self.started {
                let due = std::time::Duration::from_secs_f64(
                    (self.index + n as u64) as f64 / f64::from(s.sample_rate),
                );
                if let Some(wait) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
        }
        for slot in out.iter_mut().take(n) {
            *slot = self.frame(&s);
        }
        self.delivered += n as u64;
        self.since_overflow += n as u64;
        Ok(n)
    }

    fn apply(&mut self, command: &Command) -> Result<Settings, DeviceError> {
        let mut s = self
            .settings
            .clone()
            .ok_or_else(|| DeviceError::Other("the stream is not open".to_string()))?;
        match command {
            Command::Retune(hz) => {
                if !hz.is_finite() || *hz < 0.0 || *hz > 30.0e6 {
                    return Err(DeviceError::Refused(format!(
                        "frequency {hz} Hz is out of range"
                    )));
                }
                s.center_hz = *hz;
            }
            Command::Gain(g) => s.gain_db = Some(*g),
            Command::Agc(a) => s.agc = *a,
            Command::Antenna(a) => s.antenna = Some(a.clone()),
            Command::Rate(r) => {
                self.check_rate(*r)?;
                s.sample_rate = *r;
            }
        }
        self.settings = Some(s.clone());
        Ok(s)
    }

    fn stop(&mut self) {
        self.settings = None;
    }
}
