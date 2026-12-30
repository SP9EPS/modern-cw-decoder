//! `cw-cli listen`: decode live sound card input (or a WAV file) until the process is stopped.
//!
//! Output: decoded text on stdout, optionally to a TNC port (`--tnc-port`) and to a JSON Lines
//! event log (`--events-out`, SPEC §12.5) with a UTC anchor every minute of stream time.

use anyhow::{bail, Context, Result};
use clap::Args;
use cw_cli::cmd_decode::TncOut;
use cw_cli::engine_args::{EngineArgs, ModeArg};
use cw_cli::spots_out::{SpotsArgs, SpotsOut};
use cw_core::token::token_str;
use cw_engine::utc::utc_parse;
use cw_engine::wav::read_wav;
use cw_engine::{
    AudioSource, Engine, EngineEvent, EventLog, FileSource, LogHeader, EVENTLOG_VERSION,
};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const READ_BLOCK: usize = 4096;
const IDLE_SLEEP: Duration = Duration::from_millis(5);

/// Arguments of `listen`.
#[derive(Args)]
pub struct ListenArgs {
    #[command(flatten)]
    eng: EngineArgs,
    /// Decode this WAV file instead of the sound card (as fast as possible, or at playback speed
    /// with `--realtime`); for tests and for replaying a recording.
    #[arg(long, value_name = "WAV", conflicts_with = "device")]
    from_file: Option<PathBuf>,
    /// With `--from-file`: hand out samples at playback speed.
    #[arg(long, requires = "from_file")]
    realtime: bool,
    /// Input device name (default: the system default input); needs the `audio` feature.
    #[arg(long)]
    device: Option<String>,
    /// Also write the decoded text to this serial port (TNC engine, as in `decode`). Not with
    /// `--mode multi`.
    #[arg(long, value_name = "PORT")]
    tnc_port: Option<String>,
    /// Write the event log (JSON Lines, SPEC §12.5) here; an existing file is not overwritten.
    #[arg(long, value_name = "FILE")]
    events_out: Option<PathBuf>,
    /// With `--from-file`: UTC of the first sample (`2026-11-28T00:00:00Z`); anchors then follow
    /// the file's own clock. Without it a file gives no anchors. Live input uses the system clock.
    #[arg(long, value_name = "ISO", requires = "from_file")]
    start_utc: Option<String>,
    #[command(flatten)]
    spots: SpotsArgs,
}

/// The TNC port of `listen`: problems of the port do not stop the decoding. They are reported once
/// per outage on stderr; the port is opened again by itself (N1MM restarted, USB adapter replugged)
/// and text of the time in between is not sent (T12.6: the port is written by a helper thread).
pub(crate) struct TncGuard {
    out: TncOut,
}

impl TncGuard {
    /// A guard over the port `out`.
    pub fn new(out: TncOut) -> Self {
        TncGuard { out }
    }

    /// Whether the port is not open now.
    #[cfg(all(test, target_os = "linux"))]
    pub fn is_down(&self) -> bool {
        !self.out.is_open()
    }

    fn event(&mut self, e: &EngineEvent) {
        self.out.write(e).ok();
    }

    fn tick(&mut self, now_s: f64) {
        self.out.tick(now_s).ok();
    }

    fn finish(&mut self) {
        self.out.finish().ok();
    }
}

/// Where the results of `listen_loop` go.
pub(crate) struct Sinks {
    /// The text output (stdout).
    pub text: Box<dyn Write>,
    /// The TNC port.
    pub tnc: Option<TncGuard>,
    /// The event log.
    pub log: Option<EventLog<Box<dyn Write>>>,
    /// Prefix every change of channel with `[id freq Hz]` (several channels share the output).
    pub multi: bool,
    /// The spot outputs (`--spots-out`, `--spots-port`), if asked for.
    pub spots: Option<SpotsOut>,
    last_channel: Option<u32>,
    freqs: Vec<(u32, f64)>,
}

impl Sinks {
    /// Sinks writing text to `text`, to the TNC port and to the log if given.
    pub fn new(
        text: Box<dyn Write>,
        tnc: Option<TncGuard>,
        log: Option<EventLog<Box<dyn Write>>>,
        multi: bool,
    ) -> Self {
        Sinks {
            text,
            tnc,
            log,
            multi,
            spots: None,
            last_channel: None,
            freqs: Vec::new(),
        }
    }

    fn anchor(&mut self, t_stream: f64, unix_s: f64) -> Result<()> {
        if let Some(l) = self.log.as_mut() {
            l.anchor(t_stream, unix_s)
                .context("writing the event log")?;
        }
        Ok(())
    }

    fn events(&mut self, events: &[EngineEvent]) -> Result<()> {
        for e in events {
            if let Some(l) = self.log.as_mut() {
                l.write(e).context("writing the event log")?;
            }
            if let Some(t) = self.tnc.as_mut() {
                t.event(e);
            }
            match e {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => self.freqs.push((*channel, *freq_hz)),
                EngineEvent::Char { channel, ch } => {
                    let mut out = String::new();
                    if self.multi && self.last_channel != Some(*channel) {
                        if self.last_channel.is_some() {
                            out.push('\n');
                        }
                        let f = self.freqs.iter().rev().find(|x| x.0 == *channel);
                        out.push_str(&match f {
                            Some((_, hz)) => format!("[{channel} {hz:.0} Hz] "),
                            None => format!("[{channel}] "),
                        });
                    }
                    self.last_channel = Some(*channel);
                    out.push_str(token_str(ch.token).unwrap_or("?"));
                    self.text.write_all(out.as_bytes())?;
                    self.text.flush()?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn tick(&mut self, now_s: f64) -> Result<()> {
        if let Some(t) = self.tnc.as_mut() {
            t.tick(now_s);
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if let Some(t) = self.tnc.as_mut() {
            t.finish();
        }
        if let Some(sp) = self.spots.take() {
            sp.finish()?;
        }
        if self.last_channel.is_some() {
            self.text.write_all(b"\n")?;
        }
        self.text.flush()?;
        if let Some(l) = self.log.take() {
            l.finish().context("writing the event log")?;
        }
        Ok(())
    }
}

/// Feeds `source` to `engine` until `stop` is set or a finished source is empty, and sends what
/// the engine reports to `sinks`. `clock(stream_time_s)` gives the UTC (Unix seconds) of the
/// moment it is called, or `None` for "no clock": an anchor is written at stream time 0 and then
/// every [`ANCHOR_PERIOD_S`] of stream time. The anchor is read after the block that brought
/// the stream to that time left the source's queue, so UTC runs ahead of the true instant by
/// the queue delay (tens of milliseconds). Ends the engine and the sinks cleanly.
pub(crate) fn listen_loop(
    source: &mut dyn AudioSource,
    engine: &mut Engine,
    sinks: &mut Sinks,
    clock: &mut dyn FnMut(f64) -> Option<f64>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut events = Vec::new();
    let mut buf = vec![0.0f32; READ_BLOCK];
    let mut anchors = cw_engine::AnchorSchedule::default();
    while !stop.load(Ordering::Relaxed) {
        let t = engine.stream_time_s();
        if anchors.due(t) {
            if let Some(unix_s) = clock(t) {
                sinks.anchor(t, unix_s)?;
            }
        }
        let n = source.read(&mut buf);
        if n > 0 {
            events.clear();
            engine.push_audio(&buf[..n], &mut events);
            sinks.events(&events)?;
            sinks.tick(engine.stream_time_s())?;
            if let Some(sp) = sinks.spots.as_mut() {
                sp.block(&events, &engine.channels_shown(), engine.stream_time_s())?;
            }
        } else if source.is_finished() {
            break;
        } else {
            std::thread::sleep(IDLE_SLEEP);
        }
    }
    events.clear();
    if stop.load(Ordering::Relaxed) {
        engine.end_here(); // the operator ends it, maybe in the middle of a word
    }
    engine.finish(&mut events);
    sinks.events(&events)?;
    if let Some(sp) = sinks.spots.as_mut() {
        sp.block(&events, &[], engine.stream_time_s())?;
    }
    sinks.finish()
}

#[cfg(feature = "audio")]
/// Seconds since 1970 by the system clock (0 if the clock is before 1970).
pub(crate) fn system_unix_s() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Run the command.
pub fn run(a: &ListenArgs) -> Result<()> {
    if a.tnc_port.is_some() && matches!(a.eng.mode, ModeArg::Multi) {
        bail!("--tnc-port needs --mode fixed or single (one text stream per port)");
    }
    let start_utc = match &a.start_utc {
        Some(t) => Some(utc_parse(t).with_context(|| {
            format!("--start-utc must look like 2026-11-28T00:00:00Z (UTC, from 1970), got '{t}'")
        })?),
        None => None,
    };
    // the source, its sample rate and how it tells the time
    let mut source: Box<dyn AudioSource>;
    let rate: u32;
    let source_name: String;
    let mut clock: Box<dyn FnMut(f64) -> Option<f64>>;
    #[cfg(feature = "audio")]
    let mut _capture = None;
    if let Some(path) = &a.from_file {
        let (audio, r) = read_wav(path).with_context(|| format!("reading {}", path.display()))?;
        rate = r;
        source = Box::new(FileSource::new(audio, r, a.realtime));
        source_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        clock = Box::new(move |t| start_utc.map(|u| u as f64 + t));
    } else {
        #[cfg(feature = "audio")]
        {
            let (capture, ring) =
                cw_audio::Capture::start(a.device.as_deref()).context("opening the input")?;
            rate = capture.sample_rate();
            let mut ring = ring;
            source = Box::new(FnSource(move |buf: &mut [f32]| {
                let n = ring.slots().min(buf.len());
                let mut done = 0;
                while done < n {
                    match ring.pop() {
                        Ok(s) => {
                            buf[done] = s;
                            done += 1;
                        }
                        Err(_) => break,
                    }
                }
                done
            }));
            _capture = Some(capture);
            source_name = "live".into();
            clock = Box::new(|_| Some(system_unix_s()));
        }
        #[cfg(not(feature = "audio"))]
        {
            bail!("this build has no sound card support (build with --features audio) or give --from-file");
        }
    }
    let _ = &a.device;
    let config = a.eng.engine_config(rate)?;
    a.eng
        .guard
        .check_multi(matches!(a.eng.mode, cw_cli::engine_args::ModeArg::Multi))?;
    a.eng
        .qrn
        .check_multi(matches!(a.eng.mode, cw_cli::engine_args::ModeArg::Multi))?;
    a.eng.prosign.check_decoder(matches!(
        a.eng.decoder,
        cw_cli::engine_args::DecoderArg::Neural
    ))?;
    let mut engine = Engine::new(config).context("creating engine")?;
    if let Some(rule) = a.eng.prosign.rule()? {
        engine.set_prosign_rule(Some(rule));
    }
    if let Some(cfg) = a.eng.guard.config()? {
        engine.set_copy_guard(Some(cfg));
    }
    if let Some(cfg) = a.eng.qrn.config()? {
        engine.set_qrn_guard(Some(cfg));
    }
    let tnc = match &a.tnc_port {
        Some(name) => Some(TncGuard::new(TncOut::open_live(name)?)),
        None => None,
    };
    let log = match &a.events_out {
        Some(path) => {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| {
                    format!(
                        "creating {} (an existing log is never overwritten)",
                        path.display()
                    )
                })?;
            let header = LogHeader {
                version: EVENTLOG_VERSION,
                sample_rate: rate,
                source: source_name,
                mode: a.eng.mode_name().into(),
                decoder: a.eng.decoder_name().into(),
            };
            Some(EventLog::new(Box::new(file) as Box<dyn Write>, &header)?)
        }
        None => None,
    };
    let mut sinks = Sinks::new(
        Box::new(std::io::stdout()),
        tnc,
        log,
        matches!(a.eng.mode, ModeArg::Multi),
    );
    // a file is decoded faster than real time: the spots are paced and the decoding waits for a logger
    let replay = a.from_file.is_some();
    #[cfg(feature = "audio")]
    let live_start = system_unix_s();
    #[cfg(not(feature = "audio"))]
    let live_start = 0.0;
    sinks.spots = a.spots.open(
        start_utc.map_or(if replay { 0.0 } else { live_start }, |u| u as f64),
        replay,
    )?;
    if replay {
        if let Some(sp) = sinks.spots.as_ref() {
            sp.wait_for_logger();
        }
    }
    // stopped by ending the process (no signal handling, SPEC §13 has no crate for it)
    let stop = AtomicBool::new(false);
    listen_loop(&mut *source, &mut engine, &mut sinks, &mut *clock, &stop)?;
    #[cfg(feature = "audio")]
    if let Some(c) = &_capture {
        if let Some(e) = c.last_error() {
            eprintln!("stream error: {e}");
        }
        if c.overruns() > 0 {
            eprintln!("dropped samples: {}", c.overruns());
        }
    }
    Ok(())
}

/// An audio source made of a function that fills the buffer (the capture ring's consumer is
/// used through a closure, so this crate needs no `rtrb` dependency of its own).
#[cfg(feature = "audio")]
struct FnSource<F: FnMut(&mut [f32]) -> usize + Send>(F);

#[cfg(feature = "audio")]
impl<F: FnMut(&mut [f32]) -> usize + Send> AudioSource for FnSource<F> {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        (self.0)(buf)
    }

    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_engine::eventlog::{anchors, read_log, stream_to_unix, LogRecord, ANCHOR_PERIOD_S};
    use cw_engine::{DecoderKind, EngineConfig, Mode};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn engine() -> Engine {
        Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 700.0 },
            decoder: DecoderKind::Classic,
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap()
    }

    fn header() -> LogHeader {
        LogHeader {
            version: EVENTLOG_VERSION,
            sample_rate: 8000,
            source: "test".into(),
            mode: "fixed".into(),
            decoder: "classic".into(),
        }
    }

    fn sinks(log: &Shared) -> Sinks {
        let w: Box<dyn Write> = Box::new(log.clone());
        Sinks::new(
            Box::new(Shared::default()),
            None,
            Some(EventLog::new(w, &header()).unwrap()),
            false,
        )
    }

    /// A source that has nothing to give and never ends (a quiet live input); it tells of every read.
    struct Quiet(std::sync::mpsc::Sender<()>);
    impl AudioSource for Quiet {
        fn read(&mut self, _: &mut [f32]) -> usize {
            self.0.send(()).ok();
            0
        }
        fn is_finished(&self) -> bool {
            false
        }

        fn take_discontinuity(&mut self) -> bool {
            false
        }

        fn take_hole(&mut self) -> Option<f64> {
            None
        }
    }

    #[test]
    fn anchors_every_minute_follow_a_drifting_clock() {
        // 125 s of silence; the sound card clock runs 100 ppm slow against UTC
        let mut src = FileSource::new(vec![0.0; 125 * 8000], 8000, false);
        let log = Shared::default();
        let mut s = sinks(&log);
        let start = 1_795_824_000.0;
        let mut clock = |t: f64| Some(start + t * (1.0 + 100e-6));
        listen_loop(
            &mut src,
            &mut engine(),
            &mut s,
            &mut clock,
            &AtomicBool::new(false),
        )
        .unwrap();
        let recs = read_log(log.0.lock().unwrap().as_slice()).unwrap();
        let a = anchors(&recs);
        assert_eq!(a.len(), 3, "{a:?}"); // 0 s, ~60 s, ~120 s
        assert!(a[0].t_stream.abs() < 1e-9);
        for w in a.windows(2) {
            let d = w[1].t_stream - w[0].t_stream;
            assert!((ANCHOR_PERIOD_S..ANCHOR_PERIOD_S + 0.6).contains(&d), "{d}");
        }
        // the log gives the clock's time back, also between the anchors
        for t in [0.0, 30.0, 90.0, 124.0] {
            let want = start + t * (1.0 + 100e-6);
            assert!((stream_to_unix(&a, t).unwrap() - want).abs() < 1e-3, "{t}");
        }
        assert!(matches!(recs[0], LogRecord::Header(_)));
    }

    #[test]
    fn no_clock_means_no_anchors() {
        let mut src = FileSource::new(vec![0.0; 70 * 8000], 8000, false);
        let log = Shared::default();
        let mut s = sinks(&log);
        listen_loop(
            &mut src,
            &mut engine(),
            &mut s,
            &mut |_| None,
            &AtomicBool::new(false),
        )
        .unwrap();
        let recs = read_log(log.0.lock().unwrap().as_slice()).unwrap();
        assert!(anchors(&recs).is_empty());
        // header, then the fixed channel opened at the start and closed at the end
        assert!(matches!(recs[0], LogRecord::Header(_)));
        assert!(matches!(recs[1], LogRecord::ChannelOpened { .. }));
        assert!(matches!(recs.last(), Some(LogRecord::ChannelClosed { .. })));
        assert_eq!(recs.len(), 3);
    }

    #[test]
    fn stop_ends_a_source_that_never_finishes() {
        let log = Shared::default();
        let mut s = sinks(&log);
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        // the stop comes from another thread while the loop runs: after its third read, not after a time in which it may not have begun
        let (read, reads) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            assert_eq!(reads.iter().take(3).count(), 3);
            stop2.store(true, Ordering::Relaxed);
        });
        let mut clock = |_: f64| Some(1_000.0);
        listen_loop(&mut Quiet(read), &mut engine(), &mut s, &mut clock, &stop).unwrap();
        t.join().unwrap();
        // the log has its header and the first anchor even though nothing was decoded
        let recs = read_log(log.0.lock().unwrap().as_slice()).unwrap();
        assert!(matches!(recs[0], LogRecord::Header(_)));
        assert!(matches!(recs[1], LogRecord::Anchor { .. }));
        assert!(!recs.iter().any(|r| matches!(r, LogRecord::Char { .. })));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failing_tnc_port_does_not_stop_the_text_or_the_log() {
        use cw_core::decoder::DecodedChar;
        // /dev/full accepts the open and fails every write (disk full)
        let tnc = TncGuard::new(TncOut::open_live("/dev/full").unwrap());
        let out = Shared::default();
        let mut s = Sinks::new(Box::new(out.clone()), Some(tnc), None, false);
        let tok = cw_core::token::encode("E").unwrap()[0];
        let ch = |t: f64| EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(tok, t, 1.0),
        };
        s.events(&[ch(1.0), ch(1.2)]).unwrap();
        // the write fails in the helper thread: the port goes down without a word to the text output
        let t0 = std::time::Instant::now();
        while !s.tnc.as_ref().unwrap().is_down() && t0.elapsed().as_secs() < 5 {
            s.tick(1.5).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.tnc.as_ref().unwrap().is_down());
        s.events(&[ch(3.0)]).unwrap();
        s.finish().unwrap();
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text, "EEE\n");
    }

    #[test]
    fn several_channels_are_labelled_on_the_text_output() {
        use cw_core::decoder::DecodedChar;
        let out = Shared::default();
        let mut s = Sinks::new(Box::new(out.clone()), None, None, true);
        let tok = cw_core::token::encode("E").unwrap()[0];
        let ch = |channel| EngineEvent::Char {
            channel,
            ch: DecodedChar::new(tok, 1.0, 1.0),
        };
        s.events(&[
            EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 601.2,
                time_s: 0.0,
            },
            ch(0),
            ch(0),
            ch(1),
            ch(0),
        ])
        .unwrap();
        s.finish().unwrap();
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text, "[0 601 Hz] EE\n[1] E\n[0 601 Hz] E\n");
    }
}
