#![cfg(feature = "soapy")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The adapter against a small SoapySDR module of our own (`fake-module/FakeSdr.cpp`): a receiver that streams a known
//! ramp, offers `CS16` and `CF32`, has a bias tee that is ON by default, quirks in the read-back of the rate and the
//! centre, and faults on demand. The module is compiled with `g++` against `libsoapysdr-dev` when the test runs. Without
//! `g++`, without the SoapySDR headers, or on Windows (SoapySDR loads `.dll` modules there) the tests print `SKIP` and
//! pass (the line in the output is the sign that they did not run); when `g++` and the headers are there, a module that
//! does not compile is a failure, not a skip.

use cw_sdr::proto::SampleFormat;
use cw_sdr::{Command, DeviceError, Frame, Host, IqDevice, Settings};
use cw_sdr_soapy::plan::StreamFormat;
use cw_sdr_soapy::{self_check, SelfCheckOptions, SoapyDevice, SoapyHost};
use soapysdr::{Args, Device};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, MutexGuard, OnceLock};

static BUILT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

const SDR: &str = "driver=fakesdr,serial=FAKE0001";
const WIDE: &str = "driver=fakewide";
const RTL: &str = "driver=fakertl";
const RTL_V3: &str = "driver=fakertl3";
const RTL_V4: &str = "driver=fakertl4";

/// Builds the module: `Err(reason)` when it cannot be built here (a skip), a panic when it should build and does not.
fn build_module() -> Result<PathBuf, String> {
    if cfg!(windows) {
        return Err("SoapySDR modules are .dll files on Windows".to_string());
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fake-soapy-module");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // are g++ and the SoapySDR headers there? (only the preprocessor)
    let probe = std::process::Command::new("g++")
        .args(["-std=c++14", "-E", "-x", "c++", "-", "-o"])
        .arg(dir.join("probe.ii"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            if let Some(mut input) = child.stdin.take() {
                input.write_all(b"#include <SoapySDR/Device.hpp>\n")?;
            }
            child.wait()
        });
    match probe {
        Err(e) => return Err(format!("g++ cannot be started ({e})")),
        Ok(st) if !st.success() => {
            return Err("the SoapySDR headers (libsoapysdr-dev) are missing".to_string())
        }
        Ok(_) => {}
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-module/FakeSdr.cpp");
    let status = std::process::Command::new("g++")
        .args(["-std=c++14", "-shared", "-fPIC", "-o"])
        .arg(dir.join("libFakeSdr.so"))
        .arg(&src)
        .arg("-lSoapySDR")
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("g++ cannot be started ({e})"))?;
    assert!(
        status.success(),
        "g++ and the SoapySDR headers are there, but the fake module does not build"
    );
    Ok(dir)
}

/// Builds the module once, points SoapySDR at it and serialises the tests (the module has state shared by its devices).
fn guard() -> Option<MutexGuard<'static, ()>> {
    let g = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = BUILT.get_or_init(|| {
        let dir = build_module()?;
        std::env::set_var("SOAPY_SDR_PLUGIN_PATH", &dir);
        Ok(dir)
    });
    if let Err(why) = dir {
        eprintln!("SKIP: the fake SoapySDR module was not built: {why}");
        return None;
    }
    // a test that failed half way must not leave its quirks to the next one
    set_module("fault", "");
    set_module("bias_mode", "");
    Some(g)
}

fn settings(rate: u32, center: f64) -> Settings {
    Settings {
        center_hz: center,
        sample_rate: rate,
        gain_db: None,
        agc: false,
        antenna: None,
    }
}

fn read_exact(dev: &mut SoapyDevice, want: usize) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 1500];
    while out.len() < want {
        let n = dev.read(&mut buf[..(want - out.len()).min(1500)]).unwrap();
        out.extend_from_slice(&buf[..n]);
    }
    out
}

/// The state of the bias tee as a second instance of the module sees it.
fn bias_of_module() -> String {
    Device::new(Args::from("driver=fakesdr"))
        .unwrap()
        .read_setting("biasT_ctrl")
        .unwrap()
}

fn set_module(key: &str, value: &str) {
    Device::new(Args::from("driver=fakesdr"))
        .unwrap()
        .write_setting(key, value)
        .unwrap();
}

#[test]
fn the_listing_finds_the_fake_receivers_with_checked_labels() {
    let Some(_g) = guard() else { return };
    let mut host = SoapyHost;
    let list = host.list();
    let labels: Vec<&str> = list.iter().map(|e| e.label.as_str()).collect();
    assert!(labels.contains(&SDR), "{labels:?}");
    assert!(labels.contains(&WIDE), "{labels:?}");
    let named = list.iter().find(|e| e.label == SDR).unwrap();
    assert_eq!(named.name, "Fake SDR for tests");
    // every label of the list opens
    for l in &labels {
        assert!(cw_sdr_soapy::plan::validate_label(l).is_ok());
    }
}

#[test]
fn start_applies_reads_back_and_switches_the_bias_tee_off() {
    let Some(_g) = guard() else { return };
    set_module("biasT_ctrl", "true");
    assert_eq!(bias_of_module(), "true", "the default of the driver is ON");
    let mut dev = SoapyDevice::open(SDR).unwrap();
    assert_eq!(dev.plan().format, StreamFormat::Cs16);
    assert!((f64::from(dev.plan().scale) - 1.0 / 32767.0).abs() < 1e-12);
    assert_eq!(dev.plan().adc_bits, Some(16));
    let info = dev.describe();
    assert_eq!(info.sample_rates, vec![250_000, 1_000_000, 2_000_000]);
    assert_eq!(info.center_range_hz, (100e3, 2e9));
    assert!(info.name.starts_with("fakesdr"));
    let wanted = Settings {
        gain_db: Some(12.4),
        antenna: Some("AUX".to_string()),
        ..settings(1_000_000, 7_010_000.0)
    };
    let now = dev.start(&wanted).unwrap();
    assert_eq!(now.sample_rate, 1_000_000);
    assert!((now.center_hz - 7_010_000.0).abs() < 1e-6);
    assert_eq!(
        now.gain_db,
        Some(12.0),
        "the value the device uses, not the one asked for"
    );
    assert_eq!(now.antenna.as_deref(), Some("AUX"));
    assert!(!now.agc);
    assert_eq!(dev.bias_key(), Some("biasT_ctrl"));
    assert_eq!(
        bias_of_module(),
        "false",
        "switched off at the start, whatever the default"
    );
    dev.stop();
    dev.stop();
}

#[test]
fn the_bias_tee_is_switched_off_at_every_start() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    for _ in 0..2 {
        set_module("biasT_ctrl", "true");
        dev.start(&settings(1_000_000, 7e6)).unwrap();
        assert_eq!(bias_of_module(), "false");
        dev.stop();
    }
}

#[test]
fn samples_are_scaled_to_full_scale_one_and_continuous_across_reads() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    dev.start(&settings(2_000_000, 7e6)).unwrap();
    let frames = read_exact(&mut dev, 3000);
    for (j, &(i, q)) in frames.iter().enumerate() {
        let want = ((j % 1000) * 10) as f32 / 32767.0;
        assert!(
            (i - want).abs() < 1e-6 && (q + want).abs() < 1e-6,
            "frame {j}: {i} {q} want {want}"
        );
    }
    dev.stop();
}

#[test]
fn a_rate_or_centre_the_device_does_not_apply_is_refused() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    // the device quietly uses 2 MS/s for 1.5 MS/s: the read-back catches it
    let e = dev.start(&settings(1_500_000, 7e6)).err().unwrap();
    assert!(
        matches!(&e, DeviceError::Refused(m) if m.contains("not applied")),
        "{e:?}"
    );
    // 14 MHz is tuned 5 kHz off
    let e = dev.start(&settings(1_000_000, 14e6)).err().unwrap();
    assert!(
        matches!(&e, DeviceError::Refused(m) if m.contains("centre")),
        "{e:?}"
    );
    // out of the ranges the device reports
    assert!(matches!(
        dev.start(&settings(1_000_000, 3e9)).err().unwrap(),
        DeviceError::Refused(_)
    ));
    assert!(matches!(
        dev.start(&settings(100_000, 7e6)).err().unwrap(),
        DeviceError::Refused(_)
    ));
    assert!(matches!(
        dev.start(&settings(0, 7e6)).err().unwrap(),
        DeviceError::Refused(_)
    ));
    // an antenna that does not exist
    let s = Settings {
        antenna: Some("NOPE".to_string()),
        ..settings(1_000_000, 7e6)
    };
    assert!(matches!(
        dev.start(&s).err().unwrap(),
        DeviceError::Refused(_)
    ));
    let s = Settings {
        antenna: Some("a\0b".to_string()),
        ..settings(1_000_000, 7e6)
    };
    assert!(matches!(
        dev.start(&s).err().unwrap(),
        DeviceError::Refused(_)
    ));
    // and it still works after all that
    assert!(dev.start(&settings(1_000_000, 7e6)).is_ok());
}

#[test]
fn commands_are_applied_and_checked_while_receiving() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    assert!(dev.apply(&Command::Gain(5.0)).is_err(), "no stream yet");
    dev.start(&settings(1_000_000, 7e6)).unwrap();
    let now = dev.apply(&Command::Retune(9_000_000.0)).unwrap();
    assert!((now.center_hz - 9e6).abs() < 1e-6);
    assert!(dev.apply(&Command::Retune(14e6)).is_err());
    assert!(dev.apply(&Command::Retune(f64::NAN)).is_err());
    assert_eq!(dev.apply(&Command::Gain(33.2)).unwrap().gain_db, Some(33.0));
    assert!(dev.apply(&Command::Gain(f32::NAN)).is_err());
    assert!(dev.apply(&Command::Agc(true)).unwrap().agc);
    assert!(!dev.apply(&Command::Agc(false)).unwrap().agc);
    assert_eq!(
        dev.apply(&Command::Antenna("AUX".into()))
            .unwrap()
            .antenna
            .as_deref(),
        Some("AUX")
    );
    assert!(dev.apply(&Command::Antenna("NOPE".into())).is_err());
    // a full cycle for the rate: the stream goes on afterwards, the ramp starts again
    let now = dev.apply(&Command::Rate(2_000_000)).unwrap();
    assert_eq!(now.sample_rate, 2_000_000);
    let frames = read_exact(&mut dev, 1000);
    assert!((frames[1].0 - 10.0 / 32767.0).abs() < 1e-6);
    // a refused rate leaves a working stream
    assert!(dev.apply(&Command::Rate(1_500_000)).is_err());
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_ok());
    dev.stop();
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_err(), "closed");
}

#[test]
fn faults_of_the_stream_are_mapped() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    dev.start(&settings(1_000_000, 7e6)).unwrap();
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 512];
    set_module("fault", "overflow");
    assert_eq!(
        dev.read(&mut buf).err(),
        Some(DeviceError::Overflow { lost: None })
    );
    set_module("fault", "timeout");
    assert_eq!(dev.read(&mut buf).err(), Some(DeviceError::Timeout));
    set_module("fault", "error");
    assert!(matches!(
        dev.read(&mut buf).err(),
        Some(DeviceError::Other(_))
    ));
    assert!(
        dev.read(&mut buf).is_ok(),
        "the stream goes on after an overflow and a time-out"
    );
    dev.stop();
}

#[test]
fn a_wide_adc_reads_cf32_and_a_device_without_a_bias_key_is_left_alone() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(WIDE).unwrap();
    assert_eq!(dev.plan().format, StreamFormat::Cf32);
    assert!((dev.plan().scale - 1.0).abs() < 1e-9);
    assert_eq!(dev.plan().adc_bits, Some(32));
    let e = dev.start(&settings(1_000_000, 7e6));
    // fakewide shares the rate and frequency code of the fake module: it starts like the other one
    assert!(e.is_ok(), "{e:?}");
    assert_eq!(dev.bias_key(), None);
    let frames = read_exact(&mut dev, 2000);
    for (j, &(i, q)) in frames.iter().enumerate() {
        let want = (j % 1000) as f32 / 1000.0;
        assert!(
            (i - want).abs() < 1e-6 && (q + want).abs() < 1e-6,
            "frame {j}"
        );
    }
    dev.stop();
}

#[test]
fn self_check_passes_on_the_fake_receiver_and_reports_the_bias_tee() {
    let Some(_g) = guard() else { return };
    set_module("biasT_ctrl", "true");
    let mut out: Vec<u8> = Vec::new();
    let opts = SelfCheckOptions {
        device: Some(SDR.to_string()),
        seconds: 0.5,
        ..SelfCheckOptions::default()
    };
    assert!(
        self_check(&opts, &mut out),
        "{}",
        String::from_utf8_lossy(&out)
    );
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("format: CS16"), "{text}");
    assert!(
        text.contains("bias tee: switched off through `biasT_ctrl`"),
        "{text}"
    );
    assert!(text.contains("self-check: OK"), "{text}");
    assert_eq!(bias_of_module(), "false");
    // without --device the first listed device is used
    let mut out: Vec<u8> = Vec::new();
    let opts = SelfCheckOptions {
        seconds: 0.3,
        ..SelfCheckOptions::default()
    };
    let ok = self_check(&opts, &mut out);
    assert!(ok, "{}", String::from_utf8_lossy(&out));
}

#[test]
fn the_whole_path_through_the_helper_process_and_the_protocol() {
    let Some(_g) = guard() else { return };
    // the helper is a child process: it loads the module from the same path (the environment is inherited)
    let mut remote = cw_sdr::spec::spawn_program(
        Path::new(env!("CARGO_BIN_EXE_cw-sdr-soapy")),
        &[],
        Stdio::null(),
    )
    .unwrap();
    let list = remote.list().unwrap();
    assert!(list.iter().any(|e| e.label == SDR), "{list:?}");
    let mut dev = remote.into_device(SDR, SampleFormat::Cs16);
    let now = dev.start(&settings(1_000_000, 7_010_000.0)).unwrap();
    assert_eq!(now.sample_rate, 1_000_000);
    let mut got = 0usize;
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 4096];
    let t0 = std::time::Instant::now();
    while got < 20_000 && t0.elapsed() < std::time::Duration::from_secs(5) {
        match dev.read(&mut buf) {
            Ok(n) => {
                for &(i, q) in &buf[..n] {
                    assert!((i + q).abs() < 1e-3, "ramp: Q = -I ({i}, {q})");
                    assert!((0.0..0.31).contains(&i));
                }
                got += n;
            }
            Err(DeviceError::Timeout) => {}
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!(got >= 20_000, "only {got} frames came through the protocol");
    // (the bias tee of the helper process is the state of that process: it is checked in-process above)
    dev.stop();
}

#[test]
fn a_refused_command_leaves_the_device_where_the_receiver_believes_it_is() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    dev.start(&settings(1_000_000, 9e6)).unwrap();
    // the driver quietly takes 2 MS/s for 1.5 MS/s: refused, and the rate is back at 1 MS/s with the stream running
    assert!(dev.apply(&Command::Rate(1_500_000)).is_err());
    let now = dev.apply(&Command::Agc(false)).unwrap();
    assert_eq!(now.sample_rate, 1_000_000, "the rate in force before");
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_ok());
    // 14 MHz is tuned 5 kHz off: refused, and the device is tuned back to 9 MHz
    assert!(dev.apply(&Command::Retune(14e6)).is_err());
    let now = dev.apply(&Command::Agc(false)).unwrap();
    assert!((now.center_hz - 9e6).abs() < 1e-6, "{}", now.center_hz);
    // an antenna switch that fails half way: back on the antenna before
    assert!(dev.apply(&Command::Antenna("SWAP".into())).is_err());
    let now = dev.apply(&Command::Agc(false)).unwrap();
    assert_eq!(now.antenna.as_deref(), Some("RX"));
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_ok());
    dev.stop();
}

#[test]
fn a_bias_tee_that_does_not_switch_off_or_cannot_be_read_back_stops_the_start() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(SDR).unwrap();
    set_module("biasT_ctrl", "true");
    set_module("bias_mode", "stuck");
    let e = dev.start(&settings(1_000_000, 7e6)).err();
    assert!(
        matches!(&e, Some(DeviceError::Refused(m)) if m.contains("biasT_ctrl")),
        "{e:?}"
    );
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_err(), "nothing streams");
    // a read-back that fails is not "off"
    set_module("bias_mode", "noreadback");
    let e = dev.start(&settings(1_000_000, 7e6)).err();
    assert!(
        matches!(&e, Some(DeviceError::Refused(m)) if m.contains("read back")),
        "{e:?}"
    );
    assert!(dev.read(&mut [(0.0, 0.0); 64]).is_err(), "nothing streams");
    set_module("bias_mode", "");
    assert_eq!(bias_of_module(), "false");
}

#[test]
fn a_bias_tee_switched_on_by_an_antenna_change_is_switched_off_again() {
    let Some(_g) = guard() else { return };
    set_module("biasT_ctrl", "true");
    set_module("bias_mode", "antenna_on");
    let mut dev = SoapyDevice::open(SDR).unwrap();
    let wanted = Settings {
        antenna: Some("AUX".to_string()),
        ..settings(1_000_000, 7e6)
    };
    dev.start(&wanted).unwrap();
    assert_eq!(bias_of_module(), "false", "after the start");
    dev.apply(&Command::Antenna("RX".into())).unwrap();
    assert_eq!(bias_of_module(), "false", "after a change of antenna");
    dev.stop();
    set_module("bias_mode", "");
}

/// The phase step per frame of a stream that holds one complex tone (radians), from the mean of `z[n+1] * conj(z[n])`.
fn tone_step(frames: &[Frame]) -> f64 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for w in frames.windows(2) {
        let (a, b) = (w[0], w[1]);
        re += f64::from(b.0 * a.0 + b.1 * a.1);
        im += f64::from(b.1 * a.0 - b.0 * a.1);
    }
    im.atan2(re)
}

#[test]
fn an_rtl_sdr_runs_at_2_4_ms_and_the_helper_hands_on_the_working_rate() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(RTL).unwrap();
    assert_eq!(dev.profile().map(|p| p.id), Some("rtlsdr"));
    // 8-bit native, read as CS16 with the scale of the converted format
    assert_eq!(dev.plan().format, StreamFormat::Cs16);
    assert_eq!(dev.plan().adc_bits, Some(8));
    assert!((f64::from(dev.plan().scale) - 1.0 / 32768.0).abs() < 1e-12);
    // a continuous range: no list of rates; the tuner range is the one of the module
    let info = dev.describe();
    assert!(info.sample_rates.is_empty());
    assert_eq!(info.center_range_hz, (24e6, 1766e6));
    let now = dev.start(&settings(96_000, 145_050_000.0)).unwrap();
    assert_eq!(now.sample_rate, 96_000, "the rate of the delivered stream");
    assert_eq!(
        (dev.rates().device_rate, dev.rates().ratio()),
        (2_400_000, 25)
    );
    // the default gain of the profile: 40 % of the range 0..50 dB
    assert_eq!(now.gain_db, Some(20.0));
    // the tone 10 kHz above the centre arrives as 10 kHz at 96 kS/s (and is not folded or distorted)
    let frames = read_exact(&mut dev, 4000);
    let step = tone_step(&frames[400..]);
    let hz = step / std::f64::consts::TAU * 96_000.0;
    assert!((hz - 10_000.0).abs() < 20.0, "tone at {hz} Hz");
    let level = frames[400..]
        .iter()
        .map(|&(i, q)| f64::from(i * i + q * q).sqrt())
        .sum::<f64>()
        / (frames.len() - 400) as f64;
    assert!((level - 0.3).abs() < 0.02, "level {level}");
    // a gain the person set is used instead of the default
    let s = Settings {
        gain_db: Some(7.0),
        ..settings(96_000, 145_050_000.0)
    };
    assert_eq!(dev.start(&s).unwrap().gain_db, Some(7.0));
    // a rate the device takes itself is not decimated
    let now = dev.start(&settings(2_400_000, 145_050_000.0)).unwrap();
    assert_eq!((now.sample_rate, dev.rates().ratio()), (2_400_000, 1));
    // the rate changes while receiving: 192 kS/s becomes 200 kS/s from the same 2.4 MS/s
    let now = dev.apply(&Command::Rate(192_000)).unwrap();
    assert_eq!(now.sample_rate, 200_000);
    let frames = read_exact(&mut dev, 3000);
    let hz = tone_step(&frames[400..]) / std::f64::consts::TAU * 200_000.0;
    assert!((hz - 10_000.0).abs() < 20.0, "tone at {hz} Hz");
    // a gap restarts the decimator and the stream goes on
    set_module("fault", "overflow");
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 512];
    assert_eq!(
        dev.read(&mut buf).err(),
        Some(DeviceError::Overflow { lost: None })
    );
    assert!(dev.read(&mut buf).is_ok());
    dev.stop();
}

#[test]
fn an_rtl_sdr_on_hf_is_refused_with_the_reason() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(RTL).unwrap();
    let e = dev.start(&settings(96_000, 7_030_000.0)).err().unwrap();
    assert!(
        matches!(&e, DeviceError::Refused(m) if m.contains("out of range") && m.contains("24 MHz")),
        "{e:?}"
    );
    // the same device still starts where the tuner receives
    assert!(dev.start(&settings(96_000, 145_050_000.0)).is_ok());
    dev.stop();
}

/// A setting of a fake Blog model (the module keeps it for all instances).
fn blog_setting(driver: &str, key: &str) -> String {
    Device::new(Args::from(driver))
        .unwrap()
        .read_setting(key)
        .unwrap()
}

/// The frequency of the strongest tone in `frames` at `rate`, from the mean phase step (a single tone).
fn tone_hz(frames: &[Frame], rate: f64) -> f64 {
    tone_step(&frames[400..]) / std::f64::consts::TAU * rate
}

#[test]
fn an_rtl_sdr_blog_v3_receives_hf_by_direct_sampling_and_gives_it_back_for_vhf() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(RTL_V3).unwrap();
    assert_eq!(dev.profile().map(|p| p.id), Some("rtlsdr-v3"));
    // the helper widens the range the driver reports (24 MHz up) down to the direct-sampling range
    assert_eq!(dev.describe().center_range_hz, (0.5e6, 1766e6));
    // 7.030 MHz: the driver would refuse it, direct sampling (the Q branch) is switched on first; the tone of 7.035 MHz is 5 kHz up
    assert!(dev.start(&settings(96_000, 7_030_000.0)).is_ok());
    assert_eq!(blog_setting(RTL_V3, "direct_samp"), "2");
    let frames = read_exact(&mut dev, 4000);
    let hz = tone_hz(&frames, 96_000.0);
    assert!((hz - 5_000.0).abs() < 20.0, "tone at {hz} Hz");
    // a retune inside HF does not write the setting again
    let writes = blog_setting(RTL_V3, "direct_samp_writes");
    assert!(dev.apply(&Command::Retune(7_033_000.0)).is_ok());
    assert_eq!(blog_setting(RTL_V3, "direct_samp_writes"), writes);
    let frames = read_exact(&mut dev, 4000);
    let hz = tone_hz(&frames, 96_000.0);
    assert!(
        (hz - 2_000.0).abs() < 20.0,
        "tone at {hz} Hz after a retune"
    );
    // VHF: direct sampling is off again and the tuner works (the tone of the module: 10 kHz up)
    assert!(dev.apply(&Command::Retune(145_050_000.0)).is_ok());
    assert_eq!(blog_setting(RTL_V3, "direct_samp"), "0");
    let frames = read_exact(&mut dev, 4000);
    let hz = tone_hz(&frames, 96_000.0);
    assert!((hz - 10_000.0).abs() < 20.0, "tone at {hz} Hz on VHF");
    // and back to HF
    assert!(dev.apply(&Command::Retune(3_560_000.0)).is_ok());
    assert_eq!(blog_setting(RTL_V3, "direct_samp"), "2");
    // below the direct-sampling range the refusal names it
    let e = dev.apply(&Command::Retune(100_000.0)).err().unwrap();
    assert!(
        matches!(&e, DeviceError::Refused(m) if m.contains("out of range") && m.contains("direct sampling")),
        "{e:?}"
    );
    dev.stop();
}

#[test]
fn an_rtl_sdr_blog_v4_tunes_hf_without_a_setting() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(RTL_V4).unwrap();
    assert_eq!(dev.profile().map(|p| p.id), Some("rtlsdr-v4"));
    assert_eq!(dev.describe().center_range_hz, (0.0, 1766e6));
    // the fake V4 has no direct_samp setting: a write would fail the start, so the helper sets nothing
    assert!(dev.start(&settings(96_000, 7_030_000.0)).is_ok());
    let frames = read_exact(&mut dev, 4000);
    let hz = tone_hz(&frames, 96_000.0);
    assert!((hz - 5_000.0).abs() < 20.0, "tone at {hz} Hz");
    assert!(dev.apply(&Command::Retune(145_050_000.0)).is_ok());
    let frames = read_exact(&mut dev, 4000);
    let hz = tone_hz(&frames, 96_000.0);
    assert!((hz - 10_000.0).abs() < 20.0, "tone at {hz} Hz on VHF");
    dev.stop();
}

#[test]
fn a_generic_rtl_sdr_below_24_mhz_is_still_refused_and_no_setting_is_written() {
    let Some(_g) = guard() else { return };
    let mut dev = SoapyDevice::open(RTL).unwrap();
    // the plain fake RTL-SDR reports a Realtek product, not a Blog one
    assert_eq!(dev.profile().map(|p| p.id), Some("rtlsdr"));
    assert_eq!(dev.describe().center_range_hz, (24e6, 1766e6));
    let e = dev.start(&settings(96_000, 7_030_000.0)).err().unwrap();
    assert!(
        matches!(&e, DeviceError::Refused(m) if m.contains("out of range") && m.contains("24 MHz") && m.contains("Blog")),
        "{e:?}"
    );
}

#[test]
fn self_check_names_the_blog_model() {
    let Some(_g) = guard() else { return };
    let mut out: Vec<u8> = Vec::new();
    let opts = SelfCheckOptions {
        device: Some(RTL_V3.to_string()),
        center_hz: Some(7_030_000.0),
        seconds: 0.5,
        ..SelfCheckOptions::default()
    };
    let ok = self_check(&opts, &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(ok, "{text}");
    assert!(text.contains("profile: RTL-SDR Blog V3"), "{text}");
    assert!(text.contains("direct sampling"), "{text}");
}

#[test]
fn self_check_runs_the_decimation_of_an_rtl_sdr() {
    let Some(_g) = guard() else { return };
    let mut out: Vec<u8> = Vec::new();
    let opts = SelfCheckOptions {
        device: Some(RTL.to_string()),
        center_hz: Some(145_050_000.0),
        seconds: 0.5,
        ..SelfCheckOptions::default()
    };
    let ok = self_check(&opts, &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(ok, "{text}");
    assert!(text.contains("profile: RTL-SDR"), "{text}");
    assert!(
        text.contains("the device runs at 2400000 Hz, the helper decimates by 25 to 96000 Hz"),
        "{text}"
    );
    assert!(text.contains("self-check: OK"), "{text}");
}

#[test]
fn an_rtl_sdr_through_the_helper_process_arrives_at_the_working_rate() {
    let Some(_g) = guard() else { return };
    let mut remote = cw_sdr::spec::spawn_program(
        Path::new(env!("CARGO_BIN_EXE_cw-sdr-soapy")),
        &[],
        Stdio::null(),
    )
    .unwrap();
    assert!(remote.list().unwrap().iter().any(|e| e.label == RTL));
    let mut dev = remote.into_device(RTL, SampleFormat::Cs16);
    let now = dev.start(&settings(96_000, 145_050_000.0)).unwrap();
    assert_eq!(now.sample_rate, 96_000);
    let mut frames: Vec<Frame> = Vec::new();
    let mut buf: Vec<Frame> = vec![(0.0, 0.0); 4096];
    let t0 = std::time::Instant::now();
    while frames.len() < 20_000 && t0.elapsed() < std::time::Duration::from_secs(8) {
        match dev.read(&mut buf) {
            Ok(n) => frames.extend_from_slice(&buf[..n]),
            Err(DeviceError::Timeout) => {}
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!(frames.len() >= 20_000, "only {} frames", frames.len());
    let hz = tone_step(&frames[2000..]) / std::f64::consts::TAU * 96_000.0;
    assert!((hz - 10_000.0).abs() < 20.0, "tone at {hz} Hz");
    dev.stop();
}
