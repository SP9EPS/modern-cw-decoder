//! `cw-cli perf --soak-hours`: the engine over hours of changing sound, faster than real time, with a row of numbers every ten minutes of
//! sound (T67.35): what is resident in memory, what the buffers of the engine hold, threads, processor time and how late the corrections come.

use anyhow::{anyhow, bail, Result};
use clap::ValueEnum;
use cw_engine::{Engine, EngineConfig, EngineEvent};
use cw_sim::soak::{soak_piece, SoakSound};
use std::path::Path;
use std::time::Instant;

/// The sound of a long run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SoakKind {
    /// Contest stations and their callers.
    Contest,
    /// Conversations.
    Talk,
    /// Noise alone.
    Noise,
    /// Silence.
    Silence,
}

impl SoakKind {
    fn sound(self) -> SoakSound {
        match self {
            SoakKind::Contest => SoakSound::Contest,
            SoakKind::Talk => SoakSound::Talk,
            SoakKind::Noise => SoakSound::Noise,
            SoakKind::Silence => SoakSound::Silence,
        }
    }
}

/// Seconds of sound in a row of the table.
const ROW_S: f64 = 600.0;
/// The longest run, hours.
const MAX_HOURS: f64 = 72.0;
/// Samples given to the engine at once, as its worker thread does.
const BLOCK: usize = 4096;

/// A number of `/proc/self/status` (`VmRSS:` in KiB, `Threads:`); `None` where there is no such file.
fn status_of_process(key: &str) -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let l = s.lines().find(|l| l.starts_with(key))?;
    l.split_whitespace().nth(1)?.parse().ok()
}

/// Processor time of all threads of the process so far, seconds (Linux: 100 ticks a second).
fn cpu_s() -> Option<f64> {
    let s = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = s.rsplit(')').next()?.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<f64>().ok();
    Some((ticks()? + ticks()?) / 100.0)
}

/// One row of the table.
#[derive(Default)]
struct Row {
    chars: usize,
    corrections: usize,
    /// Of the second opinions: the stream time at which they came less the end of their text, seconds.
    late: Vec<f64>,
    threads: u64,
    wall_s: f64,
    cpu_s: f64,
}

impl Row {
    fn count(&mut self, events: &mut Vec<EngineEvent>, now_s: f64) {
        for e in events.drain(..) {
            match e {
                EngineEvent::Char { .. } => self.chars += 1,
                EngineEvent::Revision { second, t_end, .. } => {
                    self.corrections += 1;
                    if second {
                        self.late.push(now_s - t_end);
                    }
                }
                _ => {}
            }
        }
    }

    /// The middle and the largest lateness.
    fn lateness(&mut self) -> [f64; 2] {
        self.late.sort_by(f64::total_cmp);
        let at = |i: usize| self.late.get(i).copied().unwrap_or(0.0);
        [
            at(self.late.len() / 2),
            at(self.late.len().saturating_sub(1)),
        ]
    }
}

/// Writes the sound of `hours` as WAV files of ten minutes (8 kHz, 16 bit) into `dir`, `000.wav` and so on, for `tools/web/soak-page.mjs`.
pub fn write_sound(
    dir: &Path,
    kind: SoakKind,
    stations: usize,
    calls: &[String],
    hours: f64,
) -> Result<()> {
    if !(hours > 0.0 && hours <= MAX_HOURS) {
        bail!("--soak-hours must be in (0, {MAX_HOURS}]");
    }
    std::fs::create_dir_all(dir)?;
    for number in 0..(hours * 3600.0 / ROW_S).ceil() as u64 {
        let seconds = (hours * 3600.0 - number as f64 * ROW_S).min(ROW_S);
        let audio = soak_piece(kind.sound(), stations, calls, number, seconds);
        cw_sim::wav::write_wav_i16(&dir.join(format!("{number:03}.wav")), &audio, 8000)
            .map_err(|e| anyhow!("{e}"))?;
    }
    Ok(())
}

/// Runs an engine of `cfg` (8 kHz) over `hours` of `kind` with `stations` stations and prints the table, tab separated. The callers are callsigns of
/// `calls`, so that the callsign book has them.
pub fn run(
    cfg: EngineConfig,
    kind: SoakKind,
    stations: usize,
    calls: &[String],
    hours: f64,
) -> Result<()> {
    if !(hours > 0.0 && hours <= MAX_HOURS) {
        bail!("--soak-hours must be in (0, {MAX_HOURS}]");
    }
    let mut engine = Engine::new(cfg).map_err(|e| anyhow!("{e}"))?;
    println!("hours\trss_mib\tbuffers_kib\tthreads\tchannels\tchars\tcorrections\tcpu_percent\twall_s\tlate_median_s\tlate_max_s");
    let mut events = Vec::new();
    let mut left_s = hours * 3600.0;
    for number in 0.. {
        let seconds = left_s.min(ROW_S);
        if seconds <= 0.0 {
            break;
        }
        left_s -= seconds;
        // (the sound is made before the clocks start)
        let audio = soak_piece(kind.sound(), stations, calls, number, seconds);
        let mut row = Row::default();
        let (t0, c0) = (Instant::now(), cpu_s());
        for (i, block) in audio.chunks(BLOCK).enumerate() {
            engine.push_audio(block, &mut events);
            row.count(&mut events, engine.stream_time_s());
            if i % 64 == 0 {
                row.threads = row.threads.max(status_of_process("Threads:").unwrap_or(0));
            }
        }
        row.wall_s = t0.elapsed().as_secs_f64();
        row.cpu_s = cpu_s().zip(c0).map_or(0.0, |(b, a)| b - a);
        drop(audio);
        let late = row.lateness();
        println!(
            "{:.2}\t{:.1}\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{:.1}\t{:.2}\t{:.2}",
            engine.stream_time_s() / 3600.0,
            status_of_process("VmRSS:").unwrap_or(0) as f64 / 1024.0,
            engine.debug_buffer_bytes() / 1024,
            row.threads,
            engine.channels().len(),
            row.chars,
            row.corrections,
            100.0 * row.cpu_s / seconds,
            row.wall_s,
            late[0],
            late[1],
        );
    }
    engine.finish(&mut events);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_counts_and_tells_the_middle_and_the_largest_lateness() {
        let second = |t_end| EngineEvent::Revision {
            channel: 0,
            t_start: 0.0,
            t_end,
            raw: String::new(),
            ctx: String::new(),
            alternatives: vec![],
            raw_tokens: vec![],
            ctx_tokens: vec![],
            ctx_times: vec![],
            second: true,
            apart: false,
        };
        let mut row = Row::default();
        let mut events = vec![second(1.0), second(9.0), second(7.0)];
        row.count(&mut events, 10.0);
        assert!(events.is_empty());
        assert_eq!((row.chars, row.corrections), (0, 3));
        let late = row.lateness();
        assert!((late[0] - 3.0).abs() < 1e-9 && (late[1] - 9.0).abs() < 1e-9);
        assert_eq!(Row::default().lateness(), [0.0, 0.0]);
    }
}
