//! `cw-cli record`: record the sound card input to a WAV file, or to WAV segments with the UTC
//! start in the name (feature `audio`).

use crate::cmd_listen::system_unix_s;
use anyhow::{bail, Context, Result};
use clap::Args;
use cw_audio::Capture;
use cw_engine::{Recorder, SegmentedRecorder};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Arguments of `record`.
#[derive(Args)]
pub struct RecordArgs {
    /// Recording length in seconds (required with `--out`; with `--out-dir` the recording runs
    /// until the process is stopped unless this is given).
    #[arg(long, required_unless_present = "out_dir")]
    seconds: Option<f64>,
    /// Output WAV file (mono, 16-bit; 8 kHz unless `--native-rate`).
    #[arg(long, required_unless_present = "out_dir", conflicts_with = "out_dir")]
    out: Option<PathBuf>,
    /// Record in segments into this directory: `PREFIX-YYYYMMDD-HHMMSS.wav` (UTC start of each
    /// segment) and `segments.jsonl` listing them (SPEC §12.6).
    #[arg(long, value_name = "DIR")]
    out_dir: Option<PathBuf>,
    /// Length of a segment in minutes (with `--out-dir`).
    #[arg(long, default_value_t = 60.0, requires = "out_dir")]
    segment_minutes: f64,
    /// File name prefix of the segments (with `--out-dir`).
    #[arg(long, default_value = "rec", requires = "out_dir")]
    prefix: String,
    /// Keep the sound card's own sample rate (192 kHz cards: about 23 MB per minute) instead of 8 kHz.
    #[arg(long)]
    native_rate: bool,
    /// Input device name (default: the system default input).
    #[arg(long)]
    device: Option<String>,
}

/// Hands everything `pop` has at the moment to `sink`, in blocks of up to 4096 samples.
pub(crate) fn pump(
    pop: &mut dyn FnMut() -> Option<f32>,
    block: &mut Vec<f32>,
    sink: &mut dyn FnMut(&[f32]) -> Result<()>,
) -> Result<()> {
    loop {
        block.clear();
        while block.len() < 4096 {
            match pop() {
                Some(s) => block.push(s),
                None => break,
            }
        }
        if block.is_empty() {
            return Ok(());
        }
        sink(block)?;
    }
}

/// Run the command.
pub fn run(a: &RecordArgs) -> Result<()> {
    if let Some(s) = a.seconds {
        if !(s > 0.0 && s <= 86_400.0) {
            bail!("--seconds must be in (0, 86400]");
        }
    }
    if a.out_dir.is_some() && !(a.segment_minutes > 0.0 && a.segment_minutes <= 1440.0) {
        bail!("--segment-minutes must be in (0, 1440]");
    }
    let (capture, mut ring) = Capture::start(a.device.as_deref()).context("opening the input")?;
    let deadline = a
        .seconds
        .map(|s| Instant::now() + Duration::from_secs_f64(s));
    let mut block = Vec::with_capacity(4096);
    let mut pop = || ring.pop().ok();
    if let Some(dir) = &a.out_dir {
        let mut rec = SegmentedRecorder::new(
            dir,
            &a.prefix,
            capture.sample_rate(),
            a.native_rate,
            a.segment_minutes * 60.0,
        )
        .with_context(|| format!("preparing {}", dir.display()))?;
        let mut sink = |b: &[f32]| -> Result<()> {
            rec.write(b, system_unix_s())?;
            Ok(())
        };
        while deadline.is_none_or(|d| Instant::now() < d) {
            pump(&mut pop, &mut block, &mut sink)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        pump(&mut pop, &mut block, &mut sink)?;
        let segs = rec.finish()?;
        println!(
            "recorded {} segment(s) into {} (dropped samples: {})",
            segs.len(),
            dir.display(),
            capture.overruns()
        );
    } else if let Some(out) = &a.out {
        let mut rec = if a.native_rate {
            Recorder::create(out, capture.sample_rate())
        } else {
            Recorder::create_8k(out, capture.sample_rate())
        }
        .with_context(|| format!("creating {}", out.display()))?;
        {
            let mut sink = |b: &[f32]| -> Result<()> {
                rec.write(b)?;
                Ok(())
            };
            while deadline.is_none_or(|d| Instant::now() < d) {
                pump(&mut pop, &mut block, &mut sink)?;
                std::thread::sleep(Duration::from_millis(20));
            }
            pump(&mut pop, &mut block, &mut sink)?;
        }
        let seconds = rec.seconds();
        let rec_rate = rec.file_rate();
        rec.finish()?;
        println!(
            "recorded {seconds:.1} s at {} Hz to {} (dropped samples: {})",
            rec_rate,
            out.display(),
            capture.overruns()
        );
    }
    if let Some(e) = capture.last_error() {
        eprintln!("stream error: {e}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pump_hands_over_everything_in_blocks() {
        let mut it = (0..10_000).map(|i| i as f32);
        let mut pop = || it.next();
        let mut sizes = Vec::new();
        let mut total = Vec::new();
        let mut block = Vec::new();
        pump(&mut pop, &mut block, &mut |b: &[f32]| {
            sizes.push(b.len());
            total.extend_from_slice(b);
            Ok(())
        })
        .unwrap();
        assert_eq!(sizes, [4096, 4096, 1808]);
        assert_eq!(total.len(), 10_000);
        assert!((total[9_999] - 9_999.0).abs() < 1e-9);
        // nothing left: no call
        pump(&mut pop, &mut block, &mut |_: &[f32]| panic!("no samples")).unwrap();
    }

    #[test]
    fn pump_passes_a_sink_error_on() {
        let mut it = 0..5;
        let mut pop = || it.next().map(|i| i as f32);
        let mut block = Vec::new();
        let r = pump(&mut pop, &mut block, &mut |_: &[f32]| bail!("disk full"));
        assert!(r.is_err());
    }
}
