#![cfg(feature = "soapy")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The adapter against the SoapySDR driver `type=null` (part of SoapySDR itself): it is found and opens, has no receive
//! channel, so the adapter refuses it with a clear message. The read path is covered by `fake_module.rs`.

use cw_sdr::DeviceError;
use cw_sdr_soapy::{map_read_error, self_check, SelfCheckOptions, SoapyDevice, SoapyHost};
use soapysdr::ErrorCode;

#[test]
fn the_null_driver_is_found_by_soapysdr() {
    let found = soapysdr::enumerate("type=null").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].get("type"), Some("null"));
}

#[test]
fn the_null_device_has_no_receive_channel_and_is_refused() {
    let e = SoapyDevice::open("type=null").err().unwrap();
    match e {
        DeviceError::Refused(m) => assert!(m.contains("no receive channel"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_driver_and_a_bad_label_are_errors_not_panics() {
    assert!(matches!(
        SoapyDevice::open("driver=nosuchdriver").err().unwrap(),
        DeviceError::Other(_)
    ));
    for bad in ["", "driver=a;b", "rm=-rf", "driver=x,driver=y", "serial=1"] {
        assert!(
            matches!(
                SoapyDevice::open(bad).err().unwrap(),
                DeviceError::Refused(_)
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn the_host_refuses_through_the_trait() {
    use cw_sdr::Host;
    let mut h = SoapyHost;
    assert!(h.open("type=null").is_err());
    for e in h.list() {
        assert!(cw_sdr_soapy::plan::validate_label(&e.label).is_ok());
    }
}

#[test]
fn self_check_fails_on_the_null_device_and_says_why() {
    let mut out: Vec<u8> = Vec::new();
    let opts = SelfCheckOptions {
        device: Some("type=null".to_string()),
        seconds: 0.2,
        ..SelfCheckOptions::default()
    };
    assert!(!self_check(&opts, &mut out));
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("FAIL") && text.contains("no receive channel"),
        "{text}"
    );
}

#[test]
fn read_errors_are_mapped_by_what_they_mean() {
    assert_eq!(map_read_error(ErrorCode::Timeout, ""), DeviceError::Timeout);
    for c in [
        ErrorCode::Overflow,
        ErrorCode::Corruption,
        ErrorCode::TimeError,
    ] {
        assert_eq!(map_read_error(c, "x"), DeviceError::Overflow { lost: None });
    }
    assert!(matches!(
        map_read_error(ErrorCode::StreamError, "lost"),
        DeviceError::Other(_)
    ));
    assert!(matches!(
        map_read_error(ErrorCode::NotSupported, "n"),
        DeviceError::Unsupported(_)
    ));
    let long = "x".repeat(1000);
    assert!(
        matches!(map_read_error(ErrorCode::Other, &long), DeviceError::Other(m) if m.len() <= 200)
    );
}

#[test]
fn labels_of_found_devices_keep_only_what_is_safe() {
    use cw_sdr_soapy::label_of;
    use soapysdr::Args;
    let l = |s: &str| label_of(&Args::from(s));
    assert_eq!(
        l("driver=sdrplay, serial=1234.AB, label=SDRplay RSP1A").as_deref(),
        Some("driver=sdrplay,serial=1234.AB")
    );
    assert_eq!(
        l("driver=sdrplay, serial=bad serial!").as_deref(),
        Some("driver=sdrplay")
    );
    assert_eq!(l("type=null").as_deref(), Some("type=null"));
    assert_eq!(l("label=nothing"), None);
    assert_eq!(l("driver=a;b"), None);
}
