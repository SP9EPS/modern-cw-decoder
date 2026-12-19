//! `cw-sdr-soapy` (M44, T44.8): the helper program that gives the decoder IQ from a SoapySDR receiver. It speaks CWIQ/1
//! (`cw_sdr::serve`) on its standard input and output; the programs start it themselves and never run it by hand.
//!
//! * **Without the cargo feature `soapy`** (the default) the crate is a stub: the helper answers the protocol with an empty
//!   device list and refuses `open`, `--self-check` fails with an explanation. The workspace builds where SoapySDR is absent
//!   (Windows without the SoapySDR files, `wasm`, CI-like machines).
//! * **With `soapy`** [`SoapyDevice`] is an [`cw_sdr::IqDevice`] over the `soapysdr` crate (SoapySDR 0.8): first receive
//!   channel only, `CS16` for an ADC of 16 bits or less and `CF32` otherwise, full scale from the native format, every
//!   setting read back after it was applied, bias tee switched off at every start (decision D11).
//! * **Profiles (T44.27)** for RTL-SDR, Airspy R2 / Mini and Airspy HF+ ([`plan::PROFILES`]): a receiver that cannot run as slowly
//!   as the working rates of the program (96, 192, 384 kS/s) is set to a rate of its own (2.4 MS/s for an RTL-SDR) and the helper
//!   decimates the stream by a whole factor before it goes over the pipe; the tuner range, a moderate default gain and the
//!   hints for the messages come from the profile. Receivers without a profile are used as the driver reports them.
//!
//! No `unsafe` in this crate and no transmit stream (a test reads the sources and checks it). Receive only.

#![cfg_attr(not(feature = "soapy"), allow(dead_code))]

pub mod plan;

#[cfg(feature = "soapy")]
mod device;
#[cfg(feature = "soapy")]
mod host;
#[cfg(feature = "soapy")]
mod selfcheck;

#[cfg(feature = "soapy")]
pub use device::{map_read_error, SoapyDevice};
#[cfg(feature = "soapy")]
pub use host::{label_of, list_devices, SoapyHost, KNOWN_DRIVERS};
#[cfg(feature = "soapy")]
pub use selfcheck::{default_rate, self_check, SelfCheckOptions, PROFILE_CHECK_RATE};

use cw_sdr::proto::DeviceEntry;
use cw_sdr::{DeviceError, Host, IqDevice};

/// The name the helper gives in its CWIQ/1 hello.
pub const HELPER_NAME: &str = "cw-sdr-soapy";

/// Whether this build can talk to SoapySDR (the cargo feature `soapy`).
pub const fn soapy_enabled() -> bool {
    cfg!(feature = "soapy")
}

/// The host of a build without SoapySDR: no devices, and `open` explains why.
#[derive(Debug, Default)]
pub struct StubHost;

impl Host for StubHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        Vec::new()
    }

    fn open(&mut self, _label: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        Err(DeviceError::Unsupported(
            "this build of cw-sdr-soapy has no SoapySDR support (built without the `soapy` feature)".to_string(),
        ))
    }
}

/// The host the helper uses in this build: [`SoapyHost`] with the feature `soapy`, otherwise [`StubHost`].
#[cfg(feature = "soapy")]
pub type DefaultHost = SoapyHost;
/// The host the helper uses in this build: [`SoapyHost`] with the feature `soapy`, otherwise [`StubHost`].
#[cfg(not(feature = "soapy"))]
pub type DefaultHost = StubHost;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_host_has_no_devices_and_explains() {
        let mut h = StubHost;
        assert!(h.list().is_empty());
        let e = h.open("driver=x").err().map(|e| e.to_string());
        assert!(e.is_some_and(|t| t.contains("soapy")));
    }

    #[test]
    fn the_feature_flag_is_reported() {
        assert_eq!(soapy_enabled(), cfg!(feature = "soapy"));
        assert_eq!(HELPER_NAME, "cw-sdr-soapy");
    }
}
