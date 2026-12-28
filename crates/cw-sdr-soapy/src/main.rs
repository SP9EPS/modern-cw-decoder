//! The helper program: CWIQ/1 on stdin and stdout (started by `cw-app` and `cw-cli`), or `--self-check` by hand.
//!
//! ```text
//! cw-sdr-soapy                     serve CWIQ/1 on stdin/stdout
//! cw-sdr-soapy --self-check [--device driver=sdrplay] [--rate HZ] [--center HZ] [--seconds S]
//! cw-sdr-soapy --help | --version
//! ```

use anyhow::{anyhow, bail, Result};
use cw_sdr::{serve, ReceiverConfig};
use cw_sdr_soapy::{soapy_enabled, DefaultHost, HELPER_NAME};
use std::io::{BufReader, Write};

const HELP: &str = "cw-sdr-soapy: a receiver of SoapySDR for the decoder (CWIQ/1 on stdin and stdout)\n\
\n\
  cw-sdr-soapy                      serve the protocol (the programs start the helper this way)\n\
  cw-sdr-soapy --self-check         list devices, open one, read about a second, print what came\n\
      --device LABEL                the device, e.g. driver=sdrplay (default: the first one listed)\n\
      --rate HZ  --center HZ        the settings to try (default: 1 MS/s or the next offered, 7.01 MHz)\n\
      --seconds S                   how long to read (default 1)\n\
  cw-sdr-soapy --version\n";

enum Mode {
    Serve,
    SelfCheck {
        device: Option<String>,
        rate: Option<u32>,
        center: Option<f64>,
        seconds: f64,
    },
    Help,
    Version,
}

fn parse(args: &[String]) -> Result<Mode> {
    let mut it = args.iter();
    let mut check = false;
    let (mut device, mut rate, mut center, mut seconds) = (None, None, None, 1.0);
    while let Some(a) = it.next() {
        let mut value = |name: &str| -> Result<String> {
            it.next()
                .cloned()
                .ok_or_else(|| anyhow!("{name} needs a value"))
        };
        match a.as_str() {
            "--help" | "-h" => return Ok(Mode::Help),
            "--version" | "-V" => return Ok(Mode::Version),
            "--self-check" => check = true,
            "--device" => device = Some(value("--device")?),
            "--rate" => rate = Some(value("--rate")?.parse()?),
            "--center" => {
                let hz: f64 = value("--center")?.parse()?;
                if !hz.is_finite() {
                    bail!("--center needs a finite number");
                }
                center = Some(hz);
            }
            "--seconds" => {
                seconds = value("--seconds")?.parse()?;
                if !f64::is_finite(seconds) {
                    bail!("--seconds needs a finite number");
                }
            }
            other => bail!("unknown option {other} (see --help)"),
        }
    }
    if check {
        Ok(Mode::SelfCheck {
            device,
            rate,
            center,
            seconds,
        })
    } else if device.is_some() || rate.is_some() || center.is_some() {
        bail!("--device, --rate and --center belong to --self-check")
    } else {
        Ok(Mode::Serve)
    }
}

fn run() -> Result<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args)? {
        Mode::Help => {
            print!("{HELP}");
            Ok(0)
        }
        Mode::Version => {
            println!(
                "{HELPER_NAME} {} ({})",
                env!("CARGO_PKG_VERSION"),
                if soapy_enabled() {
                    "with SoapySDR"
                } else {
                    "stub: built without the `soapy` feature"
                }
            );
            Ok(0)
        }
        Mode::SelfCheck {
            device,
            rate,
            center,
            seconds,
        } => self_check(device, rate, center, seconds),
        Mode::Serve => {
            let cfg = ReceiverConfig {
                ring_frames: 1 << 22,
                block_frames: 1 << 16,
                ..ReceiverConfig::default()
            };
            serve(
                BufReader::new(std::io::stdin()),
                std::io::stdout().lock(),
                DefaultHost::default(),
                HELPER_NAME,
                cfg,
            )
            .map_err(|e| anyhow!("{e}"))?;
            Ok(0)
        }
    }
}

#[cfg(feature = "soapy")]
fn self_check(
    device: Option<String>,
    rate: Option<u32>,
    center_hz: Option<f64>,
    seconds: f64,
) -> Result<i32> {
    let opts = cw_sdr_soapy::SelfCheckOptions {
        device,
        rate,
        center_hz,
        seconds,
    };
    let ok = cw_sdr_soapy::self_check(&opts, &mut std::io::stdout());
    Ok(if ok { 0 } else { 1 })
}

#[cfg(not(feature = "soapy"))]
fn self_check(
    _device: Option<String>,
    _rate: Option<u32>,
    _center_hz: Option<f64>,
    _seconds: f64,
) -> Result<i32> {
    println!("FAIL: this build of cw-sdr-soapy has no SoapySDR support (built without the `soapy` feature)");
    println!("self-check: FAILED");
    Ok(1)
}

fn main() {
    #[cfg(all(windows, feature = "soapy"))]
    if let Err(e) = configure_portable_runtime() {
        let _ = writeln!(std::io::stderr(), "cw-sdr-soapy: {e}");
        std::process::exit(2);
    }
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "cw-sdr-soapy: {e}");
            std::process::exit(2);
        }
    }
}

#[cfg(all(windows, feature = "soapy"))]
fn configure_portable_runtime() -> Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| anyhow!("no helper directory"))?;
    let runtime = dir.join("sdr-runtime");
    if runtime.is_dir() {
        // Set these only in this helper process, before SoapySDR discovers modules.
        std::env::set_var("SOAPY_SDR_ROOT", runtime);
        std::env::remove_var("SOAPY_SDR_PLUGIN_PATH");
        std::env::set_current_dir(dir)?;
    }
    Ok(())
}
