//! `cw-cli skim` (FUNC1.4a, SPEC §32): many bands decoded together into daily files of spots and of status.
//!
//! `skim files` replays IQ files (deterministic); `skim live` reads the sources of the configuration file. Nothing goes to a
//! logger or to the network. The decoders work as in the mode "Band" of the program and of `sdr decode`: the model alone,
//! without the language model, callsign book or country file.

use anyhow::{anyhow, bail, Context as _, Result};
use clap::{Args, Subcommand};
use cw_engine::utc::civil_from_unix;
use cw_iq::iqfile::IqReader;
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_sdr::{
    spec, DeviceError, DeviceFactory, IqDevice, LinkState, MarkKind, Piece, Receiver,
    ReceiverConfig, Settings,
};
use cw_skim::{Collector, FileBand, SetEvent, SkimFile, SkimSet, BLOCKS_PER_S, MAX_SETTINGS_BYTES};
use cw_spots::Spot;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Arguments of `skim`.
#[derive(Args)]
pub struct SkimArgs {
    #[command(subcommand)]
    cmd: SkimCmd,
}

#[derive(Subcommand)]
enum SkimCmd {
    /// Replay IQ files; each belongs to the band of the configuration with its centre and rate.
    Files(FilesArgs),
    /// Decode the sources of the configuration until `--secs` pass or, with `--stdin-stop`, a line `q` comes on stdin.
    Live(LiveArgs),
}

#[derive(Args)]
struct Common {
    /// The configuration file (`skimmer.toml`, SPEC §32).
    #[arg(long)]
    config: PathBuf,
    /// Directory of the output files (default: `out_dir` of the configuration).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Model directory (default: `model` of the configuration, else the product's model).
    #[arg(long)]
    model: Option<PathBuf>,
}

#[derive(Args)]
struct FilesArgs {
    #[command(flatten)]
    common: Common,
    /// IQ WAV files with their centre and start time (header, `.xattr` or name).
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

#[derive(Args)]
struct LiveArgs {
    #[command(flatten)]
    common: Common,
    /// Stop after this many seconds.
    #[arg(long)]
    secs: Option<f64>,
    /// Stop cleanly on a line `q` (or `quit`, `stop`) from stdin. Off by default: a program that reads the terminal from the
    /// background is stopped by the system.
    #[arg(long)]
    stdin_stop: bool,
}

/// Entry point of `skim`.
pub fn run(args: &SkimArgs) -> Result<()> {
    match &args.cmd {
        SkimCmd::Files(a) => files(a),
        SkimCmd::Live(a) => live(a),
    }
}

/// Reads and checks the configuration file.
fn load_config(path: &Path) -> Result<SkimFile> {
    let mut text = String::new();
    File::open(path)
        .and_then(|f| f.take(MAX_SETTINGS_BYTES + 1).read_to_string(&mut text))
        .with_context(|| format!("reading {}", path.display()))?;
    SkimFile::parse(&text).map_err(|e| anyhow!("{}: {e}", path.display()))
}

/// The configuration, the set and the collector of a run.
struct Session {
    cfg: SkimFile,
    set: SkimSet,
    collector: Collector,
    out: Output,
}

fn session(c: &Common) -> Result<Session> {
    let cfg = load_config(&c.config)?;
    let set = if cfg.rtty {
        SkimSet::new_rtty(cfg.set_config())
    } else {
        let dir = c
            .model
            .clone()
            .or_else(|| cfg.model.as_ref().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(DEFAULT_MODEL_DIR));
        let model = load_model(&dir).map_err(|e| anyhow!("model {}: {e}", dir.display()))?;
        SkimSet::new(cfg.set_config(), model)
    }
    .map_err(|e| anyhow!("{e}"))?;
    let collector = Collector::new(&cfg.collector_bands(), cfg.max_tracks);
    let out = Output::new(
        c.out.clone().unwrap_or_else(|| PathBuf::from(&cfg.out_dir)),
        cfg.bands.len(),
    )?;
    Ok(Session {
        cfg,
        set,
        collector,
        out,
    })
}

// ---------------------------------------------------------------------------------------------------------------- output

/// Daily files that stay open.
const OPEN_FILES: usize = 8;
/// The spots still open, kept on disk while working live.
const CHECKPOINT: &str = "spots-open.jsonl";
/// Longest checkpoint read back, bytes.
const MAX_CHECKPOINT_BYTES: u64 = 64 << 20;

/// `YYYY-MM-DD` (UTC) of a Unix time.
fn day(unix_s: f64) -> String {
    let c = civil_from_unix(unix_s.max(0.0) as u64);
    format!("{:04}-{:02}-{:02}", c.year, c.month, c.day)
}

/// A file opened for appending; a line cut off by a crash is ended first, so that it spoils nothing after it.
fn open_append(path: &Path) -> Result<File> {
    let mut f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    if f.seek(SeekFrom::End(0))? > 0 {
        f.seek(SeekFrom::End(-1))?;
        let mut last = [0u8];
        f.read_exact(&mut last)?;
        if last != *b"\n" {
            eprintln!(
                "skim: {} ends with a cut line; remove that line before scoring the file",
                path.display()
            );
            f.write_all(b"\n")?;
        }
    }
    Ok(f)
}

struct Output {
    dir: PathBuf,
    files: BTreeMap<String, File>,
    /// Spot lines written per band since the last status.
    fresh: Vec<u64>,
    written: u64,
}

impl Output {
    fn new(dir: PathBuf, bands: usize) -> Result<Output> {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Output {
            dir,
            files: BTreeMap::new(),
            fresh: vec![0; bands],
            written: 0,
        })
    }

    /// One line, in one write.
    fn append(&mut self, name: String, mut line: String) -> Result<()> {
        line.push('\n');
        if !self.files.contains_key(&name) {
            if self.files.len() >= OPEN_FILES {
                self.files.clear();
            }
            let f = open_append(&self.dir.join(&name))?;
            self.files.insert(name.clone(), f);
        }
        if let Some(f) = self.files.get_mut(&name) {
            f.write_all(line.as_bytes())
                .with_context(|| format!("writing {}", self.dir.join(&name).display()))?;
        }
        Ok(())
    }

    /// The spot goes to the file of the day it started.
    fn spots(&mut self, spots: Vec<(usize, Spot)>) -> Result<()> {
        for (band, s) in spots {
            self.append(
                format!("spots-{}.jsonl", day(s.t_first)),
                serde_json::to_string(&s)?,
            )?;
            self.written += 1;
            if let Some(n) = self.fresh.get_mut(band) {
                *n += 1;
            }
        }
        Ok(())
    }

    /// Writes the open spots, so that a run that is killed loses no more than what changed since.
    fn checkpoint(&self, collector: &Collector, bands: usize) -> Result<()> {
        let mut text = String::new();
        for k in 0..bands {
            for s in collector.open_spots(k) {
                text.push_str(&serde_json::to_string(&s)?);
                text.push('\n');
            }
        }
        let tmp = self.dir.join(format!("{CHECKPOINT}.tmp"));
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, self.dir.join(CHECKPOINT)).context("renaming the checkpoint")?;
        Ok(())
    }

    /// Appends the spots a killed run left in its checkpoint and that its daily files do not have.
    fn recover(&mut self) -> Result<()> {
        let path = self.dir.join(CHECKPOINT);
        let Ok(f) = File::open(&path) else {
            return Ok(());
        };
        let mut text = String::new();
        f.take(MAX_CHECKPOINT_BYTES)
            .read_to_string(&mut text)
            .with_context(|| format!("reading {}", path.display()))?;
        // by day: (call, start in ms) to the line
        let mut wanted: BTreeMap<String, BTreeMap<(String, i64), &str>> = BTreeMap::new();
        for line in text.lines() {
            if let Some((key, t)) = spot_key(line) {
                wanted.entry(day(t)).or_default().insert(key, line);
            }
        }
        let mut n = 0;
        for (d, mut lines) in wanted {
            let name = format!("spots-{d}.jsonl");
            if let Ok(f) = File::open(self.dir.join(&name)) {
                for line in BufReader::new(f).split(b'\n') {
                    if let Some((key, _)) = std::str::from_utf8(&line?).ok().and_then(spot_key) {
                        lines.remove(&key);
                    }
                }
            }
            for line in lines.into_values() {
                self.append(name.clone(), line.to_string())?;
                n += 1;
            }
        }
        std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        if n > 0 {
            eprintln!("skim: recovered {n} spot(s) of a run that did not end cleanly");
        }
        Ok(())
    }

    fn drop_checkpoint(&self) {
        let _ = std::fs::remove_file(self.dir.join(CHECKPOINT));
    }
}

/// What tells one spot line from another, and its start.
fn spot_key(line: &str) -> Option<((String, i64), f64)> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let t = v.get("t_first")?.as_f64()?;
    let call = v.get("call")?.as_str()?.to_string();
    Some(((call, (t * 1000.0).round() as i64), t))
}

impl Session {
    /// Takes the events of the steps, closes what is over and writes it.
    fn take(&mut self, events: &mut Vec<SetEvent>) -> Result<()> {
        let Session {
            set,
            collector,
            out,
            cfg,
        } = self;
        collector.events(events, |band, track| set.track_wpm(band, track));
        events.clear();
        for k in 0..cfg.bands.len() {
            if let Some(s) = set.stream_s(k) {
                collector.advance(k, s);
            }
        }
        out.spots(collector.take_spots())
    }

    /// The end of the input: what is queued is decoded and every spot written.
    fn finish(&mut self, events: &mut Vec<SetEvent>) -> Result<()> {
        self.set.finish(events).map_err(|e| anyhow!("{e}"))?;
        self.take(events)?;
        self.collector.finish();
        let spots = self.collector.take_spots();
        self.out.spots(spots)
    }

    /// One line per band of `bands` into the status file of the day of `unix_s`.
    fn status(&mut self, unix_s: f64, bands: &[usize], silent: &[Option<f64>]) -> Result<()> {
        let st = self.set.status();
        for &k in bands {
            let Some(b) = st.bands.get(k) else { continue };
            let gaps = self.collector.take_gaps(k);
            let (stations, cq) = self.collector.book().counts(k);
            let line = serde_json::json!({
                "unix": unix_s,
                "band": b.name,
                "found": b.found,
                "decoded": b.decoded,
                "waiting": b.waiting,
                "budget": st.budget,
                "delay_s": b.queued_s,
                "gaps": gaps.gaps,
                "lost_frames": gaps.lost_frames,
                "unknown_gaps": gaps.unknown,
                "silent_since": silent.get(k).copied().flatten(),
                "stations": stations,
                "cq": cq,
                "spots": std::mem::take(&mut self.out.fresh[k]),
            });
            let name = format!("skim-{}.jsonl", day(unix_s));
            self.out.append(name, line.to_string())?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------- replay

/// Recordings of one band may overlap by this much (rounding of start times), seconds.
const OVERLAP_S: f64 = 2.0;

/// A file of a replay.
struct Recording {
    path: PathBuf,
    start_unix: f64,
    frames: u64,
}

/// The files of every band, in time order.
fn sort_files(cfg: &SkimFile, paths: &[PathBuf]) -> Result<Vec<Vec<Recording>>> {
    let mut bands: Vec<Vec<Recording>> = cfg.bands.iter().map(|_| Vec::new()).collect();
    for path in paths {
        let r = IqReader::open(path).map_err(|e| anyhow!("{}: {e}", path.display()))?;
        let m = r.meta();
        let (Some(center), Some(start_unix)) = (m.center_hz, m.start_unix) else {
            bail!(
                "{}: no centre frequency or start time (header, .xattr or file name)",
                path.display()
            );
        };
        let fits: Vec<usize> = cfg
            .bands
            .iter()
            .enumerate()
            .filter(|(_, b)| b.sample_rate == m.sample_rate && (b.center_hz - center).abs() <= 1.0)
            .map(|(k, _)| k)
            .collect();
        let [band] = fits[..] else {
            bail!(
                "{}: {} bands of the configuration have centre {center} Hz and {} frames/s",
                path.display(),
                fits.len(),
                m.sample_rate
            );
        };
        bands[band].push(Recording {
            path: path.clone(),
            start_unix,
            frames: m.frames,
        });
    }
    for (band, list) in cfg.bands.iter().zip(&mut bands) {
        list.sort_by(|a, b| {
            a.start_unix
                .total_cmp(&b.start_unix)
                .then(a.path.cmp(&b.path))
        });
        for w in list.windows(2) {
            let end = w[0].start_unix + w[0].frames as f64 / f64::from(band.sample_rate);
            if w[1].start_unix < end - OVERLAP_S {
                bail!(
                    "{} starts before {} ends",
                    w[1].path.display(),
                    w[0].path.display()
                );
            }
        }
    }
    Ok(bands)
}

/// Where a band is in its replay.
struct Replay {
    files: std::vec::IntoIter<Recording>,
    next: Option<Recording>,
    reader: Option<IqReader>,
    /// Frames pushed so far.
    pushed: u64,
    ended: bool,
}

fn files(a: &FilesArgs) -> Result<()> {
    let mut s = session(&a.common)?;
    let sorted = sort_files(&s.cfg, &a.files)?;
    let t0 = sorted
        .iter()
        .flatten()
        .map(|f| f.start_unix)
        .fold(f64::INFINITY, f64::min);
    let slot_of = |unix: f64| ((unix - t0) * f64::from(BLOCKS_PER_S)).round() as u64;
    let mut bands: Vec<Replay> = sorted
        .into_iter()
        .map(|list| {
            let mut files = list.into_iter();
            Replay {
                next: files.next(),
                files,
                reader: None,
                pushed: 0,
                ended: false,
            }
        })
        .collect();
    for (k, b) in bands.iter_mut().enumerate() {
        if b.next.is_none() {
            s.set.end(k).map_err(|e| anyhow!("{e}"))?;
            b.ended = true;
        }
    }
    let per_minute = 60 * u64::from(BLOCKS_PER_S);
    let minute_of = |slot: u64| ((t0 * f64::from(BLOCKS_PER_S)).round() as u64 + slot) / per_minute;
    let (mut slot, mut ev, mut frames) = (0u64, Vec::new(), Vec::new());
    let mut heard: BTreeSet<usize> = BTreeSet::new();
    let silent = vec![None; bands.len()];
    while bands.iter().any(|b| !b.ended) {
        // a stretch of time without data on any band is left out
        if bands.iter().all(|b| b.reader.is_none()) {
            let next = bands
                .iter()
                .filter_map(|b| b.next.as_ref())
                .map(|f| slot_of(f.start_unix))
                .min();
            let next = next.map_or(slot, |n| n.max(slot));
            if minute_of(next) != minute_of(slot) && !heard.is_empty() {
                let list: Vec<usize> = std::mem::take(&mut heard).into_iter().collect();
                s.status((minute_of(slot) + 1) as f64 * 60.0, &list, &silent)?;
            }
            slot = next;
        }
        for (k, b) in bands.iter_mut().enumerate() {
            if b.ended {
                continue;
            }
            let rate = s.cfg.bands[k].sample_rate;
            if b.reader.is_none() {
                if let Some(f) = b.next.as_ref().filter(|f| slot_of(f.start_unix) <= slot) {
                    let r = IqReader::open(&f.path)
                        .map_err(|e| anyhow!("{}: {e}", f.path.display()))?;
                    let from = b.pushed as f64 / f64::from(rate);
                    if let Some(c) = s.collector.clock_mut(k) {
                        c.anchor(from, f.start_unix);
                    }
                    let name = f
                        .path
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    s.collector.set_source(k, from, &name);
                    b.reader = Some(r);
                    b.next = b.files.next();
                }
            }
            let block = (rate / BLOCKS_PER_S) as usize;
            let mut over = true;
            if let Some(r) = b.reader.as_mut() {
                frames.clear();
                while frames.len() < block {
                    let want = block - frames.len();
                    let n = r.read(&mut frames, want).map_err(|e| anyhow!("{e}"))?;
                    if n == 0 {
                        break;
                    }
                }
                if !frames.is_empty() {
                    s.set.push(k, &frames).map_err(|e| anyhow!("{e}"))?;
                    b.pushed += frames.len() as u64;
                    heard.insert(k);
                }
                over = frames.len() < block;
            }
            // the end of a file, and every block without one, is a gap of unknown length
            if over {
                s.set.gap(k, None).map_err(|e| anyhow!("{e}"))?;
                if b.reader.take().is_some() && b.next.is_none() {
                    s.set.end(k).map_err(|e| anyhow!("{e}"))?;
                    b.ended = true;
                }
            }
        }
        if bands.iter().all(|b| b.ended) {
            break;
        }
        s.set.step(&mut ev).map_err(|e| anyhow!("{e}"))?;
        s.take(&mut ev)?;
        if minute_of(slot + 1) != minute_of(slot) && !heard.is_empty() {
            let list: Vec<usize> = std::mem::take(&mut heard).into_iter().collect();
            s.status(minute_of(slot + 1) as f64 * 60.0, &list, &silent)?;
        }
        slot += 1;
    }
    s.finish(&mut ev)?;
    let list: Vec<usize> = if heard.is_empty() {
        (0..bands.len()).filter(|&k| bands[k].pushed > 0).collect()
    } else {
        heard.into_iter().collect()
    };
    s.status(t0 + slot as f64 / f64::from(BLOCKS_PER_S), &list, &silent)?;
    eprintln!(
        "skim: {} spot line(s) written to {}",
        s.out.written,
        s.out.dir.display()
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------- live

/// Seconds a source may take to open before the attempt counts as failed (it is waited for again, not started again).
const OPEN_WAIT: Duration = Duration::from_secs(10);
/// A band with this much waiting in the set is not drained further: its receiver keeps the frames.
const BACKPRESSURE_S: f64 = 10.0;
/// How often the open spots are written aside.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(10);
/// How often status is written.
const STATUS_EVERY: Duration = Duration::from_secs(60);

type Opened = std::result::Result<Box<dyn IqDevice>, DeviceError>;

/// Opens the source of a band (in a thread of its own, so a helper that never greets does not hold the receiver).
fn open_device(device: &str, want: &Settings) -> Opened {
    let other = |e: String| DeviceError::Other(e);
    let mut src = spec::open_source(device, want.center_hz, want.sample_rate, None, true, None)
        .map_err(|e| other(e.to_string()))?;
    // a file brings its own
    if src.settings.sample_rate != want.sample_rate
        || (src.settings.center_hz - want.center_hz).abs() > 1.0
    {
        return Err(other(format!(
            "the source has {} frames/s at {} Hz, the configuration {} at {}",
            src.settings.sample_rate, src.settings.center_hz, want.sample_rate, want.center_hz
        )));
    }
    (src.factory)()
}

/// A factory that opens the source anew after each loss.
fn factory(device: String, want: Settings) -> DeviceFactory {
    let mut pending: Option<mpsc::Receiver<Opened>> = None;
    Box::new(move || {
        let rx = pending.take().unwrap_or_else(|| {
            let (tx, rx) = mpsc::channel();
            let (device, want) = (device.clone(), want.clone());
            std::thread::spawn(move || {
                let _ = tx.send(open_device(&device, &want));
            });
            rx
        });
        match rx.recv_timeout(OPEN_WAIT) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                pending = Some(rx);
                Err(DeviceError::Other(format!(
                    "no answer in {} s",
                    OPEN_WAIT.as_secs()
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(DeviceError::Disconnected),
        }
    })
}

/// One band that is received.
struct Source {
    rx: Receiver,
    want: Settings,
    /// Frames of the stream so far, lost ones of known number included.
    head: u64,
    state: Option<LinkState>,
    error: String,
    ended: bool,
}

fn source(b: &FileBand) -> Result<Source> {
    let device = b
        .device
        .clone()
        .ok_or_else(|| anyhow!("band {}: no `device` in the configuration", b.name))?;
    let want = Settings {
        center_hz: b.center_hz,
        sample_rate: b.sample_rate,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let cfg = ReceiverConfig {
        ring_frames: 1 << 20,
        ..ReceiverConfig::default()
    };
    let rx = Receiver::spawn(factory(device, want.clone()), want.clone(), cfg)
        .map_err(|e| anyhow!("band {}: {e}", b.name))?;
    Ok(Source {
        rx,
        want,
        head: 0,
        state: None,
        error: String::new(),
        ended: false,
    })
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Takes what band `k` has received into the set; returns the number of frames.
fn pump(s: &mut Session, src: &mut Source, k: usize) -> Result<usize> {
    let rate = f64::from(src.want.sample_rate);
    if src.ended || s.set.queued_s(k).is_some_and(|q| q >= BACKPRESSURE_S) {
        return Ok(0);
    }
    let name = s.cfg.bands[k].name.clone();
    let Session { set, collector, .. } = s;
    let Source {
        rx,
        want,
        head,
        state,
        error,
        ..
    } = src;
    let mut fail = None;
    let got = rx.drain((rate / 2.0) as usize, |p| match p {
        Piece::Frames(f) => {
            let r = set.push(k, f).or_else(|_| set.gap(k, Some(f.len() as u64)));
            if let Err(e) = r {
                fail = Some(e.to_string());
            }
            *head += f.len() as u64;
        }
        Piece::Mark(m) => match m.kind {
            MarkKind::Gap { lost } => {
                if let Err(e) = set.gap(k, lost) {
                    fail = Some(e.to_string());
                }
                match lost {
                    Some(n) => *head += n,
                    None => {
                        if let Some(c) = collector.clock_mut(k) {
                            c.start(*head as f64 / rate);
                        }
                    }
                }
            }
            MarkKind::Retune { center_hz } if (center_hz - want.center_hz).abs() > 1.0 => {
                fail = Some(format!("the source is at {center_hz} Hz"));
            }
            MarkKind::Rate { sample_rate } if sample_rate != want.sample_rate => {
                fail = Some(format!("the source gives {sample_rate} frames/s"));
            }
            MarkKind::State(now) => *state = Some(now),
            _ => {}
        },
    });
    if let Some(e) = fail {
        eprintln!("skim: {name}: {e}; the band is ended");
        set.end(k).map_err(|e| anyhow!("{e}"))?;
        src.ended = true;
        return Ok(got);
    }
    if got > 0 {
        if let Some(c) = collector.clock_mut(k) {
            c.observe(unix_now(), *head as f64 / rate);
        }
        error.clear();
    } else {
        let e = rx.last_error();
        if rx.link_state() == LinkState::Reconnecting && e != *error {
            eprintln!("skim: {name}: {e}; trying again");
            *error = e;
        }
        if rx.link_state() == LinkState::Ended && *state == Some(LinkState::Ended) {
            set.end(k).map_err(|e| anyhow!("{e}"))?;
            src.ended = true;
        }
    }
    Ok(got)
}

/// Sets the flag when a line `q`, `quit` or `stop` comes on stdin (when asked to). The end of stdin does nothing.
fn watch_stdin(wanted: bool) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    if !wanted {
        return stop;
    }
    let s = stop.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if matches!(line.trim(), "q" | "quit" | "stop") {
                s.store(true, Ordering::Relaxed);
                break;
            }
        }
    });
    stop
}

fn minute_line(s: &mut Session, sources: &[Source], written: u64) {
    let st = s.set.status();
    let (mut stations, mut cq) = (0, 0);
    let mut line = String::from("skim:");
    for (k, b) in st.bands.iter().enumerate() {
        let n = s.collector.book().counts(k);
        stations += n.0;
        cq += n.1;
        line.push_str(&format!(
            " {} {}/{}+{} {:.1}s {:?};",
            b.name,
            b.decoded,
            b.found,
            b.waiting,
            b.queued_s,
            sources[k].rx.link_state()
        ));
    }
    eprintln!("{line} stations {stations} (CQ {cq}), spot lines {written}");
}

fn live(a: &LiveArgs) -> Result<()> {
    if a.secs.is_some_and(|t| !(t.is_finite() && t >= 0.0)) {
        bail!("--secs must be a number of seconds from 0");
    }
    let mut s = session(&a.common)?;
    s.out.recover()?;
    let mut sources = s.cfg.bands.iter().map(source).collect::<Result<Vec<_>>>()?;
    let n = sources.len();
    let all: Vec<usize> = (0..n).collect();
    let stop = watch_stdin(a.stdin_stop);
    eprintln!(
        "skim: {n} band(s); Ctrl-C kills the run: the open spots of the last {} s are then added at the next start{}",
        CHECKPOINT_EVERY.as_secs(),
        if a.stdin_stop {
            "; type q and Enter to stop cleanly"
        } else {
            ""
        }
    );
    let start = Instant::now();
    let (mut checkpointed, mut reported) = (start, start);
    let mut ev = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed)
            || a.secs.is_some_and(|t| start.elapsed().as_secs_f64() >= t)
            || sources.iter().all(|x| x.ended)
        {
            break;
        }
        let mut busy = false;
        for (k, src) in sources.iter_mut().enumerate() {
            busy |= pump(&mut s, src, k)? > 0;
        }
        for _ in 0..8 {
            let now = start.elapsed().as_secs_f64();
            if !s.set.step_live(now, &mut ev).map_err(|e| anyhow!("{e}"))? {
                break;
            }
            busy = true;
        }
        s.take(&mut ev)?;
        if checkpointed.elapsed() >= CHECKPOINT_EVERY {
            checkpointed = Instant::now();
            s.out.checkpoint(&s.collector, n)?;
        }
        if reported.elapsed() >= STATUS_EVERY {
            reported = Instant::now();
            report(&mut s, &sources, &all, start)?;
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    s.finish(&mut ev)?;
    report(&mut s, &sources, &all, start)?;
    s.out.drop_checkpoint();
    eprintln!(
        "skim: stopped; {} spot line(s) written to {}",
        s.out.written,
        s.out.dir.display()
    );
    Ok(())
}

/// The status lines of the files and the one on stderr.
fn report(s: &mut Session, sources: &[Source], all: &[usize], start: Instant) -> Result<()> {
    let written = s.out.written;
    minute_line(s, sources, written);
    let (unix, mono) = (unix_now(), start.elapsed().as_secs_f64());
    let silent: Vec<Option<f64>> = s
        .set
        .status()
        .bands
        .iter()
        .map(|b| b.silent_since.map(|t| unix - (mono - t)))
        .collect();
    s.status(unix, all, &silent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-skim-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn spot(call: &str, t: f64) -> (usize, Spot) {
        let s = Spot {
            call: call.into(),
            confidence: 0.9,
            rf_hz: 7_010_000.0,
            t_first: t,
            t_last: t + 5.0,
            n_reads: 1,
            n_tracks: 1,
            snr_db: 12.0,
            wpm: Some(25.0),
            cq: true,
            rtty: false,
            band: Some("40m".into()),
            file: "live".into(),
            tracks: vec!["40m:1".into()],
            gaps: false,
        };
        (0, s)
    }

    #[test]
    fn days_are_utc_and_a_cut_line_is_ended_before_appending() {
        assert_eq!(day(0.0), "1970-01-01");
        assert_eq!(day(1_767_225_599.9), "2025-12-31");
        assert_eq!(day(1_767_225_600.0), "2026-01-01");
        let d = dir("cut");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("spots-2026-01-01.jsonl"), "{\"call\":\"cu").unwrap();
        let mut o = Output::new(d.clone(), 1).unwrap();
        o.spots(vec![spot("SP9ABC", 1_767_225_600.0)]).unwrap();
        o.spots(vec![spot("DL1XYZ", 1_767_225_601.0)]).unwrap();
        let text = std::fs::read_to_string(d.join("spots-2026-01-01.jsonl")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(spot_key(lines[0]).is_none());
        assert_eq!(spot_key(lines[1]).unwrap().0 .0, "SP9ABC");
        assert_eq!((o.written, o.fresh[0]), (2, 2));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_killed_run_gives_its_open_spots_to_the_next_one_once() {
        let d = dir("recover");
        let t = 1_767_225_600.25;
        let mut o = Output::new(d.clone(), 1).unwrap();
        // SP9ABC had been written already, DL1XYZ had not
        o.spots(vec![spot("SP9ABC", t)]).unwrap();
        let lines: String = [spot("SP9ABC", t), spot("DL1XYZ", t + 1.0)]
            .iter()
            .map(|s| serde_json::to_string(&s.1).unwrap() + "\n")
            .collect();
        std::fs::write(d.join(CHECKPOINT), lines).unwrap();
        o.recover().unwrap();
        o.recover().unwrap();
        let text = std::fs::read_to_string(d.join("spots-2026-01-01.jsonl")).unwrap();
        let calls: Vec<String> = text.lines().map(|l| spot_key(l).unwrap().0 .0).collect();
        assert_eq!(calls, ["SP9ABC", "DL1XYZ"]);
        assert!(!d.join(CHECKPOINT).exists());
        o.checkpoint(&Collector::new(&[], 1), 0).unwrap();
        assert!(d.join(CHECKPOINT).exists());
        o.drop_checkpoint();
        assert!(!d.join(CHECKPOINT).exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
