//! `--self-check`: a check of the whole path on this machine, printed as plain lines (feature `soapy`). It lists the
//! devices, opens one, starts it with the settings below, reads for a while and counts what came.

use crate::device::SoapyDevice;
use crate::host::list_devices;
use cw_sdr::{DeviceError, Frame, IqDevice, Settings};
use std::io::Write;
use std::time::{Duration, Instant};

/// What `--self-check` was asked.
#[derive(Clone, Debug, PartialEq)]
pub struct SelfCheckOptions {
    /// The device label (`driver=…`); `None`: the first device of the list.
    pub device: Option<String>,
    /// Sample rate in Hz; `None`: the first offered rate of 1 MHz or more, else 1 MHz (a receiver with a profile: 96 kHz).
    pub rate: Option<u32>,
    /// Centre frequency in Hz; `None`: 7.01 MHz moved into the range of the device.
    pub center_hz: Option<f64>,
    /// How long to read (seconds).
    pub seconds: f64,
}

impl Default for SelfCheckOptions {
    fn default() -> Self {
        SelfCheckOptions {
            device: None,
            rate: None,
            center_hz: None,
            seconds: 1.0,
        }
    }
}

/// The rate to ask for when none was given: the lowest offered rate of at least 1 MHz, else the highest offered one, else
/// 1 MHz (a device that takes any rate).
pub fn default_rate(offered: &[u32]) -> u32 {
    offered
        .iter()
        .copied()
        .find(|&r| r >= 1_000_000)
        .or_else(|| offered.last().copied())
        .unwrap_or(1_000_000)
}

/// The rate `--self-check` asks of a receiver with a profile when none was given: the program's default working rate.
pub const PROFILE_CHECK_RATE: u32 = 96_000;

/// Runs the check, writing one line per step to `out`. Returns `true` only when frames came and nothing failed.
pub fn self_check(opts: &SelfCheckOptions, out: &mut dyn Write) -> bool {
    let mut say = |line: String| {
        let _ = writeln!(out, "{line}");
    };
    let devices = list_devices();
    say(format!("devices found: {}", devices.len()));
    for d in &devices {
        say(format!("  {}  ({})", d.label, d.name));
    }
    let Some(label) = opts
        .device
        .clone()
        .or_else(|| devices.first().map(|d| d.label.clone()))
    else {
        say(
            "FAIL: no device found (does `SoapySDRUtil --find` see it? is the module installed?)"
                .to_string(),
        );
        return false;
    };
    say(format!("opening {label}"));
    let mut dev = match SoapyDevice::open(&label) {
        Ok(d) => d,
        Err(e) => {
            say(format!("FAIL: {e}"));
            return false;
        }
    };
    let info = dev.describe();
    let plan = dev.plan();
    say(format!("device: {}", info.name));
    match dev.profile() {
        Some(p) => say(format!(
            "profile: {} (tuner {:.0} .. {:.0} Hz by its specification; values not verified on hardware)",
            p.name, p.tuner_hz.0, p.tuner_hz.1
        )),
        None => say("profile: none (the device is used as the driver reports it)".to_string()),
    }
    if let Some(d) = dev.profile().and_then(|p| p.direct) {
        say(format!(
            "direct sampling: setting {}={} below {:.0} Hz, {} above it (HF of the Blog V3; unverified, low sensitivity, aliasing: use a band-pass or low-pass filter)",
            d.key, d.on_value, d.below_hz, d.off_value
        ));
    }
    say(format!(
        "format: {} (ADC bits: {}, scale {:e})",
        plan.format.soapy_name(),
        plan.adc_bits
            .map_or("unknown".to_string(), |b| b.to_string()),
        plan.scale
    ));
    say(format!(
        "centre range: {:.0} .. {:.0} Hz; rates: {}",
        info.center_range_hz.0,
        info.center_range_hz.1,
        if info.sample_rates.is_empty() {
            "any".to_string()
        } else {
            info.sample_rates
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        }
    ));
    let wanted = Settings {
        center_hz: opts.center_hz.unwrap_or_else(|| {
            7_010_000.0f64.clamp(info.center_range_hz.0, info.center_range_hz.1)
        }),
        sample_rate: opts.rate.unwrap_or_else(|| {
            if dev.profile().is_some() {
                // a receiver with a profile: the working rate of the program, so that the check runs the decimation too
                PROFILE_CHECK_RATE
            } else {
                default_rate(&info.sample_rates)
            }
        }),
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let now = match dev.start(&wanted) {
        Ok(s) => s,
        Err(e) => {
            say(format!("FAIL: start: {e}"));
            return false;
        }
    };
    let rates = dev.rates();
    if rates.ratio() > 1 {
        say(format!(
            "rates: the device runs at {} Hz, the helper decimates by {} to {} Hz",
            rates.device_rate,
            rates.ratio(),
            rates.out_rate
        ));
    }
    say(format!(
        "in force: centre {:.0} Hz, rate {} Hz, gain {:?} dB, agc {}, antenna {:?}",
        now.center_hz, now.sample_rate, now.gain_db, now.agc, now.antenna
    ));
    say(match dev.bias_key() {
        Some(k) => format!("bias tee: switched off through `{k}` and read back"),
        None => "bias tee: the device has no known bias tee key".to_string(),
    });
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 65_536];
    let (mut frames, mut overflows, mut timeouts) = (0u64, 0u64, 0u64);
    let mut peak = 0.0f32;
    let mut hard: Option<DeviceError> = None;
    let t0 = Instant::now();
    let budget = Duration::from_secs_f64(opts.seconds.clamp(0.1, 60.0));
    while t0.elapsed() < budget {
        match dev.read(&mut buf) {
            Ok(n) => {
                frames += n as u64;
                peak = buf[..n]
                    .iter()
                    .fold(peak, |p, &(i, q)| p.max(i.abs()).max(q.abs()));
            }
            Err(DeviceError::Overflow { .. }) => overflows += 1,
            Err(DeviceError::Timeout) => {
                timeouts += 1;
                if timeouts > 20 {
                    hard = Some(DeviceError::Timeout);
                    break;
                }
            }
            Err(e) => {
                hard = Some(e);
                break;
            }
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    dev.stop();
    let measured = frames as f64 / secs.max(1e-9);
    say(format!(
        "read {frames} frames in {secs:.2} s = {measured:.0} frames/s (rate in force {}), overflows {overflows}, time-outs {timeouts}, peak {peak:.4} (full scale 1.0)",
        now.sample_rate
    ));
    let mut ok = true;
    if let Some(e) = hard {
        say(format!("FAIL: read: {e}"));
        ok = false;
    }
    if frames == 0 {
        say("FAIL: no frames came".to_string());
        ok = false;
    } else if measured < 0.5 * f64::from(now.sample_rate) {
        say("FAIL: fewer than half of the frames of the sample rate came".to_string());
        ok = false;
    }
    say(if ok {
        "self-check: OK"
    } else {
        "self-check: FAILED"
    }
    .to_string());
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_rate_is_the_lowest_one_from_1_mhz() {
        assert_eq!(default_rate(&[250_000, 1_000_000, 2_000_000]), 1_000_000);
        assert_eq!(default_rate(&[250_000, 500_000]), 500_000);
        assert_eq!(default_rate(&[]), 1_000_000);
    }
}
