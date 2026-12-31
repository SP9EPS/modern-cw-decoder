//! `cw-cli sdr`: live IQ reception from the command line (M44, T44.7): `list`, `info`, `watch`, `record` and `decode`.
//! A device is a spec: `sim[:noise=0.01,seed=1,tone=600/0.5+1400/0.3/200/200,cw=700/0.3/20/CQ DE DL1ABC K]` (tones at `center + offset` Hz,
//! amplitude, optionally on/off in ms; stations with their speed in WPM and their text, which holds no comma and no plus), `file:PATH` (a
//! recording, played as fast as it is read, or in real time with `--realtime`) or
//! `helper:PROGRAM [ARGS]` (a program speaking CWIQ/1, e.g. `cw-sdr-sim --realtime`); `helper` alone is the `cw-sdr-soapy` of this program,
//! in the folder `sdr` beside it or next to it.
//! Lengths (`--secs`) are seconds of the stream, not of the clock.

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use cw_engine::{AudioSource, DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat as FileFormat};
use cw_iq::live::{LiveConfig, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sdr::band::BandRunner;
use cw_sdr::rx::SdrAudioSource;
use cw_sdr::spec;
use cw_sdr::{LinkState, Receiver, ReceiverConfig, Settings};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Arguments of `sdr`.
#[derive(Args)]
pub struct SdrArgs {
    #[command(subcommand)]
    cmd: SdrCmd,
}

#[derive(Subcommand)]
enum SdrCmd {
    /// What can be used: the kinds of devices, and the devices a helper offers.
    List(ListArgs),
    /// Open a device, print what it is and the settings it takes.
    Info(DevArgs),
    /// Show the level, the losses and the link once per second of the stream.
    Watch(WatchArgs),
    /// Record the stream to an IQ file (WAV, with `.xattr`).
    Record(RecordArgs),
    /// Decode the stream: mode `receiver` (audio of a dial frequency) or `band` (all signals).
    Decode(DecodeArgs),
}

#[derive(Args)]
struct ListArgs {
    /// A helper to ask for its devices: `helper` (the SDR helper that came with this program) or `helper:PROGRAM [ARGS]`.
    #[arg(long)]
    device: Option<String>,
}

#[derive(Args, Clone)]
struct DevArgs {
    /// `sim[:...]`, `file:PATH`, `helper` (the SDR helper that came with this program) or `helper:PROGRAM [ARGS]`.
    #[arg(long, default_value = "sim")]
    device: String,
    /// Frames per second (`sim` and `helper`; a file brings its own).
    #[arg(long, default_value_t = 96_000)]
    rate: u32,
    /// Centre frequency, Hz (`sim` and `helper`; a file brings its own).
    #[arg(long, default_value_t = 7_010_000.0)]
    center: f64,
    /// Gain in dB (devices that have one).
    #[arg(long)]
    gain: Option<f32>,
    /// Pace a `sim` or `file` device at the sample rate.
    #[arg(long)]
    realtime: bool,
    /// The device of a helper (default: the first it lists).
    #[arg(long)]
    label: Option<String>,
    /// Seconds to wait for the device (and a helper's greeting) before giving up with a message.
    #[arg(long, default_value_t = 10.0)]
    open_timeout: f64,
}

#[derive(Args)]
struct WatchArgs {
    #[command(flatten)]
    dev: DevArgs,
    /// Seconds of the stream to watch.
    #[arg(long, default_value_t = 5.0)]
    secs: f64,
}

#[derive(Args)]
struct RecordArgs {
    #[command(flatten)]
    dev: DevArgs,
    /// The file to write (`NAME.wav`; `NAME.wav.xattr` next to it).
    #[arg(long)]
    out: PathBuf,
    /// Seconds of the stream to record.
    #[arg(long, default_value_t = 10.0)]
    secs: f64,
    /// Sample format of the file: `s16` or `f32`.
    #[arg(long, default_value = "s16")]
    format: String,
}

#[derive(Args)]
struct DecodeArgs {
    #[command(flatten)]
    dev: DevArgs,
    /// `receiver` (one dial frequency, the engine reads its audio) or `band` (every signal in the band, one decoder each).
    #[arg(long, default_value = "band")]
    mode: String,
    /// Seconds of the stream to decode.
    #[arg(long, default_value_t = 30.0)]
    secs: f64,
    /// Dial frequency, Hz (mode `receiver`): a signal at `dial + f` is heard as `f` Hz (150 to 3850).
    #[arg(long)]
    tune: Option<f64>,
    /// With `receiver`: decode every signal of the audio instead of the one at `--pitch`.
    #[arg(long)]
    multi: bool,
    /// With `receiver`: the tone to decode, Hz.
    #[arg(long, default_value_t = 700.0)]
    pitch: f64,
    /// With `band`: the model directory.
    #[arg(long, default_value = cw_iq::trackdec::DEFAULT_MODEL_DIR)]
    model: PathBuf,
    /// With `band`: most tracks decoded at once; defaults to the budget for this machine.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_tracks: Option<u32>,
    /// With `band`: decode RTTY instead of CW.
    #[arg(long)]
    rtty: bool,
}

/// The `--open-timeout` as a duration (0 to 3600 s).
fn open_timeout(a: &DevArgs) -> Result<Duration> {
    if !(a.open_timeout.is_finite() && (0.0..=3600.0).contains(&a.open_timeout)) {
        bail!(
            "--open-timeout: {} is not between 0 and 3600 seconds",
            a.open_timeout
        );
    }
    Ok(Duration::from_secs_f64(a.open_timeout))
}

/// Opens the source; a helper that never greets us ends the wait with a message instead of hanging.
fn source(a: &DevArgs) -> Result<spec::Source> {
    let limit = open_timeout(a)?;
    let (device, label) = (a.device.clone(), a.label.clone());
    let (center, rate, gain, realtime) = (a.center, a.rate, a.gain, a.realtime);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = spec::open_source(&device, center, rate, gain, realtime, label.as_deref());
        let _ = tx.send(r);
    });
    match rx.recv_timeout(limit) {
        Ok(r) => Ok(r?),
        Err(_) => bail!(
            "device {}: no answer in {:.0} s (is the helper a CWIQ/1 program?)",
            a.device,
            a.open_timeout
        ),
    }
}

/// Waits until the device thread has opened the device, so that a wrong `--label` or a device that cannot be opened is
/// said at once instead of being retried for ever.
fn wait_open(rx: &Receiver, limit: Duration) -> Result<()> {
    let t0 = Instant::now();
    loop {
        match rx.link_state() {
            LinkState::Running | LinkState::Ended => return Ok(()),
            LinkState::Reconnecting | LinkState::NotResponding => {
                let e = rx.last_error();
                bail!(
                    "cannot open the device: {}",
                    if e.is_empty() { "no answer" } else { &e }
                );
            }
            LinkState::Connecting => {}
        }
        if t0.elapsed() >= limit {
            let e = rx.last_error();
            bail!(
                "cannot open the device: no answer in {:.0} s{}",
                limit.as_secs_f64(),
                if e.is_empty() {
                    String::new()
                } else {
                    format!(" ({e})")
                }
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn receiver(a: &DevArgs) -> Result<(Receiver, Settings)> {
    receiver_with_ring(a, |_| 1 << 20)
}

/// The receiver of `a` with a ring of `ring(rate)` frames.
fn receiver_with_ring(a: &DevArgs, ring: impl Fn(u32) -> usize) -> Result<(Receiver, Settings)> {
    let limit = open_timeout(a)?;
    let s = source(a)?;
    let cfg = ReceiverConfig {
        ring_frames: ring(s.settings.sample_rate),
        lossless: s.lossless,
        ..ReceiverConfig::default()
    };
    let settings = s.settings.clone();
    let rx = Receiver::spawn(s.factory, s.settings, cfg).map_err(|e| anyhow!("{e}"))?;
    wait_open(&rx, limit)?;
    Ok((rx, settings))
}

/// Entry point of `sdr`.
pub fn run(args: &SdrArgs) -> Result<()> {
    match &args.cmd {
        SdrCmd::List(a) => list(a),
        SdrCmd::Info(a) => info(a),
        SdrCmd::Watch(a) => watch(a),
        SdrCmd::Record(a) => record(a),
        SdrCmd::Decode(a) => decode(a),
    }
}

fn list(a: &ListArgs) -> Result<()> {
    println!("kinds: sim[:noise=,seed=,tone=OFFSET/AMP[/ON_MS/OFF_MS][+...],cw=OFFSET/AMP/WPM/TEXT[+...]]  file:PATH  helper  helper:PROGRAM [ARGS]");
    if let Some(d) = &a.device {
        if d != "helper" && !d.starts_with("helper:") {
            bail!("list --device takes helper or helper:PROGRAM [ARGS]");
        }
        let mut remote = spec::spawn_device_helper(d)?;
        println!("helper: {}", remote.helper());
        for e in remote.list().map_err(|e| anyhow!("helper: {e}"))? {
            println!("device: {}  {}", e.label, e.name);
        }
    }
    Ok(())
}

fn info(a: &DevArgs) -> Result<()> {
    let s = source(a)?;
    let mut f = s.factory;
    let mut dev = f().map_err(|e| anyhow!("{e}"))?;
    let d = dev.describe();
    let got = dev.start(&s.settings).map_err(|e| anyhow!("{e}"))?;
    dev.stop();
    println!(
        "{}",
        serde_json::json!({
            "name": d.name,
            "sample_rates": d.sample_rates,
            "center_range_hz": [d.center_range_hz.0, d.center_range_hz.1],
            "center_hz": got.center_hz,
            "sample_rate": got.sample_rate,
            "gain_db": got.gain_db,
        })
    );
    Ok(())
}

fn db(p: f64) -> f64 {
    10.0 * p.max(1e-20).log10()
}

fn watch(a: &WatchArgs) -> Result<()> {
    let (mut rx, s) = receiver(&a.dev)?;
    let want = (a.secs * f64::from(s.sample_rate)) as u64;
    let (mut total, mut sec, mut sum, mut n, mut peak) = (0u64, 0u64, 0f64, 0u64, 0f32);
    let t0 = Instant::now();
    while total < want && t0.elapsed() < Duration::from_secs_f64(a.secs * 4.0 + 30.0) {
        let got = rx.drain(1 << 16, |p| {
            if let cw_sdr::Piece::Frames(f) = p {
                for &(i, q) in f {
                    sum += f64::from(i * i + q * q);
                    peak = peak.max(i.abs()).max(q.abs());
                }
                n += f.len() as u64;
            }
        });
        total += got as u64;
        while n >= u64::from(s.sample_rate) {
            // one line per second of the stream (the block that crosses the second is counted whole)
            sec += 1;
            let c = rx.counters().snapshot();
            println!(
                "t={sec} s frames={} lost={} drops={} level={:.1} dBFS peak={:.1} dBFS link={:?}",
                c.frames,
                c.lost_frames,
                c.ring_drops,
                db(sum / n as f64),
                db(f64::from(peak * peak)),
                rx.link_state()
            );
            sum = 0.0;
            peak = 0.0;
            n -= u64::from(s.sample_rate).min(n);
            if n < u64::from(s.sample_rate) {
                n = 0;
            }
        }
        if got == 0 {
            if rx.link_state() == LinkState::Ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    Ok(())
}

fn record(a: &RecordArgs) -> Result<()> {
    let fmt = match a.format.as_str() {
        "s16" => FileFormat::S16,
        "f32" => FileFormat::F32,
        o => bail!("--format: `{o}` is not s16 or f32"),
    };
    let (mut rx, s) = receiver(&a.dev)?;
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .ok();
    let spec = IqHeader {
        sample_rate: s.sample_rate,
        format: fmt,
        center_hz: Some(s.center_hz),
        start_unix: start,
    };
    let mut xattr = BTreeMap::new();
    xattr.insert("source".to_string(), "cw-cli sdr record".to_string());
    xattr.insert("device".to_string(), a.dev.device.clone());
    let mut w = IqWriter::create(&a.out, &spec, xattr).map_err(|e| anyhow!("{e}"))?;
    let want = (a.secs * f64::from(s.sample_rate)) as u64;
    let (mut total, mut gaps) = (0u64, 0u64);
    let mut err: Option<anyhow::Error> = None;
    let t0 = Instant::now();
    while total < want
        && err.is_none()
        && t0.elapsed() < Duration::from_secs_f64(a.secs * 4.0 + 30.0)
    {
        let mut chunk: Vec<(f32, f32)> = Vec::new();
        let got = rx.drain(1 << 16, |p| match p {
            cw_sdr::Piece::Frames(f) => {
                let room = (want - total) as usize - chunk.len();
                chunk.extend_from_slice(&f[..f.len().min(room)]);
            }
            cw_sdr::Piece::Mark(m) => {
                if matches!(m.kind, cw_sdr::MarkKind::Gap { .. }) {
                    gaps += 1;
                }
            }
        });
        if let Err(e) = w.write(&chunk) {
            err = Some(anyhow!("{e}"));
        }
        total += chunk.len() as u64;
        if got == 0 {
            if rx.link_state() == LinkState::Ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let frames = w.finish().map_err(|e| anyhow!("{e}"))?;
    if let Some(e) = err {
        return Err(e);
    }
    let c = rx.counters().snapshot();
    println!(
        "recorded {frames} frames ({:.1} s) to {}; gaps {gaps}, lost {}",
        frames as f64 / f64::from(s.sample_rate),
        a.out.display(),
        c.lost_frames
    );
    Ok(())
}

fn decode(a: &DecodeArgs) -> Result<()> {
    match a.mode.as_str() {
        "receiver" if a.rtty => bail!("--rtty requires --mode band"),
        "receiver" => decode_receiver(a),
        "band" => decode_band(a),
        o => bail!("--mode: `{o}` is not receiver or band"),
    }
}

fn decode_receiver(a: &DecodeArgs) -> Result<()> {
    let tune = a
        .tune
        .ok_or_else(|| anyhow!("--tune HZ (the dial frequency) is needed in mode receiver"))?;
    let (rx, s) = receiver(&a.dev)?;
    let mut src = SdrAudioSource::new(rx, tune, true).map_err(|e| anyhow!("{e}"))?;
    let mode = if a.multi {
        Mode::Multi { max_channels: 8 }
    } else {
        Mode::Fixed { freq_hz: a.pitch }
    };
    let mut eng = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .map_err(|e| anyhow!("{e}"))?;
    let want = (a.secs * 8000.0) as u64;
    let (mut buf, mut ev, mut audio_n) = (vec![0.0f32; 4096], Vec::new(), 0u64);
    let mut text: BTreeMap<u32, Vec<cw_core::decoder::DecodedChar>> = BTreeMap::new();
    let t0 = Instant::now();
    while audio_n < want
        && !src.is_finished()
        && t0.elapsed() < Duration::from_secs_f64(a.secs * 4.0 + 30.0)
    {
        let k = src.read(&mut buf);
        if let Some(filled_s) = src.take_hole() {
            eng.sound_hole(filled_s);
        }
        if k == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let k = k.min((want - audio_n) as usize);
        eng.push_audio(&buf[..k], &mut ev);
        audio_n += k as u64;
        collect(&mut ev, &mut text);
    }
    eng.finish(&mut ev);
    collect(&mut ev, &mut text);
    if let Some(e) = src.error() {
        bail!("{e}");
    }
    for (ch, v) in &text {
        println!(
            "channel {ch}: {}",
            cw_core::decoder::chars_to_string(v).trim()
        );
    }
    println!(
        "tuned {:.0} Hz (centre {:.0} Hz, {} frames/s), {:.1} s decoded",
        tune,
        s.center_hz,
        s.sample_rate,
        audio_n as f64 / 8000.0
    );
    Ok(())
}

fn collect(
    ev: &mut Vec<EngineEvent>,
    text: &mut BTreeMap<u32, Vec<cw_core::decoder::DecodedChar>>,
) {
    for e in ev.drain(..) {
        if let EngineEvent::Char { channel, ch } = e {
            text.entry(channel).or_default().push(ch);
        }
    }
}

fn decode_band(a: &DecodeArgs) -> Result<()> {
    let model = if a.rtty {
        None
    } else {
        Some(load_model(&a.model).map_err(|e| anyhow!("model {}: {e}", a.model.display()))?)
    };
    // the ring of the band mode holds 4 s, as in the program: a late step loses nothing while the regulator lowers the budget
    let (rx, s) = receiver_with_ring(&a.dev, |rate| {
        (4 * rate as usize).next_power_of_two().max(1 << 19)
    })?;
    let mut cfg = LiveConfig::new(s.sample_rate, Some(s.center_hz));
    let cores = cw_iq::capacity::local_cores();
    let budget = cw_iq::capacity::Budget::band(cores);
    cfg.max_tracks = a
        .max_tracks
        .map_or(budget.default, |n| n as usize)
        .min(budget.max);
    cfg.hits_kept = Some(cw_iq::live::CONTINUOUS_HITS_KEPT);
    cfg.rtty_only = a.rtty;
    let mut runner = BandRunner::with_workers(rx, cfg, model, cw_iq::capacity::band_workers(cores))
        .map_err(|e| anyhow!("{e}"))?;
    let want = (a.secs * f64::from(s.sample_rate)) as u64;
    let (mut total, mut ev) = (0u64, Vec::new());
    let mut rtty_words = BTreeMap::new();
    let t0 = Instant::now();
    while total < want && t0.elapsed() < Duration::from_secs_f64(a.secs * 4.0 + 60.0) {
        let n = runner.pump(8192, &mut ev);
        // a live source that falls behind gets fewer decoders (a file is never regulated)
        runner.regulate(t0.elapsed().as_secs_f64());
        total += n as u64;
        print_events(&mut ev, &mut rtty_words);
        if n == 0 {
            if runner.receiver().link_state() == LinkState::Ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    if let Some(e) = runner.error() {
        bail!("{e}");
    }
    let mut ev = Vec::new();
    runner.finish(&mut ev).map_err(|e| anyhow!("{e}"))?;
    print_events(&mut ev, &mut rtty_words);
    println!(
        "{} tracks found in {:.1} s",
        runner.band().found_tracks(),
        runner.band().time_s()
    );
    Ok(())
}

fn print_events(ev: &mut Vec<LiveEvent>, rtty_words: &mut BTreeMap<u32, String>) {
    for e in ev.drain(..) {
        match e {
            LiveEvent::Opened {
                track,
                rf_hz,
                snr_db,
                ..
            } => {
                println!(
                    "track {track} opened{} snr {snr_db:.0} dB",
                    rf_hz.map_or(String::new(), |f| format!(" at {f:.0} Hz"))
                );
            }
            LiveEvent::Moved { track, rf_hz, .. } => {
                if let Some(f) = rf_hz {
                    println!("track {track} is at {f:.0} Hz now");
                }
            }
            LiveEvent::Closed { track, reason, tx } => {
                if let Some(word) = rtty_words.remove(&track) {
                    print_rtty_word(track, &word);
                }
                for t in tx {
                    println!(
                        "track {track} [{:.1}-{:.1} s] {}",
                        t.t_start, t.t_end, t.text
                    );
                }
                println!("track {track} closed ({reason:?})");
            }
            LiveEvent::Skipped { track, snr_db, .. } => {
                println!("track {track} skipped (no free decoder) snr {snr_db:.0} dB")
            }
            LiveEvent::Gap { at_s, lost } => println!("gap at {at_s:.1} s ({lost:?} frames)"),
            LiveEvent::Retune { at_s, center_hz } => {
                println!("retune at {at_s:.1} s to {center_hz:.0} Hz")
            }
            LiveEvent::RttyInfo {
                track,
                shift_hz,
                baud,
            } => println!("track {track} is RTTY, {baud} Bd, shift {shift_hz:.0} Hz"),
            LiveEvent::Engine(e) if e.track >= cw_iq::rttyband::RTTY_ID_BASE => {
                let EngineEvent::Char { ch, .. } = e.event else {
                    continue;
                };
                let Some(text) = cw_core::token::token_str(ch.token) else {
                    continue;
                };
                let word = rtty_words.entry(e.track).or_default();
                let space = ch.token == cw_core::token::SPACE;
                if !space {
                    word.push_str(text);
                }
                if space || word.len() >= 80 {
                    print_rtty_word(e.track, word);
                    word.clear();
                }
            }
            LiveEvent::Engine(_) => {}
        }
    }
}

fn print_rtty_word(track: u32, word: &str) {
    if !word.is_empty() {
        println!("track {track} RTTY {word}");
    }
}
