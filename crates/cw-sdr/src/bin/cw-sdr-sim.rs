//! A helper made of a simulated device, speaking CWIQ/1 on stdin and stdout. It stands in for `cw-sdr-soapy` in tests
//! and demonstrations: no hardware is needed. Options: `--realtime` paces the stream at the sample rate,
//! `--refuse` refuses to open the receiver, as a driver does whose receiver is taken by another program.

use cw_sdr::proto::DeviceEntry;
use cw_sdr::{
    serve, DeviceError, Host, IqDevice, ReceiverConfig, SimDevice, SimFaults, SimScene, SimTone,
};
use std::io::{BufReader, Write};

struct SimHost {
    realtime: bool,
    refuse: bool,
}

impl Host for SimHost {
    fn list(&mut self) -> Vec<DeviceEntry> {
        vec![DeviceEntry {
            label: "sim:1".to_string(),
            name: "Simulated receiver".to_string(),
        }]
    }

    fn open(&mut self, label: &str) -> Result<Box<dyn IqDevice>, DeviceError> {
        if label != "sim:1" {
            return Err(DeviceError::Refused(format!("no device {label}")));
        }
        if self.refuse {
            return Err(DeviceError::Refused("the receiver is in use".to_string()));
        }
        let scene = SimScene {
            seed: 1,
            noise: 0.01,
            tones: vec![SimTone {
                rf_hz: 7_010_600.0,
                amp: 0.5,
                on_frames: 0,
                off_frames: 0,
                runs: Vec::new(),
            }],
            rates: Vec::new(),
        };
        Ok(Box::new(
            SimDevice::new(scene, SimFaults::default()).realtime(self.realtime),
        ))
    }
}

fn main() {
    let realtime = std::env::args().any(|a| a == "--realtime");
    let refuse = std::env::args().any(|a| a == "--refuse");
    let stdin = BufReader::new(std::io::stdin());
    let stdout = std::io::stdout();
    let cfg = ReceiverConfig {
        ring_frames: 1 << 20,
        ..ReceiverConfig::default()
    };
    if let Err(e) = serve(
        stdin,
        stdout.lock(),
        SimHost { realtime, refuse },
        "cw-sdr-sim",
        cfg,
    ) {
        let _ = writeln!(std::io::stderr(), "cw-sdr-sim: {e}");
        std::process::exit(1);
    }
}
