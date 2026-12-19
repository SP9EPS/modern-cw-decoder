//! `SoapyDevice`: the [`IqDevice`] of one SoapySDR receiver (first receive channel). Receive only: no transmit stream is
//! ever created. Compiled with the `soapy` feature.

use crate::plan::{
    bias_is_off, center_hint, center_range, check_center, check_rate, choose_format, cut_text,
    default_gain_db, discrete_rates, effective_center_range, plan_rates, profile_for,
    profile_for_device, validate_antenna, validate_label, wants_direct, DeviceProfile, FormatPlan,
    RatePlan, StreamFormat, BIAS_KEYS,
};
use cw_sdr::decimate::Decimator;
use cw_sdr::{Command, DeviceError, DeviceInfo, Frame, IqDevice, Settings};
use num_complex::Complex;
use soapysdr::{Args, Device, Direction::Rx, ErrorCode, RxStream};

/// The only channel used.
const CHANNEL: usize = 0;
/// Time-out of one read (microseconds). The receiver counts 20 time-outs in a row as "not responding".
const READ_TIMEOUT_US: i64 = 100_000;
/// Bounds of the scratch buffer (frames) that follows the MTU of the stream.
const SCRATCH_MIN: usize = 256;
const SCRATCH_MAX: usize = 1 << 18;
/// Longest driver message kept in an error (bytes).
const MAX_MESSAGE: usize = 200;
/// Two centre frequencies closer than this (Hz) are the same tuning (for the check after a failed command).
const SAME_CENTER_HZ: f64 = 0.5;
/// Most reads of the device for one call of a decimated read (the first output needs a whole filter of input).
const MAX_DECIMATION_READS: usize = 1000;

enum Stream {
    Cs16(RxStream<Complex<i16>>),
    Cf32(RxStream<Complex<f32>>),
}

/// A SoapySDR receiver as an [`IqDevice`].
pub struct SoapyDevice {
    dev: Device,
    info: DeviceInfo,
    plan: FormatPlan,
    has_gain: bool,
    has_gain_mode: bool,
    /// The profile of the receiver family (RTL-SDR, Airspy), when the helper knows it (T44.27).
    profile: Option<&'static DeviceProfile>,
    /// The gain range the driver reports `(min, max)` in dB.
    gain_range: Option<(f64, f64)>,
    /// The rate of the device and of the delivered stream (equal unless the helper decimates).
    rates: RatePlan,
    /// The decimator of the stream; `None` when the rates are equal.
    dec: Option<Decimator>,
    /// Frames read from the device before the decimator, and decimated frames not yet handed on.
    raw: Vec<Frame>,
    ready: Vec<Frame>,
    ready_pos: usize,
    bias_keys: Vec<&'static str>,
    /// The values reported by the last successful `start` or `apply` (what the receiver believes is in force).
    in_force: Option<Settings>,
    stream: Option<Stream>,
    scratch16: Vec<Complex<i16>>,
    scratch32: Vec<Complex<f32>>,
    started: bool,
    /// Whether direct sampling is on at the device now (`None`: not set yet by this helper). Only a receiver whose profile has it.
    direct_on: Option<bool>,
}

/// What to try when a receiver of a family with a profile cannot be opened (appended to the message).
fn open_hint(label: &str) -> &'static str {
    let id = label
        .split(',')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim() == "driver")
        .map_or("", |(_, v)| v.trim());
    match profile_for(id).map(|p| p.id) {
        Some("rtlsdr") => " (close every other program that uses the dongle; on Windows the dongle needs the WinUSB driver, for example through Zadig)",
        Some("airspy" | "airspyhf") => " (close every other program that uses the receiver; check the Airspy driver and the SoapySDR module)",
        _ => "",
    }
}

/// The error of a failed setting or setup call.
fn refuse(e: &soapysdr::Error) -> DeviceError {
    let text = cut_text(&e.message, MAX_MESSAGE);
    match e.code {
        ErrorCode::NotSupported => DeviceError::Unsupported(text),
        _ => DeviceError::Refused(text),
    }
}

/// Maps an error code of a stream read to the error of the device trait: a time-out stays a time-out; an overflow, a
/// corrupt packet or a time error is a gap in the stream (the stream goes on); anything else loses the device (the receiver
/// closes it and opens it again).
pub fn map_read_error(code: ErrorCode, message: &str) -> DeviceError {
    match code {
        ErrorCode::Timeout => DeviceError::Timeout,
        ErrorCode::Overflow | ErrorCode::Corruption | ErrorCode::TimeError => {
            DeviceError::Overflow { lost: None }
        }
        ErrorCode::NotSupported => DeviceError::Unsupported(cut_text(message, MAX_MESSAGE)),
        _ => DeviceError::Other(cut_text(message, MAX_MESSAGE)),
    }
}

impl SoapyDevice {
    /// Opens the device with this label (`driver=…`, checked by [`validate_label`]) and looks at what it offers: channels,
    /// formats, ranges. Nothing is streaming and nothing is changed on the device yet.
    pub fn open(label: &str) -> Result<SoapyDevice, DeviceError> {
        let label = validate_label(label)?;
        let dev = Device::new(Args::from(label.as_str())).map_err(|e| {
            DeviceError::Other(format!(
                "cannot open {label}: {}{}",
                cut_text(&e.message, MAX_MESSAGE),
                open_hint(&label)
            ))
        })?;
        Self::from_device(dev)
    }

    /// Wraps an open device (see [`SoapyDevice::open`]).
    fn from_device(dev: Device) -> Result<SoapyDevice, DeviceError> {
        if dev.num_channels(Rx).map_err(|e| refuse(&e))? == 0 {
            return Err(DeviceError::Refused(
                "the device has no receive channel".to_string(),
            ));
        }
        let (native, full_scale) = dev
            .native_stream_format(Rx, CHANNEL)
            .map_err(|e| refuse(&e))?;
        let offered: Vec<String> = dev
            .stream_formats(Rx, CHANNEL)
            .map_err(|e| refuse(&e))?
            .iter()
            .map(|f| f.as_str().to_string())
            .collect();
        let plan = choose_format(native.as_str(), full_scale, &offered)?;
        let rates: Vec<(f64, f64, f64)> = dev
            .get_sample_rate_range(Rx, CHANNEL)
            .unwrap_or_default()
            .iter()
            .map(|r| (r.minimum, r.maximum, r.step))
            .collect();
        let freqs: Vec<(f64, f64)> = dev
            .frequency_range(Rx, CHANNEL)
            .unwrap_or_default()
            .iter()
            .map(|r| (r.minimum, r.maximum))
            .collect();
        let driver_key = dev.driver_key().unwrap_or_default();
        // the strings that tell a Blog V3 or V4 from another RTL-SDR: what the driver reports about the hardware (T44.29)
        let mut identity: Vec<String> = vec![dev.hardware_key().unwrap_or_default()];
        if let Ok(h) = dev.hardware_info() {
            for key in ["manufacturer", "product", "label"] {
                identity.extend(h.get(key).map(str::to_string));
            }
        }
        let identity_refs: Vec<&str> = identity.iter().map(String::as_str).collect();
        let profile = profile_for_device(&driver_key, &identity_refs);
        let center_range_hz = effective_center_range(profile, center_range(&freqs));
        let name = format!(
            "{} {}",
            dev.driver_key().unwrap_or_default(),
            dev.hardware_key().unwrap_or_default()
        );
        let gain_range = dev
            .gain_range(Rx, CHANNEL)
            .ok()
            .map(|r| (r.minimum, r.maximum));
        let has_gain = dev.list_gains(Rx, CHANNEL).is_ok_and(|g| !g.is_empty());
        let has_gain_mode = dev.has_gain_mode(Rx, CHANNEL).unwrap_or(false);
        Ok(SoapyDevice {
            dev,
            info: DeviceInfo {
                name: cut_text(name.trim(), cw_sdr::proto::MAX_TEXT),
                sample_rates: discrete_rates(&rates),
                center_range_hz,
            },
            plan,
            has_gain,
            has_gain_mode,
            profile,
            gain_range,
            rates: RatePlan {
                device_rate: 0,
                out_rate: 0,
            },
            dec: None,
            raw: Vec::new(),
            ready: Vec::new(),
            ready_pos: 0,
            bias_keys: Vec::new(),
            in_force: None,
            stream: None,
            scratch16: Vec::new(),
            scratch32: Vec::new(),
            started: false,
            direct_on: None,
        })
    }

    /// The stream format and scale chosen for this device.
    pub fn plan(&self) -> FormatPlan {
        self.plan
    }

    /// The profile of the receiver family, when the helper has one (RTL-SDR, Airspy).
    pub fn profile(&self) -> Option<&'static DeviceProfile> {
        self.profile
    }

    /// The rate of the device and the rate of the frames it delivers (they differ when the helper decimates).
    pub fn rates(&self) -> RatePlan {
        self.rates
    }

    /// The setting key through which the bias tee was switched off at the last start (`None`: the device has no such key).
    pub fn bias_key(&self) -> Option<&'static str> {
        self.bias_keys.first().copied()
    }

    /// Writes `false` to one bias-T key and reads it back: only a clear "off" passes (an unreadable, empty or unknown
    /// value is an error, decision D11).
    fn switch_bias_off(&self, key: &str) -> Result<(), DeviceError> {
        self.dev.write_setting(key, "false").map_err(|e| {
            DeviceError::Refused(format!(
                "cannot switch {key} off: {}",
                cut_text(&e.message, MAX_MESSAGE)
            ))
        })?;
        match self.dev.read_setting(key) {
            Ok(now) if bias_is_off(&now) => Ok(()),
            Ok(now) => Err(DeviceError::Refused(format!(
                "the bias tee ({key}) is not off after it was switched off: it reads {:?}",
                cut_text(&now, 32)
            ))),
            Err(e) => Err(DeviceError::Refused(format!(
                "the bias tee ({key}) cannot be read back after it was switched off: {}",
                cut_text(&e.message, MAX_MESSAGE)
            ))),
        }
    }

    /// Switches the bias tee off, explicitly, whatever the default of the driver is (decision D11). A key is written only
    /// when the device answers to a read of it; the value is read back and anything but a clear "off" is an error.
    fn disable_bias(&mut self) -> Result<(), DeviceError> {
        self.bias_keys.clear();
        for key in BIAS_KEYS {
            let Ok(value) = self.dev.read_setting(key) else {
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            self.switch_bias_off(key)?;
            self.bias_keys.push(key);
        }
        Ok(())
    }

    /// Checks again that the bias tee is off (after the settings were applied: on some devices a change of antenna or
    /// tuner moves the bias tee too); switches it off again when it is not.
    fn keep_bias_off(&self) -> Result<(), DeviceError> {
        for &key in &self.bias_keys {
            let off = self.dev.read_setting(key).is_ok_and(|v| bias_is_off(&v));
            if !off {
                self.switch_bias_off(key)?;
            }
        }
        Ok(())
    }

    /// The rate of the delivered stream, after the device reports the rate it was set to (`Refused` when it differs).
    fn rate_in_force(&self) -> Result<u32, DeviceError> {
        let r = self.dev.sample_rate(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        let device = if self.rates.device_rate == 0 {
            r.round() as u32
        } else {
            self.rates.device_rate
        };
        check_rate(device, r)?;
        Ok(if self.rates.out_rate == 0 {
            device
        } else {
            self.rates.out_rate
        })
    }

    /// Sets the rate: `rate` is the rate of the delivered stream; for a receiver with a profile that cannot run that slowly the
    /// device gets a higher rate and the stream is decimated (see [`plan_rates`]). The decimator is made when the stream opens.
    fn set_rate(&mut self, rate: u32) -> Result<(), DeviceError> {
        let plan = plan_rates(self.profile, &self.info.sample_rates, rate)?;
        let (lo, hi) = (
            self.info.sample_rates.first().copied(),
            self.info.sample_rates.last().copied(),
        );
        if rate == 0 || (plan.ratio() == 1 && lo.zip(hi).is_some_and(|(l, h)| rate < l || rate > h))
        {
            return Err(DeviceError::Refused(format!(
                "sample rate {rate} Hz is out of range"
            )));
        }
        self.dev
            .set_sample_rate(Rx, CHANNEL, f64::from(plan.device_rate))
            .map_err(|e| refuse(&e))?;
        let actual = self.dev.sample_rate(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        check_rate(plan.device_rate, actual)?;
        self.rates = plan;
        Ok(())
    }

    /// A receiver with direct sampling (RTL-SDR Blog V3, T44.29): switches it on for a centre below the limit of the profile and off
    /// again above it, before the frequency is set. Nothing to do for other receivers. The setting is written only when the state
    /// changes (and at the first tuning).
    fn set_direct_sampling(&mut self, hz: f64) -> Result<(), DeviceError> {
        let (Some(want), Some(d)) = (
            wants_direct(self.profile, hz),
            self.profile.and_then(|p| p.direct),
        ) else {
            return Ok(());
        };
        if self.direct_on == Some(want) {
            return Ok(());
        }
        let value = if want { d.on_value } else { d.off_value };
        self.dev.write_setting(d.key, value).map_err(|e| {
            DeviceError::Refused(format!(
                "direct sampling ({}={value}) was refused by the driver: {}{}",
                d.key,
                cut_text(&e.message, MAX_MESSAGE),
                center_hint(self.profile, 0.0)
            ))
        })?;
        self.direct_on = Some(want);
        Ok(())
    }

    fn set_center(&mut self, hz: f64) -> Result<(), DeviceError> {
        let (lo, hi) = self.info.center_range_hz;
        if !hz.is_finite() || hz < lo || hz > hi {
            return Err(DeviceError::Refused(format!(
                "frequency {hz} Hz is out of range{}",
                center_hint(self.profile, hz)
            )));
        }
        self.set_direct_sampling(hz)?;
        self.dev.set_frequency(Rx, CHANNEL, hz, ()).map_err(|e| {
            DeviceError::Refused(format!(
                "{}{}",
                cut_text(&e.message, MAX_MESSAGE),
                center_hint(self.profile, hz)
            ))
        })?;
        let actual = self.dev.frequency(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        check_center(hz, actual).map(|_| ())
    }

    fn set_agc(&mut self, on: bool) -> Result<(), DeviceError> {
        if !self.has_gain_mode {
            return if on {
                Err(DeviceError::Unsupported(
                    "the device has no automatic gain".to_string(),
                ))
            } else {
                Ok(())
            };
        }
        self.dev
            .set_gain_mode(Rx, CHANNEL, on)
            .map_err(|e| refuse(&e))?;
        let now = self.dev.gain_mode(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        if now == on {
            Ok(())
        } else {
            Err(DeviceError::Refused(format!(
                "automatic gain {} not applied",
                if on { "on" } else { "off" }
            )))
        }
    }

    fn set_gain(&mut self, db: f32) -> Result<(), DeviceError> {
        if !db.is_finite() {
            return Err(DeviceError::Refused("gain is not a number".to_string()));
        }
        if !self.has_gain {
            return Err(DeviceError::Unsupported(
                "the device has no gain control".to_string(),
            ));
        }
        self.dev
            .set_gain(Rx, CHANNEL, f64::from(db))
            .map_err(|e| refuse(&e))
    }

    fn set_antenna(&mut self, name: &str) -> Result<(), DeviceError> {
        validate_antenna(name)?;
        self.dev
            .set_antenna(Rx, CHANNEL, name)
            .map_err(|e| refuse(&e))?;
        let now = self.dev.antenna(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        if now == name {
            Ok(())
        } else {
            Err(DeviceError::Refused(format!(
                "antenna {name} not applied: the device uses {now}"
            )))
        }
    }

    /// The values the device reports now.
    fn read_back(&self) -> Result<Settings, DeviceError> {
        let center_hz = self.dev.frequency(Rx, CHANNEL).map_err(|e| refuse(&e))?;
        Ok(Settings {
            center_hz,
            sample_rate: self.rate_in_force()?,
            gain_db: if self.has_gain {
                self.dev.gain(Rx, CHANNEL).ok().map(|g| g as f32)
            } else {
                None
            },
            agc: self.has_gain_mode && self.dev.gain_mode(Rx, CHANNEL).unwrap_or(false),
            antenna: self.dev.antenna(Rx, CHANNEL).ok(),
        })
    }

    /// Whether the device reports the same tuning as `want` (rate, centre, antenna, AGC).
    fn same_as(now: &Settings, want: &Settings) -> bool {
        now.sample_rate == want.sample_rate
            && (now.center_hz - want.center_hz).abs() <= SAME_CENTER_HZ
            && now.antenna == want.antenna
            && now.agc == want.agc
    }

    /// After a command failed: the device must still be where the receiver believes it is (`before`). A setting the
    /// driver changed anyway (a quietly different centre, antenna or AGC) is set back; when that does not work, or the
    /// rate is not the one in force, the stream is closed, so the next read fails and the receiver opens the device
    /// again with the settings it knows.
    fn recover(&mut self, before: Option<&Settings>) {
        let Some(before) = before else {
            self.close_stream();
            return;
        };
        let Ok(now) = self.read_back() else {
            self.close_stream();
            return;
        };
        if Self::same_as(&now, before) {
            return;
        }
        if now.sample_rate == before.sample_rate {
            if (now.center_hz - before.center_hz).abs() > SAME_CENTER_HZ {
                let _ = self.dev.set_frequency(Rx, CHANNEL, before.center_hz, ());
            }
            if now.antenna != before.antenna {
                if let Some(a) = &before.antenna {
                    let _ = self.dev.set_antenna(Rx, CHANNEL, a.as_str());
                }
            }
            if now.agc != before.agc && self.has_gain_mode {
                let _ = self.dev.set_gain_mode(Rx, CHANNEL, before.agc);
            }
            if self.read_back().is_ok_and(|n| Self::same_as(&n, before)) {
                return;
            }
        }
        self.close_stream();
    }

    fn close_stream(&mut self) {
        match self.stream.take() {
            Some(Stream::Cs16(mut s)) => {
                let _ = s.deactivate(None);
            }
            Some(Stream::Cf32(mut s)) => {
                let _ = s.deactivate(None);
            }
            None => {}
        }
    }

    /// Makes the decimator for the rates in force (fresh filters) and the buffer in front of it.
    fn reset_decimation(&mut self) -> Result<(), DeviceError> {
        self.ready.clear();
        self.ready_pos = 0;
        let RatePlan {
            device_rate,
            out_rate,
        } = self.rates;
        self.dec = if device_rate > out_rate && out_rate > 0 {
            Some(
                Decimator::new(device_rate, out_rate)
                    .map_err(|e| DeviceError::Refused(e.to_string()))?,
            )
        } else {
            None
        };
        Ok(())
    }

    fn open_stream(&mut self) -> Result<(), DeviceError> {
        self.reset_decimation()?;
        let too_few = || DeviceError::Other("the stream gave no usable buffer size".to_string());
        match self.plan.format {
            StreamFormat::Cs16 => {
                let mut s = self
                    .dev
                    .rx_stream::<Complex<i16>>(&[CHANNEL])
                    .map_err(|e| refuse(&e))?;
                let mtu = s.mtu().unwrap_or(65_536).clamp(SCRATCH_MIN, SCRATCH_MAX);
                s.activate(None).map_err(|e| refuse(&e))?;
                self.scratch16.resize(mtu, Complex::new(0, 0));
                if self.scratch16.is_empty() {
                    return Err(too_few());
                }
                self.stream = Some(Stream::Cs16(s));
            }
            StreamFormat::Cf32 => {
                let mut s = self
                    .dev
                    .rx_stream::<Complex<f32>>(&[CHANNEL])
                    .map_err(|e| refuse(&e))?;
                let mtu = s.mtu().unwrap_or(65_536).clamp(SCRATCH_MIN, SCRATCH_MAX);
                s.activate(None).map_err(|e| refuse(&e))?;
                self.scratch32.resize(mtu, Complex::new(0.0, 0.0));
                if self.scratch32.is_empty() {
                    return Err(too_few());
                }
                self.stream = Some(Stream::Cf32(s));
            }
        }
        Ok(())
    }

    /// Applies all settings, checking each against the read-back (see the `plan` module for the tolerances).
    fn configure(&mut self, s: &Settings) -> Result<(), DeviceError> {
        if let Some(a) = &s.antenna {
            self.set_antenna(a)?;
        }
        self.set_rate(s.sample_rate)?;
        self.set_center(s.center_hz)?;
        self.set_agc(s.agc)?;
        if !s.agc {
            // a receiver with a profile gets a moderate gain when the person set none (the driver's own default can be anything)
            let gain = s
                .gain_db
                .or_else(|| default_gain_db(self.profile, self.gain_range))
                .filter(|_| self.has_gain || s.gain_db.is_some());
            if let Some(g) = gain {
                self.set_gain(g)?;
            }
        }
        Ok(())
    }
}

impl IqDevice for SoapyDevice {
    fn describe(&self) -> DeviceInfo {
        self.info.clone()
    }

    fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError> {
        self.close_stream();
        self.in_force = None;
        // first, before anything can fail or stream: the bias tee is off at every start (D11)
        self.disable_bias()?;
        self.configure(settings)?;
        // and still off once the antenna and the rest are set
        self.keep_bias_off()?;
        self.open_stream()?;
        self.started = true;
        let now = self.read_back()?;
        self.in_force = Some(now.clone());
        Ok(now)
    }

    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        if self.dec.is_none() {
            return self.read_device(out);
        }
        self.read_decimated(out)
    }

    fn apply(&mut self, command: &Command) -> Result<Settings, DeviceError> {
        self.apply_command(command)
    }

    fn stop(&mut self) {
        self.close_stream();
        self.started = false;
        self.in_force = None;
    }
}

impl SoapyDevice {
    /// Reads from the device as it is (no decimation).
    fn read_device(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let timeout = READ_TIMEOUT_US;
        let n = match self.stream.as_mut() {
            Some(Stream::Cs16(s)) => {
                let want = out.len().min(self.scratch16.len());
                let got = s
                    .read(&mut [&mut self.scratch16[..want]], timeout)
                    .map_err(|e| map_read_error(e.code, &e.message))?;
                let scale = self.plan.scale;
                for (o, c) in out.iter_mut().zip(&self.scratch16[..got.min(want)]) {
                    *o = (f32::from(c.re) * scale, f32::from(c.im) * scale);
                }
                got.min(want)
            }
            Some(Stream::Cf32(s)) => {
                let want = out.len().min(self.scratch32.len());
                let got = s
                    .read(&mut [&mut self.scratch32[..want]], timeout)
                    .map_err(|e| map_read_error(e.code, &e.message))?;
                let scale = self.plan.scale;
                for (o, c) in out.iter_mut().zip(&self.scratch32[..got.min(want)]) {
                    let (i, q) = (c.re * scale, c.im * scale);
                    *o = (
                        if i.is_finite() { i } else { 0.0 },
                        if q.is_finite() { q } else { 0.0 },
                    );
                }
                got.min(want)
            }
            None => {
                return Err(DeviceError::Other("the stream is not open".to_string()));
            }
        };
        if n == 0 {
            Err(DeviceError::Timeout)
        } else {
            Ok(n)
        }
    }

    /// Applies one command (see [`IqDevice::apply`]).
    fn apply_command(&mut self, command: &Command) -> Result<Settings, DeviceError> {
        if !self.started {
            return Err(DeviceError::Other("the stream is not open".to_string()));
        }
        let before = self.in_force.clone();
        let done = match command {
            Command::Retune(hz) => self.set_center(*hz),
            Command::Gain(db) => self.set_gain(*db),
            Command::Agc(on) => self.set_agc(*on),
            Command::Antenna(name) => self.set_antenna(name),
            Command::Rate(rate) => {
                // a full cycle: the stream is closed while the rate changes, then opened again
                self.close_stream();
                let changed = self.set_rate(*rate);
                if changed.is_err() {
                    // a refused rate may still have been applied (a driver that quietly picks another one): back to
                    // the rate in force before the stream opens again; `recover` checks it
                    let before_rate = match (&before, self.rates.device_rate) {
                        (_, d) if d > 0 => Some(d),
                        (Some(b), _) => Some(b.sample_rate),
                        _ => None,
                    };
                    if let Some(d) = before_rate {
                        let _ = self.dev.set_sample_rate(Rx, CHANNEL, f64::from(d));
                    }
                }
                self.open_stream().and(changed)
            }
        };
        if let Err(e) = done {
            self.recover(before.as_ref());
            return Err(e);
        }
        if let Err(e) = self.keep_bias_off() {
            self.close_stream();
            return Err(e);
        }
        let now = self.read_back()?;
        self.in_force = Some(now.clone());
        Ok(now)
    }

    /// Reads from the device and decimates. Returns at least one frame on `Ok`; frames left over from a block are kept for the
    /// next call. A gap in the stream restarts the filters (the frames before it must not leak into the ones after it).
    fn read_decimated(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let ratio = self.rates.ratio() as usize;
        for _ in 0..MAX_DECIMATION_READS {
            if self.ready_pos < self.ready.len() {
                let n = out.len().min(self.ready.len() - self.ready_pos);
                out[..n].copy_from_slice(&self.ready[self.ready_pos..self.ready_pos + n]);
                self.ready_pos += n;
                return Ok(n);
            }
            self.ready.clear();
            self.ready_pos = 0;
            let want = out
                .len()
                .saturating_mul(ratio)
                .clamp(SCRATCH_MIN, SCRATCH_MAX);
            let mut raw = std::mem::take(&mut self.raw);
            raw.resize(want, (0.0, 0.0));
            let got = self.read_device(&mut raw);
            if let Ok(n) = got {
                if let Some(dec) = self.dec.as_mut() {
                    dec.process(&raw[..n.min(raw.len())], &mut self.ready);
                }
            }
            self.raw = raw;
            if let Err(e) = got {
                if matches!(e, DeviceError::Overflow { .. }) {
                    self.reset_decimation()?;
                }
                return Err(e);
            }
        }
        Err(DeviceError::Timeout)
    }
}

impl Drop for SoapyDevice {
    fn drop(&mut self) {
        self.close_stream();
    }
}
