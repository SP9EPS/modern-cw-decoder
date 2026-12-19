//! Device specs: the text that names a source of IQ frames, shared by `cw-cli sdr` and the program (T44.7, T44.10).
//! `sim[:noise=0.01,seed=1,tone=600/0.5+1400/0.3/200/200]` (tones at `center + offset` Hz, amplitude, optionally on/off in ms),
//! `file:PATH` (a recording) and `helper:PROGRAM [ARGS]` (a program speaking CWIQ/1, such as `cw-sdr-sim` or `cw-sdr-soapy`).

use crate::proto::SampleFormat;
use crate::{
    DeviceError, DeviceFactory, FileDevice, IqDevice, Remote, Settings, SimDevice, SimFaults,
    SimScene, SimTone,
};
use cw_iq::iqfile::IqReader;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command as Proc, Stdio};

/// Why a spec could not be opened.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct SpecError(pub String);

fn err<T>(s: impl Into<String>) -> Result<T, SpecError> {
    Err(SpecError(s.into()))
}

/// A device ready to be opened, and what it needs around it.
pub struct Source {
    /// Makes the device (once: a lost device is not opened again for `sim` and `file`).
    pub factory: DeviceFactory,
    /// The settings to start with (a file brings its own rate and centre).
    pub settings: Settings,
    /// A source that has no real-time clock to lose frames from: the receiver may wait for room in its ring.
    pub lossless: bool,
}

/// Parses the part of a `sim` spec after the colon.
pub fn parse_sim(rest: &str, center: f64, rate: u32) -> Result<SimScene, SpecError> {
    let (mut seed, mut noise, mut tones) = (1u64, 0.01f32, Vec::new());
    for kv in rest.split(',').filter(|s| !s.is_empty()) {
        let Some((k, v)) = kv.split_once('=') else {
            return err(format!("sim: `{kv}` is not key=value"));
        };
        match k {
            "seed" => seed = v.parse().map_err(|_| SpecError("sim: seed".into()))?,
            "noise" => noise = v.parse().map_err(|_| SpecError("sim: noise".into()))?,
            "tone" => {
                for t in v.split('+') {
                    let p: Vec<&str> = t.split('/').collect();
                    if p.len() != 2 && p.len() != 4 {
                        return err(format!(
                            "sim: tone `{t}` is OFFSET/AMP or OFFSET/AMP/ON_MS/OFF_MS"
                        ));
                    }
                    let num = |s: &str, what: &str| -> Result<f64, SpecError> {
                        s.parse::<f64>()
                            .map_err(|_| SpecError(format!("sim: tone {what} `{s}`")))
                    };
                    let ms = |s: &str| -> Result<u64, SpecError> {
                        Ok((num(s, "time")? * f64::from(rate) / 1000.0).round() as u64)
                    };
                    let (on, off) = if p.len() == 4 {
                        (ms(p[2])?, ms(p[3])?)
                    } else {
                        (0, 0)
                    };
                    tones.push(SimTone {
                        rf_hz: center + num(p[0], "offset")?,
                        amp: num(p[1], "amplitude")? as f32,
                        on_frames: on,
                        off_frames: off,
                    });
                }
            }
            _ => return err(format!("sim: unknown key `{k}` (seed, noise, tone)")),
        }
    }
    if tones.is_empty() {
        tones.push(SimTone {
            rf_hz: center + 600.0,
            amp: 0.5,
            on_frames: 0,
            off_frames: 0,
        });
    }
    Ok(SimScene {
        seed,
        noise,
        tones,
        rates: Vec::new(),
    })
}

/// A factory that hands out `dev` once and answers `Disconnected` afterwards.
pub fn take_once(dev: Box<dyn IqDevice>) -> DeviceFactory {
    let mut slot = Some(dev);
    Box::new(move || slot.take().ok_or(DeviceError::Disconnected))
}

/// A program path that has a folder part but is relative is taken from the user's current folder (the child is started in
/// the program's own folder, where the relative path would no longer lead to it). A bare name stays a name looked up in `PATH`.
pub fn absolute_program(program: &Path) -> PathBuf {
    let has_dir = program.parent().is_some_and(|d| !d.as_os_str().is_empty());
    if program.is_relative() && has_dir {
        if let Ok(cwd) = std::env::current_dir() {
            return cwd.join(program);
        }
    }
    program.to_path_buf()
}

/// Starts a helper program and speaks CWIQ/1 to it. The helper ends when its stdin closes (the device is dropped); the child is
/// not waited for. `stderr` is where the helper's own messages go.
pub fn spawn_program(program: &Path, args: &[String], stderr: Stdio) -> Result<Remote, SpecError> {
    let program = &absolute_program(program);
    let mut command = Proc::new(program);
    // the helper loads SoapySDR and the drivers: from the folder it lives in, not from wherever the program was started
    if let Some(dir) = program.parent().filter(|d| !d.as_os_str().is_empty()) {
        command.current_dir(dir);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|e| SpecError(format!("helper: cannot start `{}`: {e}", program.display())))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| SpecError("helper: no stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| SpecError("helper: no stdout".into()))?;
    match Remote::connect(BufReader::new(stdout), stdin) {
        Ok(remote) => Ok(remote.with_child(child)),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(SpecError(format!("helper: {e}")))
        }
    }
}

/// Starts the helper named by a command line (split at white space) with its messages on our stderr.
pub fn spawn_helper(cmdline: &str) -> Result<Remote, SpecError> {
    let mut parts = cmdline.split_whitespace();
    let Some(prog) = parts.next() else {
        return err("helper: no program");
    };
    let args: Vec<String> = parts.map(str::to_string).collect();
    spawn_program(Path::new(prog), &args, Stdio::inherit())
}

/// Opens a device spec: `kind[:rest]` with the starting `center` (Hz), `rate` (frames per second) and `gain` (dB); `realtime` paces
/// a `sim` or `file` source at the sample rate; `label` picks the device of a helper (default: the first it lists).
pub fn open_source(
    device: &str,
    center: f64,
    rate: u32,
    gain: Option<f32>,
    realtime: bool,
    label: Option<&str>,
) -> Result<Source, SpecError> {
    let (kind, rest) = device.split_once(':').unwrap_or((device, ""));
    let mut settings = Settings {
        center_hz: center,
        sample_rate: rate,
        gain_db: gain,
        agc: false,
        antenna: None,
    };
    match kind {
        "sim" => {
            let scene = parse_sim(rest, center, rate)?;
            let dev = SimDevice::new(scene, SimFaults::default()).realtime(realtime);
            Ok(Source {
                factory: take_once(Box::new(dev)),
                settings,
                lossless: !realtime,
            })
        }
        "file" => {
            let path = PathBuf::from(rest);
            let meta = IqReader::open(&path)
                .map_err(|e| SpecError(format!("{}: {e}", path.display())))?
                .meta()
                .clone();
            settings.sample_rate = meta.sample_rate;
            settings.center_hz = meta.center_hz.unwrap_or(center);
            let dev = FileDevice::open(&path, realtime).map_err(|e| SpecError(e.to_string()))?;
            Ok(Source {
                factory: take_once(Box::new(dev)),
                settings,
                lossless: true,
            })
        }
        "helper" => {
            let mut remote = spawn_helper(rest)?;
            let label = match label {
                Some(l) => l.to_string(),
                None => remote
                    .list()
                    .map_err(|e| SpecError(format!("helper: {e}")))?
                    .first()
                    .map(|d| d.label.clone())
                    .ok_or_else(|| SpecError("helper: no device".into()))?,
            };
            let dev = remote.into_device(&label, SampleFormat::Cs16);
            Ok(Source {
                factory: take_once(Box::new(dev)),
                settings,
                lossless: false,
            })
        }
        _ => err(format!(
            "unknown device `{device}`: use sim[:...], file:PATH or helper:PROGRAM [ARGS]"
        )),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn a_sim_spec_has_its_tones_at_centre_plus_offset() {
        let s = parse_sim("seed=4,tone=600/0.5+1400/0.3/200/100", 7_000_000.0, 96_000).unwrap();
        assert_eq!(s.seed, 4);
        assert_eq!(s.tones.len(), 2);
        assert!((s.tones[1].rf_hz - 7_001_400.0).abs() < 1e-6);
        assert_eq!(s.tones[1].on_frames, 19_200);
        assert_eq!(s.tones[1].off_frames, 9_600);
    }

    #[test]
    fn bad_specs_are_errors_not_panics() {
        assert!(parse_sim("tone=1/2/3", 0.0, 96_000).is_err());
        assert!(parse_sim("nope=1", 0.0, 96_000).is_err());
        assert!(parse_sim("noise=x", 0.0, 96_000).is_err());
        assert!(open_source("radio:1", 0.0, 96_000, None, false, None).is_err());
        assert!(spawn_helper("").is_err());
        let rel = absolute_program(Path::new("target/release/x"));
        assert!(rel.is_absolute() && rel.ends_with("target/release/x"));
        assert_eq!(absolute_program(Path::new("x")), PathBuf::from("x"));
        // an absolute path stays as it is (the temporary folder is absolute on every system; "/a/b" has no drive on Windows)
        let abs = std::env::temp_dir().join("a").join("b");
        assert_eq!(absolute_program(&abs), abs);
        assert!(spawn_program(Path::new("/nonexistent/cw-sdr-none"), &[], Stdio::null()).is_err());
    }

    #[test]
    fn sim_opens_with_the_given_rate_and_centre() {
        let s = open_source("sim", 7_010_000.0, 96_000, Some(20.0), false, None).unwrap();
        assert_eq!(s.settings.sample_rate, 96_000);
        assert_eq!(s.settings.gain_db, Some(20.0));
        assert!(s.lossless);
    }
}
