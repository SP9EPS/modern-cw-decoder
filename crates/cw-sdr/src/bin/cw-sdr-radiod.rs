//! The helper for one channel of `radiod` (ka9q-radio): joins the multicast group of the data, picks one SSRC and
//! speaks CWIQ/1 on stdin and stdout, one process per band (FUNC1.3, SPEC §24a). Linux only. Diagnostics go to stderr.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    match linux::run(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            linux::log(&e);
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "cw-sdr-radiod: this helper works only on Linux, where radiod runs"
    );
    ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use cw_sdr::proto::DeviceEntry;
    use cw_sdr::{
        serve, DeviceError, Host, IqDevice, RadiodConfig, RadiodDevice, ReceiverConfig, NO_CHANGES,
    };
    use std::io::{BufReader, Write};

    const USAGE: &str = "usage: cw-sdr-radiod [--group 239.28.0.2] [--port 5004] [--interface 127.0.0.1] \
                         [--from 127.0.0.1] [--ssrc N]\nThe centre and the sample rate come with the CWIQ/1 `open` \
                         request; the SSRC is the centre in kHz unless --ssrc is given.";

    pub fn log(line: &str) {
        let _ = writeln!(std::io::stderr(), "cw-sdr-radiod: {line}");
    }

    fn value<T: std::str::FromStr>(name: &str, v: Option<String>) -> Result<T, String> {
        let v = v.ok_or_else(|| format!("{name} needs a value\n{USAGE}"))?;
        v.parse()
            .map_err(|_| format!("{name}: `{v}` is not valid\n{USAGE}"))
    }

    fn parse(mut args: impl Iterator<Item = String>) -> Result<RadiodConfig, String> {
        let mut c = RadiodConfig {
            log,
            ..RadiodConfig::default()
        };
        while let Some(a) = args.next() {
            match a.as_str() {
                "--group" => c.group = value(&a, args.next())?,
                "--port" => c.port = value(&a, args.next())?,
                "--interface" => c.interface = value(&a, args.next())?,
                "--from" => c.source = value(&a, args.next())?,
                "--ssrc" => c.ssrc = Some(value(&a, args.next())?),
                _ => return Err(format!("unknown argument `{a}`\n{USAGE}")),
            }
        }
        Ok(c)
    }

    struct RadiodHost(RadiodConfig);

    impl Host for RadiodHost {
        fn list(&mut self) -> Vec<DeviceEntry> {
            vec![DeviceEntry {
                label: RadiodDevice::label(&self.0),
                name: format!(
                    "radiod channel from {}:{} (chosen by the centre frequency)",
                    self.0.group, self.0.port
                ),
            }]
        }

        fn open(&mut self, label: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
            if label != RadiodDevice::label(&self.0) {
                return Err(DeviceError::Refused(format!("no device {label}")));
            }
            Ok(Box::new(RadiodDevice::new(self.0.clone())?))
        }

        fn fixed_settings(&self) -> Option<String> {
            Some(NO_CHANGES.to_string())
        }
    }

    pub fn run(args: impl Iterator<Item = String>) -> Result<(), String> {
        let config = parse(args)?;
        // refuse a wrong group at once, not at the first `open`
        RadiodDevice::new(config.clone()).map_err(|e| e.to_string())?;
        // 14 s at 72 kS/s of room for a client that stops reading for a while, on top of the socket thread's queue
        let cfg = ReceiverConfig {
            ring_frames: 1 << 20,
            ..ReceiverConfig::default()
        };
        serve(
            BufReader::new(std::io::stdin()),
            std::io::stdout().lock(),
            RadiodHost(config),
            "cw-sdr-radiod",
            cfg,
        )
        .map_err(|e| e.to_string())
    }
}
