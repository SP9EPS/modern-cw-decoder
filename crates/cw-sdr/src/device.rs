//! The device trait and its plain data types.

use crate::DeviceError;
use serde::{Deserialize, Serialize};

/// One IQ frame (I, Q), full scale = 1.0 (as `cw_iq::IqReader` delivers).
pub type Frame = (f32, f32);

/// What a device is and offers.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    /// Human-readable name (driver and serial or file name).
    pub name: String,
    /// Sample rates the device offers (frames per second); empty when it takes any.
    pub sample_rates: Vec<u32>,
    /// Lowest and highest centre frequency in Hz.
    pub center_range_hz: (f64, f64),
}

/// The settings of a device. After `start` and `apply` the device returns the values it really uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Centre frequency in Hz.
    pub center_hz: f64,
    /// Frames per second.
    pub sample_rate: u32,
    /// Gain in dB (`None`: leave as is).
    pub gain_db: Option<f32>,
    /// Automatic gain control.
    pub agc: bool,
    /// Antenna name (`None`: leave as is).
    pub antenna: Option<String>,
}

/// A change requested while receiving. Bias-T and other driver settings are not here on purpose: they are a
/// separate, explicit action of the operator (decision D11).
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Change the centre frequency (Hz).
    Retune(f64),
    /// Set the gain (dB).
    Gain(f32),
    /// Switch the AGC.
    Agc(bool),
    /// Choose an antenna.
    Antenna(String),
    /// Change the sample rate: a full cycle (stream closed, rate set, read back, stream opened).
    Rate(u32),
}

/// What a device that answers late says between two reads (see [`IqDevice::late_answer`]).
#[derive(Clone, Debug, PartialEq)]
pub enum LateAnswer {
    /// The settings changed at this place of the stream (the next frame read is on them).
    Settings(Settings),
    /// The oldest change not yet answered is done; the settings in force.
    Applied(Settings),
    /// The oldest change not yet answered was refused; the settings are as before.
    Refused(DeviceError),
}

/// A source of IQ frames. Implementations are used from one thread (the device thread of the receiver).
pub trait IqDevice: Send {
    /// What the device is and offers.
    fn describe(&self) -> DeviceInfo;
    /// Opens the stream with `settings`; returns the values in force.
    fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError>;
    /// Fills `out` with up to `out.len()` frames and returns how many (at least 1 on `Ok`). Blocks for at most the
    /// device's time-out, then `Err(Timeout)`. Must not allocate.
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError>;
    /// Applies a change between reads; returns the values in force afterwards. A device that [answers late](Self::answers_late)
    /// only asks for the change here and returns the values still in force.
    fn apply(&mut self, command: &Command) -> Result<Settings, DeviceError>;
    /// Whether `Ok` of `apply` means only "asked for": the outcome then comes from [`Self::late_answer`], in the order asked.
    fn answers_late(&self) -> bool {
        false
    }
    /// The next answer that has arrived, if any; asked for between reads. `read` returns `Ok(0)` when there is one.
    fn late_answer(&mut self) -> Option<LateAnswer> {
        None
    }
    /// Closes the stream. Safe to call twice.
    fn stop(&mut self);
}
