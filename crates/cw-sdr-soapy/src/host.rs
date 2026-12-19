//! The device list and the opening of devices for the CWIQ/1 server (feature `soapy`).

use crate::device::SoapyDevice;
use crate::plan::{cut_text, validate_label};
use cw_sdr::proto::{DeviceEntry, MAX_DEVICES, MAX_TEXT};
use cw_sdr::{DeviceError, Host, IqDevice};
use soapysdr::Args;

/// Drivers asked for by name in a listing. The measured fact (T44.1): a plain `--find` without a filter did not list an
/// SDRplay device that `driver=sdrplay` found, so the list asks for the common drivers one by one as well. A driver that
/// is not installed answers with an empty list.
pub const KNOWN_DRIVERS: [&str; 11] = [
    "sdrplay",
    "SDDC",
    "rtlsdr",
    "airspy",
    "airspyhf",
    "hackrf",
    "bladerf",
    "lime",
    "plutosdr",
    "rfspace",
    "redpitaya",
];

/// The label of a device found by `enumerate`: `driver=…` plus `serial=…` when the serial is plain text. `None` when the
/// entry has no usable driver key.
pub fn label_of(found: &Args) -> Option<String> {
    let driver = found.get("driver").or_else(|| found.get("type"))?;
    let key = if found.get("driver").is_some() {
        "driver"
    } else {
        "type"
    };
    let with_serial = found
        .get("serial")
        .map(|s| format!("{key}={driver},serial={s}"))
        .and_then(|l| validate_label(&l).ok());
    with_serial.or_else(|| validate_label(&format!("{key}={driver}")).ok())
}

/// All devices SoapySDR finds: the unfiltered list and one list per entry of [`KNOWN_DRIVERS`], without duplicates.
pub fn list_devices() -> Vec<DeviceEntry> {
    let mut out: Vec<DeviceEntry> = Vec::new();
    let mut asked: Vec<String> = vec![String::new()];
    asked.extend(KNOWN_DRIVERS.iter().map(|d| format!("driver={d}")));
    for filter in asked {
        let Ok(found) = soapysdr::enumerate(filter.as_str()) else {
            continue;
        };
        for args in &found {
            let Some(label) = label_of(args) else {
                continue;
            };
            if out.iter().any(|e| e.label == label) {
                continue;
            }
            let name = args
                .get("label")
                .map_or_else(|| label.clone(), str::to_string);
            out.push(DeviceEntry {
                label,
                name: cut_text(&name, MAX_TEXT),
            });
            if out.len() >= MAX_DEVICES {
                return out;
            }
        }
    }
    out
}

/// The SoapySDR host of the helper.
#[derive(Debug, Default)]
pub struct SoapyHost;

impl Host for SoapyHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        list_devices()
    }

    fn open(&mut self, label: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        Ok(Box::new(SoapyDevice::open(label)?))
    }
}
