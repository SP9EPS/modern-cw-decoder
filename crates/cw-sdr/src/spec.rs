//! Device specs: the text that names a source of IQ frames, shared by `cw-cli sdr` and the program (T44.7, T44.10).
//! `sim[:noise=0.01,seed=1,tone=600/0.5+1400/0.3/200/200,cw=700/0.3/20/CQ DE DL1ABC K]` (tones at `center + offset` Hz, amplitude,
//! optionally on/off in ms; stations that send a text in Morse: offset, amplitude, WPM, text), `file:PATH` (a recording) and
//! `helper:PROGRAM [ARGS]` (a program speaking CWIQ/1, such as `cw-sdr-sim` or `cw-sdr-soapy`); `helper` alone is the `cw-sdr-soapy` that
//! came with this program ([`find_own_helper`]). A comma ends the text of a station and a plus begins the next station, so neither can be in
//! a text (`<AR>` is the prosign of the plus).

use crate::proto::SampleFormat;
use crate::rx::CENTER_BELOW_DIAL_HZ;
use crate::{
    morse_runs, DeviceError, DeviceFactory, FileDevice, IqDevice, Remote, Settings, SimDevice,
    SimFaults, SimScene, SimTone, REPLY_WAIT,
};
use cw_iq::iqfile::IqReader;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command as Proc, Stdio};
use std::time::Duration;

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
    /// The label of the device of a helper, to open the same one again after a loss.
    pub label: Option<String>,
}

/// The silence of a simulated station between two sendings of its text, seconds.
const TEXT_PAUSE_S: f64 = 4.0;

/// The speeds a simulated station may send at, WPM.
const TEXT_WPM: std::ops::RangeInclusive<f64> = 5.0..=60.0;

/// The Demo of the receiver mode, in the program and in the bridge of the page: three stations at 700, 1200 and 1900 Hz above the dial of a
/// receiver whose centre is `center_for(dial)`.
pub fn demo_receiver() -> String {
    let up = CENTER_BELOW_DIAL_HZ;
    format!(
        "sim:noise=0.02,seed=7,cw={}/0.30/20/CQ CQ DE DL1ABC DL1ABC K+{}/0.22/26/TEST EA3XYZ EA3XYZ TEST+{}/0.26/16/\
         OK1XYZ DE SP9ABC = TNX FER CALL = UR RST 579 579 = NAME JAN = QTH KRAKOW = HW? K",
        up + 700.0,
        up + 1200.0,
        up + 1900.0
    )
}

/// The Demo of the band mode: six stations all over a stream of 96 kS/s, each with a speed and a text of its own.
pub const DEMO_BAND: &str = "sim:noise=0.02,seed=11,\
    cw=-31000/0.14/26/TEST DL1ABC DL1ABC TEST+-17500/0.10/18/CQ CQ DE SP9ABC SP9ABC K+-4000/0.12/28/CQ DX DE EA3XYZ EA3XYZ K+\
    6500/0.13/16/OK1XYZ DE G4ABC = TNX FER CALL = UR RST 579 579 = NAME TOM = QTH LEEDS = K+14000/0.09/22/CQ CQ DE OH2XYZ OH2XYZ K+\
    27000/0.11/20/VVV VVV DE LA5ABC/B LA5ABC/B";

/// Parses the part of a `sim` spec after the colon.
pub fn parse_sim(rest: &str, center: f64, rate: u32) -> Result<SimScene, SpecError> {
    let num = |s: &str, what: &str| -> Result<f64, SpecError> {
        s.parse::<f64>()
            .map_err(|_| SpecError(format!("sim: {what} `{s}`")))
    };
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
                    let ms = |s: &str| -> Result<u64, SpecError> {
                        Ok((num(s, "tone time")? * f64::from(rate) / 1000.0).round() as u64)
                    };
                    let (on, off) = if p.len() == 4 {
                        (ms(p[2])?, ms(p[3])?)
                    } else {
                        (0, 0)
                    };
                    tones.push(SimTone {
                        rf_hz: center + num(p[0], "tone offset")?,
                        amp: num(p[1], "tone amplitude")? as f32,
                        on_frames: on,
                        off_frames: off,
                        runs: Vec::new(),
                    });
                }
            }
            "cw" => {
                for station in v.split('+') {
                    let p: Vec<&str> = station.splitn(4, '/').collect();
                    let [offset, amp, wpm, text] = p[..] else {
                        return err(format!("sim: station `{station}` is OFFSET/AMP/WPM/TEXT"));
                    };
                    let speed = num(wpm, "speed")?;
                    if !TEXT_WPM.contains(&speed) {
                        return err(format!("sim: speed `{wpm}` is not 5 to 60 WPM"));
                    }
                    let runs = morse_runs(text, speed, TEXT_PAUSE_S, rate)
                        .map_err(|e| SpecError(format!("sim: text `{text}`: {e}")))?;
                    if runs.is_empty() {
                        return err(format!("sim: station `{station}` has no text"));
                    }
                    tones.push(SimTone {
                        rf_hz: center + num(offset, "station offset")?,
                        amp: num(amp, "station amplitude")? as f32,
                        on_frames: 0,
                        off_frames: 0,
                        runs,
                    });
                }
            }
            _ => return err(format!("sim: unknown key `{k}` (seed, noise, tone, cw)")),
        }
    }
    if tones.is_empty() {
        tones.push(SimTone {
            rf_hz: center + 600.0,
            amp: 0.5,
            on_frames: 0,
            off_frames: 0,
            runs: Vec::new(),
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
    spawn(
        Proc::new(absolute_program(program)),
        args,
        stderr,
        REPLY_WAIT,
    )
}

/// [`spawn_program`] for a program with a window and no console: the messages of the helper go nowhere, and on Windows it gets no console
/// of its own, which would be a black window beside the program for as long as the helper runs. A helper that does not greet within `limit`
/// is ended.
pub fn spawn_hidden(program: &Path, args: &[String], limit: Duration) -> Result<Remote, SpecError> {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Proc::new(absolute_program(program));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// `CREATE_NO_WINDOW` of the Windows API.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    spawn(command, args, Stdio::null(), limit)
}

fn spawn(
    mut command: Proc,
    args: &[String],
    stderr: Stdio,
    limit: Duration,
) -> Result<Remote, SpecError> {
    let program = &PathBuf::from(command.get_program());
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
    match Remote::connect_within(BufReader::new(stdout), stdin, limit) {
        Ok(remote) => Ok(remote.with_child(child)),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(SpecError(format!("helper: {e}")))
        }
    }
}

/// The words of [`open_source`] when the helper answers and sees no receiver: it is not plugged in.
pub const NO_DEVICE: &str = "helper: no device";

/// The file name of the SoapySDR helper.
pub const HELPER_FILE: &str = if cfg!(windows) {
    "cw-sdr-soapy.exe"
} else {
    "cw-sdr-soapy"
};

/// The folder of the helper, with its libraries, in the folder of the programs.
pub const HELPER_DIR: &str = "sdr";

/// The SoapySDR helper of the program that lives in `program_dir`: the one in its folder `sdr`, else the one next to the program, where the
/// packages up to v0.0.6 had it. A new package unpacked over an old one leaves the old helper there, so the folder comes first.
pub fn find_own_helper(program_dir: &Path) -> Option<PathBuf> {
    [program_dir.join(HELPER_DIR), program_dir.to_path_buf()]
        .into_iter()
        .map(|dir| dir.join(HELPER_FILE))
        .find(|p| p.is_file())
}

/// Starts the helper that a device spec names, with its messages on our stderr: `helper` is the one of the running program
/// ([`find_own_helper`]), `helper:PROGRAM [ARGS]` any program.
pub fn spawn_device_helper(device: &str) -> Result<Remote, SpecError> {
    if let Some(cmdline) = device.strip_prefix("helper:") {
        return spawn_helper(cmdline);
    }
    if device != "helper" {
        return err(format!(
            "`{device}` is not a helper: use helper or helper:PROGRAM [ARGS]"
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|e| SpecError(format!("helper: the folder of this program: {e}")))?;
    let dir = exe.parent().unwrap_or(Path::new(""));
    let Some(program) = find_own_helper(dir) else {
        return err(format!(
            "helper: {HELPER_FILE} is neither in `{}` nor in `{}`",
            dir.join(HELPER_DIR).display(),
            dir.display()
        ));
    };
    spawn_program(&program, &[], Stdio::inherit())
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
                label: None,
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
                label: None,
            })
        }
        "helper" => {
            let mut remote = spawn_device_helper(device)?;
            let label = match label {
                Some(l) => l.to_string(),
                None => remote
                    .list()
                    .map_err(|e| SpecError(format!("helper: {e}")))?
                    .first()
                    .map(|d| d.label.clone())
                    .ok_or_else(|| SpecError(NO_DEVICE.into()))?,
            };
            let dev = remote.into_device(&label, SampleFormat::Cs16);
            Ok(Source {
                factory: take_once(Box::new(dev)),
                settings,
                lossless: false,
                label: Some(label),
            })
        }
        _ => err(format!(
            "unknown device `{device}`: use sim[:...], file:PATH, helper or helper:PROGRAM [ARGS]"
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
    fn a_station_of_a_sim_spec_sends_its_text() {
        let s = parse_sim(
            "cw=700/0.3/20/CQ DE DL1ABC/P K+-1200/0.2/60/E",
            7.0e6,
            96_000,
        )
        .unwrap();
        assert_eq!(s.tones.len(), 2);
        assert!((s.tones[0].rf_hz - 7_000_700.0).abs() < 1e-6);
        assert!((s.tones[1].rf_hz - 6_998_800.0).abs() < 1e-6);
        // the text may hold a slash; a dit at 60 WPM is 20 ms, and the silence after the text is part of the keying
        let whole = morse_runs("CQ DE DL1ABC/P K", 20.0, TEXT_PAUSE_S, 96_000).unwrap();
        assert_eq!(s.tones[0].runs, whole);
        assert_eq!(s.tones[1].runs, [1920, (TEXT_PAUSE_S * 96_000.0) as u64]);
        // rhythms and texts go together
        let s = parse_sim("tone=600/0.5,cw=700/0.3/20/TEST", 0.0, 96_000).unwrap();
        assert!(s.tones[0].runs.is_empty() && !s.tones[1].runs.is_empty());
    }

    #[test]
    fn the_demo_has_three_stations_for_the_receiver_and_six_for_the_band() {
        let sim = |spec: &str| parse_sim(spec.strip_prefix("sim:").unwrap(), 0.0, 96_000).unwrap();
        let at = |s: &SimScene, hz: &[f64]| {
            let near = |(t, hz): (&SimTone, &f64)| (t.rf_hz - hz).abs() < 1e-6;
            s.tones.len() == hz.len() && s.tones.iter().zip(hz).all(near)
        };
        let up = CENTER_BELOW_DIAL_HZ;
        let receiver = sim(&demo_receiver());
        assert!(at(&receiver, &[up + 700.0, up + 1200.0, up + 1900.0]));
        let band = sim(DEMO_BAND);
        let six = [-31_000.0, -17_500.0, -4_000.0, 6_500.0, 14_000.0, 27_000.0];
        assert!(at(&band, &six));
        // every one sends words
        assert!(receiver
            .tones
            .iter()
            .chain(&band.tones)
            .all(|t| t.runs.len() > 100));
    }

    #[test]
    fn bad_specs_are_errors_not_panics() {
        for bad in [
            "cw=700/0.3/20",
            "cw=700/0.3/20/",
            "cw=700/0.3/20/ ",
            "cw=700/0.3/2/CQ",
            "cw=700/0.3/x/CQ",
            "cw=700/0.3/NaN/CQ",
            "cw=x/0.3/20/CQ",
            "cw=700/0.3/20/C%Q",
            // a comma ends the text and a plus starts a station
            "cw=700/0.3/20/HELLO, WORLD",
            "cw=700/0.3/20/DL1ABC + K",
        ] {
            assert!(parse_sim(bad, 0.0, 96_000).is_err(), "{bad}");
        }
        assert!(parse_sim("tone=1/2/3", 0.0, 96_000).is_err());
        assert!(parse_sim("nope=1", 0.0, 96_000).is_err());
        assert!(parse_sim("noise=x", 0.0, 96_000).is_err());
        assert!(open_source("radio:1", 0.0, 96_000, None, false, None).is_err());
        assert!(spawn_helper("").is_err());
        let rel = absolute_program(Path::new("target/release/x"));
        assert!(rel.is_absolute() && rel.ends_with("target/release/x"));
        assert_eq!(absolute_program(Path::new("x")), PathBuf::from("x"));
        // an absolute path stays as it is (the temporary folder is absolute on every system; "/a/b" has no drive on Windows)
        let abs = cw_testkit::temp_dir().join("a").join("b");
        assert_eq!(absolute_program(&abs), abs);
        assert!(spawn_program(Path::new("/nonexistent/cw-sdr-none"), &[], Stdio::null()).is_err());
        assert!(spawn_hidden(Path::new("/nonexistent/cw-sdr-none"), &[], REPLY_WAIT).is_err());
    }

    #[test]
    fn the_own_helper_is_the_one_in_the_folder_sdr_then_the_one_beside_the_program() {
        let dir = cw_testkit::temp_dir().join(format!("own-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (new, old) = (dir.join("sdr").join(HELPER_FILE), dir.join(HELPER_FILE));
        std::fs::create_dir_all(dir.join("sdr")).unwrap();
        assert_eq!(find_own_helper(&dir), None);
        std::fs::write(&old, "").unwrap();
        assert_eq!(find_own_helper(&dir), Some(old.clone()));
        std::fs::write(&new, "").unwrap();
        assert_eq!(find_own_helper(&dir), Some(new.clone()));
        std::fs::remove_file(&old).unwrap();
        assert_eq!(find_own_helper(&dir), Some(new.clone()));
        // a folder of that name is not a program
        std::fs::remove_file(&new).unwrap();
        std::fs::create_dir(&new).unwrap();
        assert_eq!(find_own_helper(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_device_that_names_no_helper_is_an_error() {
        // the test program has no helper: both places are named
        let e = spawn_device_helper("helper").err().unwrap().0;
        assert!(
            e.contains(HELPER_FILE) && e.matches('`').count() == 4,
            "{e}"
        );
        for bad in ["helper:", "sim", "helpers"] {
            assert!(spawn_device_helper(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sim_opens_with_the_given_rate_and_centre() {
        let s = open_source("sim", 7_010_000.0, 96_000, Some(20.0), false, None).unwrap();
        assert_eq!(s.settings.sample_rate, 96_000);
        assert_eq!(s.settings.gain_db, Some(20.0));
        assert!(s.lossless);
    }
}
