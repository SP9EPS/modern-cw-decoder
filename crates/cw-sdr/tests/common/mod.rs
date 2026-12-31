//! A receiver that plays a script of frames, losses and retunes in a fixed order (T44.36).
// (each test program uses its part)
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_iq::live::LiveEvent;
use cw_sdr::band::BandRunner;
use cw_sdr::{
    Command, DeviceError, DeviceFactory, DeviceInfo, Frame, IqDevice, LateAnswer, LinkState,
    Receiver, ReceiverConfig, Settings,
};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver as Gate, TryRecvError};
use std::time::{Duration, Instant};

pub const CENTER: f64 = 14_030_000.0;

/// One step of the script.
pub enum Step {
    Frames(Vec<Frame>),
    /// Frames lost here.
    Gap(u64),
    /// The centre from the next frame on.
    Retune(f64),
}

struct Script {
    steps: VecDeque<Step>,
    /// Frames of the first step that were given.
    given: usize,
    retune: Option<f64>,
    settings: Settings,
    /// With a gate, a step is played only when the test lets it.
    gate: Option<Gate<()>>,
    open: bool,
}

impl IqDevice for Script {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: "script".into(),
            sample_rates: vec![self.settings.sample_rate],
            center_range_hz: (0.0, 3e9),
        }
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        self.settings = s.clone();
        Ok(s.clone())
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        if let Some(gate) = self.gate.as_ref().filter(|_| !self.open) {
            match gate.try_recv() {
                Ok(()) => self.open = true,
                Err(TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(1));
                    return Err(DeviceError::Timeout);
                }
                Err(TryRecvError::Disconnected) => return Err(DeviceError::EndOfStream),
            }
        }
        match self.steps.front() {
            None => Err(DeviceError::EndOfStream),
            Some(&Step::Gap(lost)) => {
                self.steps.pop_front();
                self.open = false;
                Err(DeviceError::Overflow { lost: Some(lost) })
            }
            Some(&Step::Retune(center)) => {
                self.steps.pop_front();
                self.open = false;
                self.retune = Some(center);
                Ok(0)
            }
            Some(Step::Frames(f)) => {
                let n = out.len().min(f.len() - self.given);
                out[..n].copy_from_slice(&f[self.given..self.given + n]);
                self.given += n;
                if self.given == f.len() {
                    self.steps.pop_front();
                    self.given = 0;
                    self.open = false;
                }
                Ok(n)
            }
        }
    }
    fn apply(&mut self, _c: &Command) -> Result<Settings, DeviceError> {
        Ok(self.settings.clone())
    }
    fn late_answer(&mut self) -> Option<LateAnswer> {
        let center_hz = self.retune.take()?;
        self.settings.center_hz = center_hz;
        Some(LateAnswer::Settings(self.settings.clone()))
    }
    fn stop(&mut self) {}
}

/// A receiver that plays `steps`, with a ring that holds all of them.
pub fn receiver(steps: Vec<Step>, rate: u32, lossless: bool, gate: Option<Gate<()>>) -> Receiver {
    let settings = Settings {
        center_hz: CENTER,
        sample_rate: rate,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let mut once = Some(Script {
        steps: steps.into(),
        given: 0,
        retune: None,
        settings: settings.clone(),
        gate,
        open: false,
    });
    let factory: DeviceFactory = Box::new(move || match once.take() {
        Some(s) => Ok(Box::new(s) as Box<dyn IqDevice>),
        None => Err(DeviceError::Disconnected),
    });
    let cfg = ReceiverConfig {
        ring_frames: 1 << 23,
        lossless,
        ..ReceiverConfig::default()
    };
    Receiver::spawn(factory, settings, cfg).unwrap()
}

/// Waits until the receiver has put everything of its script into the ring.
pub fn wait_ended(runner: &mut BandRunner) {
    wait(|| runner.receiver().link_state() == LinkState::Ended);
}

/// Waits (at most 30 s) until `done`.
pub fn wait(mut done: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !done() {
        assert!(t0.elapsed() < Duration::from_secs(30), "the script stands");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The events as text, so that whole lists can be compared.
pub fn texts(events: &[LiveEvent]) -> Vec<String> {
    events.iter().map(|e| format!("{e:?}")).collect()
}
