//! A recorded IQ file as a device: the file plays as if it came from a receiver (a demo without hardware, tests).

use crate::{Command, DeviceError, DeviceInfo, Frame, IqDevice, Settings};
use cw_iq::iqfile::IqReader;
use std::io::{Read, Seek};
use std::time::{Duration, Instant};

/// An IQ WAV as a device. Fixed centre frequency and rate: retuning and other rates are refused.
pub struct FileDevice<R: Read + Seek + Send = std::fs::File> {
    reader: IqReader<R>,
    scratch: Vec<Frame>,
    realtime: bool,
    started: Option<Instant>,
    delivered: u64,
    open: bool,
}

impl FileDevice<std::fs::File> {
    /// Opens a file; `realtime` paces the frames at the sample rate of the file, otherwise they come as fast as asked.
    pub fn open(path: &std::path::Path, realtime: bool) -> Result<Self, crate::SdrError> {
        let reader = IqReader::open(path).map_err(|e| crate::SdrError::File(e.to_string()))?;
        Ok(Self::from_reader(reader, realtime))
    }
}

impl<R: Read + Seek + Send> FileDevice<R> {
    /// Wraps an open reader (a `Cursor` in tests).
    pub fn from_reader(reader: IqReader<R>, realtime: bool) -> Self {
        FileDevice {
            reader,
            scratch: Vec::new(),
            realtime,
            started: None,
            delivered: 0,
            open: false,
        }
    }

    fn current(&self) -> Settings {
        let m = self.reader.meta();
        Settings {
            center_hz: m.center_hz.unwrap_or(0.0),
            sample_rate: m.sample_rate,
            gain_db: None,
            agc: false,
            antenna: None,
        }
    }
}

impl<R: Read + Seek + Send> IqDevice for FileDevice<R> {
    fn describe(&self) -> DeviceInfo {
        let m = self.reader.meta();
        let c = m.center_hz.unwrap_or(0.0);
        DeviceInfo {
            name: format!("file:{}", self.reader.path().display()),
            sample_rates: vec![m.sample_rate],
            center_range_hz: (c, c),
        }
    }

    fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError> {
        if settings.sample_rate != self.reader.meta().sample_rate {
            return Err(DeviceError::Refused(format!(
                "the file has {} Hz, not {} Hz",
                self.reader.meta().sample_rate,
                settings.sample_rate
            )));
        }
        self.reader
            .seek(0)
            .map_err(|e| DeviceError::Other(e.to_string()))?;
        self.delivered = 0;
        self.started = Some(Instant::now());
        self.open = true;
        Ok(self.current())
    }

    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        if !self.open {
            return Err(DeviceError::Other("the stream is not open".to_string()));
        }
        if self.realtime {
            if let Some(t0) = self.started {
                let due = Duration::from_secs_f64(
                    self.delivered as f64 / f64::from(self.reader.meta().sample_rate),
                );
                if let Some(wait) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(wait.min(Duration::from_millis(100)));
                }
            }
        }
        self.scratch.clear();
        let n = self
            .reader
            .read(&mut self.scratch, out.len())
            .map_err(|e| DeviceError::Other(e.to_string()))?;
        if n == 0 {
            return Err(DeviceError::EndOfStream);
        }
        out[..n].copy_from_slice(&self.scratch[..n]);
        self.delivered += n as u64;
        Ok(n)
    }

    fn apply(&mut self, command: &Command) -> Result<Settings, DeviceError> {
        match command {
            Command::Gain(_) | Command::Agc(_) | Command::Antenna(_) => {
                Ok(FileDevice::current(self))
            }
            Command::Retune(_) => Err(DeviceError::Refused(
                "a file has a fixed centre frequency".to_string(),
            )),
            Command::Rate(_) => Err(DeviceError::Refused(
                "a file has a fixed sample rate".to_string(),
            )),
        }
    }

    fn stop(&mut self) {
        self.open = false;
    }
}
