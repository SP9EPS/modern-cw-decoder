//! The engine on a background thread, controlled by messages (T6.2).

use crate::engine::{ContextConfig, DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use crate::error::EngineError;
use crate::pileup::{PileupReader, PileupWord};
use crate::recorder::Recorder;
use crate::segrec::SegmentedRecorder;
use cw_lang::CallCandidate;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const READ_BLOCK: usize = 4096;
const STATUS_PERIOD_S: f64 = 0.5;
const IDLE_SLEEP: Duration = Duration::from_millis(5);
/// How often the wait for a new engine looks whether a stop came.
const STOP_LOOK: Duration = Duration::from_millis(5);

/// Commands accepted by the worker.
#[derive(Clone, Debug)]
pub enum Command {
    /// Close all channels and switch to a new mode.
    SetMode(Mode),
    /// Rebuild the engine with another decoder, keeping the mode. Open channels are
    /// closed first; stream time and channel ids continue (the worker adds offsets), so
    /// both stay monotonic and unique. On failure an `EngineEvent::Error` is sent and
    /// the previous engine keeps running.
    SetDecoder(DecoderKind),
    /// Rebuild the engine with another context configuration (`None` switches revisions off);
    /// same behaviour as `SetDecoder` otherwise.
    SetContext(Option<ContextConfig>),
    /// Rebuild the engine with the RTTY receiver on (`Some`, also a new centre or shift) or off
    /// (`None`, back to the CW channels of the kept mode and decoder); same behaviour as
    /// `SetDecoder` otherwise: the old channel is closed, a new one opens at the new frequency.
    SetRtty(Option<cw_rtty::RttyConfig>),
    /// [`Command::SetRtty`] and [`Command::SetContext`] in one rebuild: the receiver and the context configuration that goes with
    /// it (for RTTY the callsign book of the marks and what the text is corrected with, T52.4, T69.2), so that a switch of the receiver rebuilds the
    /// engine once and never builds a CW engine from the configuration of the RTTY one.
    SetReceiver(Option<cw_rtty::RttyConfig>, Option<ContextConfig>),
    /// Forget the CQ station of every channel's zone check (`Engine::forget_zone_stations`), as Clear does: the text
    /// stays, no channel is closed.
    ForgetZoneStations,
    /// Switch AFC on or off for the open channels and the later ones, without closing a channel
    /// (`Engine::set_afc`); the worker keeps the choice for the engines it rebuilds.
    SetAfc(bool),
    /// Report the key-down stretches of the channels as `EngineEvent::KeyRun` (`Engine::set_key_runs`, T49.6) or stop; the worker
    /// keeps the choice for the engines it rebuilds.
    SetKeyRuns(bool),
    /// The whole audio spectrum was shifted by this many Hz (the radio was retuned, T40.6): the open channels, the detector's tracks
    /// and the frequency of the mode move by it (`Engine::shift_tracks`); nothing is closed or rebuilt.
    ShiftTracks(f64),
    /// The dial of the radio was turned by hand and the band moved by this many Hz (T39.36, `Engine::turn_dial`): the tone that is listened to stays.
    TurnDial(f64),
    /// The radio is somewhere else (T39.36, `Engine::leave_band`): close all channels, forget what was heard and switch to a mode.
    LeaveBand(Mode),
    /// Read the callers of the DX station next to it ([`crate::pileup::PileupReader`], FUNC3.3) and report their callsigns as
    /// `EngineEvent::PileupWord`, or stop; the worker keeps the choice for the engines it rebuilds and the modes it switches to.
    SetPileup(bool),
    /// Record the input to a WAV file at 8 kHz (about 1 MB per minute, whatever the sound card
    /// runs at); replaces a running recording.
    StartRecording(PathBuf),
    /// Finish the recording and close the file.
    StopRecording,
    /// Record the input in segments of `segment_s` seconds, `{prefix}-{UTC}.wav` in `dir`
    /// (T15.20), independent of the single recording above. The UTC of a segment is
    /// `start_unix_s` plus the input time: the thread never reads a clock. A write error
    /// stops this recording only (an `Error` event); decoding goes on.
    StartSegmentedRecording {
        /// Output directory (created).
        dir: PathBuf,
        /// File name prefix.
        prefix: String,
        /// UTC (Unix seconds) of the first sample.
        start_unix_s: f64,
        /// Length of a segment, seconds.
        segment_s: f64,
    },
    /// Finish the segmented recording.
    StopSegmentedRecording,
    /// Stop the thread.
    Stop,
}

/// A source of audio blocks (the capture ring in `cw-app`, or a test vector).
pub trait AudioSource: Send {
    /// Fills `buf` with up to `buf.len()` samples; returns how many were written
    /// (0 = none available now).
    fn read(&mut self, buf: &mut [f32]) -> usize;
    /// True when the source is finished (files); live sources return false.
    fn is_finished(&self) -> bool;
    /// True once after the source jumped to another place (a file that was seeked, T55.6): the audio that follows does not go on
    /// from the audio before it, so the worker builds a new decoder (open channels are closed first). Live sources never do.
    ///
    /// No default body, like [`AudioSource::take_hole`]: every source says its answer, so that a source that wraps another one cannot forget to hand it on.
    fn take_discontinuity(&mut self) -> bool;
    /// A hole in the sound right before the samples of the last `read` (T44.43), given out once: how many seconds of silence stand in its place at the
    /// beginning of what comes from there on, as [`Engine::sound_hole`] takes it. `read` stops short of the next hole. Only a receiver knows of holes: a
    /// file has none.
    fn take_hole(&mut self) -> Option<f64>;
}

/// Handle of the background engine thread.
pub struct Worker {
    handle: Option<JoinHandle<()>>,
    tx: Sender<Command>,
    stopping: Arc<AtomicBool>,
}

/// The shift that keeps the times and ids of the events of an engine going after the engine was
/// replaced (each new engine numbers its channels and callsign candidates from 0 and its time from
/// 0): [`Worker`] and the web session use it for a change of the decoding context.
#[derive(Debug, Clone, Default)]
pub struct StreamOffsets {
    /// Added to the times of events of the current engine.
    pub time_offset_s: f64,
    /// Added to the channel ids of the current engine.
    pub id_offset: u32,
    /// Highest channel id sent so far.
    pub max_id: u32,
    /// Added to the callsign candidate ids of the current engine (each engine numbers from 0).
    pub call_offset: u32,
    /// One more than the highest candidate id sent so far.
    pub next_call_id: u32,
}

impl StreamOffsets {
    /// Shifts the events of the current engine and records the highest id.
    pub fn shift(&mut self, events: &mut [EngineEvent]) {
        for e in events.iter_mut() {
            match e {
                EngineEvent::Spectrum { time_s, .. } => *time_s += self.time_offset_s,
                EngineEvent::ChannelOpened {
                    channel, time_s, ..
                }
                | EngineEvent::WordCut {
                    channel, time_s, ..
                }
                | EngineEvent::ChannelClosed { channel, time_s } => {
                    *time_s += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::Revision {
                    channel,
                    t_start,
                    t_end,
                    ctx_times,
                    ..
                } => {
                    *t_start += self.time_offset_s;
                    *t_end += self.time_offset_s;
                    for t in ctx_times {
                        *t += self.time_offset_s;
                    }
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::ZoneWarnings {
                    channel,
                    t_start,
                    t_end,
                    ..
                } => {
                    *t_start += self.time_offset_s;
                    *t_end += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::KeyRun {
                    channel,
                    t_start,
                    t_end,
                } => {
                    *t_start += self.time_offset_s;
                    *t_end += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::Settled { channel, t, .. } | EngineEvent::KeyDown { channel, t } => {
                    *t += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::Features { channel, .. } => {
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::Char { channel, ch } => {
                    ch.time_s += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::CallCandidate(c) => self.shift_call(c),
                EngineEvent::FinalText {
                    channel,
                    t,
                    chars,
                    calls,
                } => {
                    *t += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                    for ch in chars {
                        ch.time_s += self.time_offset_s;
                    }
                    for c in calls {
                        self.shift_call(c);
                    }
                }
                EngineEvent::DialTurned { time_s, .. } => *time_s += self.time_offset_s,
                // (the reader gives stream times itself)
                EngineEvent::PileupWord(_)
                | EngineEvent::PileupReset
                | EngineEvent::Status { .. }
                | EngineEvent::Error(_)
                | EngineEvent::DecoderStopped(_)
                | EngineEvent::RecordingStarted { .. }
                | EngineEvent::RecordingStopped => {}
            }
        }
    }

    /// A candidate of the current engine, of its raw text or of its final one: an engine shows only one of the two on the list, so they may share numbers.
    fn shift_call(&mut self, c: &mut CallCandidate) {
        c.id = c.id.saturating_add(self.call_offset);
        // the cards and the Radar give the callsign to its channel, so it needs the number that channel has here
        c.channel = c.channel.saturating_add(self.id_offset);
        self.max_id = self.max_id.max(c.channel);
        c.t_first += self.time_offset_s;
        c.t_last += self.time_offset_s;
        self.next_call_id = self.next_call_id.max(c.id.saturating_add(1));
    }

    /// Call after the old engine's last events were shifted: the next engine continues from here.
    pub fn advance(&mut self, old_engine_time_s: f64) {
        self.time_offset_s += old_engine_time_s;
        self.id_offset = self.max_id.saturating_add(1);
        self.call_offset = self.next_call_id;
    }
}

struct State {
    engine: Engine,
    cfg: EngineConfig,
    next_status_s: f64,
    /// Offsets of the current engine's times and ids (after a rebuild).
    offsets: StreamOffsets,
    recorder: Option<Recorder>,
    segments: Option<Segments>,
    /// The key-down stretches are reported (`Command::SetKeyRuns`); applied again to a rebuilt engine.
    key_runs: bool,
    /// The callers are wanted (`Command::SetPileup`).
    pileup_on: bool,
    /// Reads them, while they are wanted and the engine is one that has callers.
    pileup: Option<PileupReader>,
    pile_words: Vec<PileupWord>,
    /// Set by [`Worker::stop`], after its command: an engine that is being made for a change is given up.
    stopping: Arc<AtomicBool>,
}

/// A running segmented recording.
struct Segments {
    rec: SegmentedRecorder,
    start_unix_s: f64,
    samples: u64,
}

impl State {
    /// Shifts the events of the current engine from `from` on and records the highest id.
    fn shift(&mut self, events: &mut [EngineEvent], from: usize) {
        self.offsets.shift(&mut events[from..]);
    }

    /// Writes raw input to the recording, if one runs; a write error ends the recording.
    fn record(&mut self, audio: &[f32], events: &mut Vec<EngineEvent>) {
        if let Some(sg) = &mut self.segments {
            let now = sg.start_unix_s + sg.samples as f64 / f64::from(self.cfg.sample_rate);
            sg.samples += audio.len() as u64;
            if let Err(e) = sg.rec.write(audio, now) {
                events.push(EngineEvent::Error(e.to_string()));
                self.stop_segments(events);
            }
        }
        if let Some(r) = &mut self.recorder {
            if let Err(e) = r.write(audio) {
                events.push(EngineEvent::Error(e.to_string()));
                self.stop_recording(events);
            }
        }
    }

    fn stop_segments(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(sg) = self.segments.take() {
            if let Err(e) = sg.rec.finish() {
                events.push(EngineEvent::Error(e.to_string()));
            }
        }
    }

    fn stop_recording(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(r) = self.recorder.take() {
            if let Err(e) = r.finish() {
                events.push(EngineEvent::Error(e.to_string()));
            }
            events.push(EngineEvent::RecordingStopped);
        }
    }

    /// End of the thread: flush the engine and close the recording (after the flushed characters).
    fn finish_all(&mut self, events: &mut Vec<EngineEvent>) {
        let from = events.len();
        self.engine.finish(events);
        self.shift(events, from);
        self.stop_recording(events);
        self.stop_segments(events);
    }

    fn push(&mut self, audio: &[f32], events: &mut Vec<EngineEvent>) {
        let from = events.len();
        self.engine.push_audio(audio, events);
        self.shift(events, from);
        // after the DX station, which never waits for its callers, and before the status, whose tick reads them
        if let Some(p) = &mut self.pileup {
            p.push_audio(audio, &self.engine, &mut self.pile_words);
            events.extend(self.pile_words.drain(..).map(EngineEvent::PileupWord));
        }
        self.status(events);
    }

    /// The engine listens to its tone anew: what the reader of the callers knew there does not hold.
    fn retuned(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(p) = &mut self.pileup {
            p.retuned();
            events.push(EngineEvent::PileupReset);
        }
    }

    /// Starts or stops the reader of the callers after a change of what is wanted or of the engine.
    fn sync_pileup(&mut self, events: &mut Vec<EngineEvent>) {
        let now = self.engine.stream_time_s() + self.offsets.time_offset_s;
        let made = PileupReader::sync(&mut self.pileup, self.pileup_on, &self.engine, now);
        self.pileup_result(made, events);
    }

    /// A reader that cannot be made is reported and not tried again; the DX station goes on.
    fn pileup_result(&mut self, made: Result<(), EngineError>, events: &mut Vec<EngineEvent>) {
        if let Err(e) = made {
            self.pileup = None;
            self.pileup_on = false;
            events.push(EngineEvent::Error(e.to_string()));
        }
    }

    fn status(&mut self, events: &mut Vec<EngineEvent>) {
        let t = self.engine.stream_time_s();
        if t >= self.next_status_s {
            let mut channels = self.engine.channels_shown();
            for c in &mut channels {
                c.channel = c.channel.saturating_add(self.offsets.id_offset);
            }
            events.push(EngineEvent::Status {
                stream_time_s: t + self.offsets.time_offset_s,
                channels,
                recording_s: self.recorder.as_ref().map(Recorder::seconds),
                input_peak_dbfs: self.engine.take_input_peak_dbfs(),
            });
            self.next_status_s = (t / STATUS_PERIOD_S).floor() * STATUS_PERIOD_S + STATUS_PERIOD_S;
        }
    }

    /// Replaces the engine by one built from `cfg`: open channels are closed first and the
    /// stream time and channel ids continue. A configuration that cannot be built (for instance
    /// a missing model) leaves the running engine in place and reports an error. False when a stop came meanwhile: the engine stays, and the
    /// command of the stop is the next to be read.
    fn rebuild(&mut self, cfg: EngineConfig, events: &mut Vec<EngineEvent>) -> bool {
        let Some(made) = self.make_engine(cfg.clone()) else {
            return false;
        };
        match made {
            Ok(new) => {
                let from = events.len();
                self.engine.end_here();
                self.engine.finish(events);
                self.shift(events, from);
                self.offsets.advance(self.engine.stream_time_s());
                self.engine = new;
                self.engine.set_key_runs(self.key_runs);
                self.cfg = cfg;
                self.next_status_s = 0.0;
                let now = self.offsets.time_offset_s;
                let made =
                    PileupReader::restart(&mut self.pileup, self.pileup_on, &self.engine, now);
                self.pileup_result(made, events);
                // deliver the initial ChannelOpened without waiting for audio
                self.push(&[], events);
            }
            Err(e) => events.push(EngineEvent::Error(e.to_string())),
        }
        true
    }

    /// Makes an engine, which loads its models and lists, on a thread of its own, so that a stop has nothing to wait for (T44.42); `None` when one came.
    fn make_engine(&self, cfg: EngineConfig) -> Option<Result<Engine, EngineError>> {
        let (tx, rx) = channel();
        let thread = std::thread::Builder::new()
            .name("cw-engine-make".into())
            .spawn(move || tx.send(Engine::new(cfg)).ok());
        if let Err(e) = thread {
            return Some(Err(EngineError::Thread(e.to_string())));
        }
        loop {
            match rx.recv_timeout(STOP_LOOK) {
                Ok(made) => return Some(made),
                Err(RecvTimeoutError::Timeout) if self.stopping.load(Ordering::Acquire) => {
                    return None
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let why = "the thread that makes the engine has ended";
                    return Some(Err(EngineError::Thread(why.into())));
                }
            }
        }
    }

    /// Applies a command; returns false when the thread should stop.
    fn command(&mut self, cmd: Command, events: &mut Vec<EngineEvent>) -> bool {
        match cmd {
            Command::Stop => return false,
            Command::StartRecording(path) => {
                self.stop_recording(events);
                match Recorder::create_8k(&path, self.cfg.sample_rate) {
                    Ok(r) => {
                        self.recorder = Some(r);
                        events.push(EngineEvent::RecordingStarted {
                            stream_time_s: self.engine.stream_time_s() + self.offsets.time_offset_s,
                        });
                    }
                    Err(e) => {
                        events.push(EngineEvent::Error(e.to_string()));
                        // lets the caller drop what it prepared for the recording
                        events.push(EngineEvent::RecordingStopped);
                    }
                }
            }
            Command::StopRecording => self.stop_recording(events),
            Command::StartSegmentedRecording {
                dir,
                prefix,
                start_unix_s,
                segment_s,
            } => {
                self.stop_segments(events);
                match SegmentedRecorder::new(&dir, &prefix, self.cfg.sample_rate, false, segment_s)
                {
                    Ok(rec) => {
                        self.segments = Some(Segments {
                            rec,
                            start_unix_s,
                            samples: 0,
                        })
                    }
                    Err(e) => events.push(EngineEvent::Error(e.to_string())),
                }
            }
            Command::StopSegmentedRecording => self.stop_segments(events),
            Command::SetMode(mode) => {
                self.cfg.mode = mode.clone();
                let from = events.len();
                self.engine.end_here();
                self.engine.set_mode(mode, events);
                self.shift(events, from);
                self.retuned(events);
                self.sync_pileup(events);
            }
            Command::LeaveBand(mode) => {
                self.cfg.mode = mode.clone();
                let from = events.len();
                self.engine.end_here();
                self.engine.leave_band(mode, events);
                self.shift(events, from);
                self.retuned(events);
                self.sync_pileup(events);
            }
            Command::TurnDial(delta_hz) => {
                let from = events.len();
                let left = self.engine.turn_dial(delta_hz, events);
                self.shift(events, from);
                if let Some(p) = &mut self.pileup {
                    p.shift_tracks(delta_hz);
                }
                if left {
                    self.retuned(events);
                }
            }
            Command::ForgetZoneStations => self.engine.forget_zone_stations(),
            Command::ShiftTracks(delta_hz) => {
                self.cfg.mode = match self.cfg.mode.clone() {
                    Mode::Fixed { freq_hz } => Mode::Fixed {
                        freq_hz: freq_hz + delta_hz,
                    },
                    Mode::Single {
                        target_hz,
                        capture_hz,
                    } => Mode::Single {
                        target_hz: target_hz + delta_hz,
                        capture_hz,
                    },
                    m => m,
                };
                self.engine.shift_tracks(delta_hz);
                if let Some(p) = &mut self.pileup {
                    p.shift_tracks(delta_hz);
                }
            }
            Command::SetAfc(on) => {
                self.cfg.afc = on;
                self.engine.set_afc(on);
            }
            Command::SetKeyRuns(on) => {
                self.key_runs = on;
                self.engine.set_key_runs(on);
            }
            Command::SetPileup(on) => {
                self.pileup_on = on;
                self.sync_pileup(events);
            }
            Command::SetDecoder(kind) => {
                let mut cfg = self.cfg.clone();
                cfg.decoder = kind;
                let _ = self.rebuild(cfg, events);
            }
            Command::SetRtty(rtty) => {
                let mut cfg = self.cfg.clone();
                cfg.rtty = rtty;
                let _ = self.rebuild(cfg, events);
            }
            // a step of the tuning of RTTY: nothing has to be read from the disk again (T69.2, the language model takes about 0.1 s)
            Command::SetReceiver(Some(rtty), context)
                if self.cfg.rtty.is_some() && context == self.cfg.context =>
            {
                let from = events.len();
                self.engine.end_here();
                match self.engine.tune_rtty(rtty.clone(), events) {
                    Ok(()) => self.cfg.rtty = Some(rtty),
                    Err(e) => events.push(EngineEvent::Error(e.to_string())),
                }
                self.shift(events, from);
            }
            Command::SetReceiver(rtty, context) => {
                let mut cfg = self.cfg.clone();
                cfg.rtty = rtty;
                cfg.context = context;
                let _ = self.rebuild(cfg, events);
            }
            Command::SetContext(context) => {
                let mut cfg = self.cfg.clone();
                cfg.context = context;
                let _ = self.rebuild(cfg, events);
            }
        }
        true
    }
}

fn send_all(tx: &Sender<EngineEvent>, events: &mut Vec<EngineEvent>) -> bool {
    for e in events.drain(..) {
        if tx.send(e).is_err() {
            return false;
        }
    }
    true
}

fn run(
    mut state: State,
    mut source: Box<dyn AudioSource>,
    commands: Receiver<Command>,
    tx: Sender<EngineEvent>,
) {
    let mut buf = vec![0.0f32; READ_BLOCK];
    let mut events = Vec::new();
    // deliver the initial ChannelOpened of a fixed mode before any audio arrives
    state.push(&[], &mut events);
    if !send_all(&tx, &mut events) {
        return;
    }
    loop {
        loop {
            match commands.try_recv() {
                Ok(cmd) => {
                    let go = state.command(cmd, &mut events);
                    if !go {
                        state.engine.end_here();
                        state.finish_all(&mut events);
                        send_all(&tx, &mut events);
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                // the handle is gone without `stop`: nobody listens any more
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let n = source.read(&mut buf);
        if source.take_discontinuity() {
            // the file was seeked: what was heard before is closed as it stands, the new decoder starts at the new place
            let cfg = state.cfg.clone();
            if !state.rebuild(cfg, &mut events) {
                continue; // (the sound of the new place is not for the old engine)
            }
            if state.pileup.is_some() {
                events.push(EngineEvent::PileupReset);
            }
        }
        if let Some(filled_s) = source.take_hole() {
            state.engine.sound_hole(filled_s);
            if let Some(p) = &mut state.pileup {
                p.sound_hole(filled_s);
            }
        }
        if n > 0 {
            let block = &buf[..n.min(READ_BLOCK)];
            state.record(block, &mut events);
            state.push(block, &mut events);
        } else if source.is_finished() {
            state.finish_all(&mut events);
            send_all(&tx, &mut events);
            return;
        } else {
            send_all(&tx, &mut events);
            std::thread::sleep(IDLE_SLEEP);
            continue;
        }
        if !send_all(&tx, &mut events) {
            return;
        }
    }
}

impl Worker {
    /// Creates the engine and starts the thread. Events (including the initial
    /// `ChannelOpened` of a fixed mode) arrive on the returned receiver.
    pub fn spawn(
        cfg: EngineConfig,
        source: Box<dyn AudioSource>,
    ) -> Result<(Worker, Receiver<EngineEvent>), EngineError> {
        let engine = Engine::new(cfg.clone())?;
        Worker::with_engine(engine, cfg, source)
    }

    /// [`Worker::spawn`] with an engine that was made before, from the same `cfg`: making one loads the models and the lists, which a window
    /// does on a thread of its own (T44.42).
    pub fn with_engine(
        engine: Engine,
        cfg: EngineConfig,
        source: Box<dyn AudioSource>,
    ) -> Result<(Worker, Receiver<EngineEvent>), EngineError> {
        let (ctx, crx) = channel();
        let (etx, erx) = channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let state = State {
            engine,
            cfg,
            next_status_s: 0.0,
            offsets: StreamOffsets::default(),
            recorder: None,
            segments: None,
            key_runs: false,
            pileup_on: false,
            pileup: None,
            pile_words: Vec::new(),
            stopping: stopping.clone(),
        };
        let handle = std::thread::Builder::new()
            .name("cw-engine".into())
            .spawn(move || run(state, source, crx, etx))
            .map_err(|e| EngineError::Thread(e.to_string()))?;
        Ok((
            Worker {
                handle: Some(handle),
                tx: ctx,
                stopping,
            },
            erx,
        ))
    }

    /// True when the thread has ended (a finished file source, `Stop`, or a dropped receiver).
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Sends a command; ignored when the thread has already ended.
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// Asks the thread to end. The command goes first: who gives up an engine that is being made finds it as the reason.
    fn ask_to_stop(&self) {
        let _ = self.tx.send(Command::Stop);
        self.stopping.store(true, Ordering::Release);
    }

    /// Stops the thread and waits for it, but not for an engine that it is making for a change of the settings.
    pub fn stop(mut self) {
        self.ask_to_stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // dropping the handle without `stop`: ask the thread to end, but do not wait
        self.ask_to_stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_lang::{CallCandidate, CallStatus};

    fn state(time_offset_s: f64, call_offset: u32) -> State {
        let cfg = EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Classic,
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        };
        State {
            engine: Engine::new(cfg.clone()).unwrap(),
            cfg,
            next_status_s: 0.0,
            offsets: StreamOffsets {
                time_offset_s,
                call_offset,
                ..StreamOffsets::default()
            },
            recorder: None,
            segments: None,
            key_runs: false,
            pileup_on: false,
            pileup: None,
            pile_words: Vec::new(),
            stopping: Arc::default(),
        }
    }

    /// A change of the settings whose engine is not ready is given up when a stop comes: the engine that runs stays, with its settings.
    #[test]
    fn a_stop_does_not_wait_for_an_engine_that_is_being_made() {
        let mut st = state(0.0, 0);
        let mut cfg = st.cfg.clone();
        // (reading a model takes longer than the first look for a stop)
        cfg.decoder = DecoderKind::Neural {
            model_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/cw-v1-s-v7").into(),
        };
        let mut events = Vec::new();
        st.stopping.store(true, Ordering::Release);
        assert!(!st.rebuild(cfg.clone(), &mut events));
        assert_eq!(st.cfg.decoder, DecoderKind::Classic);
        assert!(events.is_empty(), "{events:?}");
        st.stopping.store(false, Ordering::Release);
        assert!(st.rebuild(cfg.clone(), &mut events));
        assert_eq!(st.cfg.decoder, cfg.decoder);
    }

    fn cand(id: u32) -> EngineEvent {
        EngineEvent::CallCandidate(CallCandidate {
            id,
            text: "SP9ABC".into(),
            min_conf: 0.9,
            mean_conf: 0.95,
            seen: 1,
            agree: 1,
            pos_conf: Vec::new(),
            t_first: 1.0,
            t_last: 2.0,
            status: CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        })
    }

    #[test]
    fn shift_moves_candidate_ids_and_times_after_a_rebuild() {
        let mut st = state(10.0, 5);
        let mut ev = vec![cand(0), cand(2)];
        st.shift(&mut ev, 0);
        let got: Vec<(u32, f64, f64)> = ev
            .iter()
            .map(|e| match e {
                EngineEvent::CallCandidate(c) => (c.id, c.t_first, c.t_last),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(got, [(5, 11.0, 12.0), (7, 11.0, 12.0)]);
        // the next engine continues after the highest id sent
        assert_eq!(st.offsets.next_call_id, 8);
        // events before `from` are left alone
        let mut ev = vec![cand(0), cand(1)];
        let mut st = state(0.0, 0);
        st.shift(&mut ev, 1);
        assert!(matches!(&ev[0], EngineEvent::CallCandidate(c) if c.id == 0));
    }

    #[test]
    fn shift_moves_the_channel_of_a_candidate_as_that_of_its_characters() {
        // the UX review of T39.36: after the DX callsign was typed (the decoder is built again) the callsigns went to the card of an older channel
        // or to none, and the station at the tone stayed without a name
        let mut o = StreamOffsets::default();
        o.shift(&mut [
            EngineEvent::ChannelOpened {
                channel: 2,
                freq_hz: 600.0,
                time_s: 1.0,
            },
            cand(0),
        ]);
        o.advance(10.0);
        let mut ev = [
            EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 0.5,
            },
            cand(0),
            EngineEvent::DialTurned {
                delta_hz: 50.0,
                tone_hz: None,
                time_s: 0.75,
            },
        ];
        o.shift(&mut ev);
        match &ev {
            [EngineEvent::ChannelOpened { channel, .. }, EngineEvent::CallCandidate(c), EngineEvent::DialTurned { time_s, .. }] =>
            {
                assert_eq!((*channel, c.channel), (3, 3));
                assert!((time_s - 10.75).abs() < 1e-12, "the time of the letters");
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn shift_moves_the_times_of_a_revision_and_of_its_characters() {
        let mut o = StreamOffsets {
            time_offset_s: 10.0,
            id_offset: 3,
            ..StreamOffsets::default()
        };
        let mut ev = [EngineEvent::Revision {
            channel: 1,
            t_start: 2.0,
            t_end: 2.5,
            raw: "EE".into(),
            ctx: "TEST".into(),
            alternatives: Vec::new(),
            raw_tokens: vec![6, 6],
            ctx_tokens: vec![21, 6, 20, 21],
            ctx_times: vec![1.9, 2.1, 2.3, 2.6],
            second: true,
            apart: false,
        }];
        o.shift(&mut ev);
        let [EngineEvent::Revision {
            channel,
            t_start,
            t_end,
            ctx_times,
            ..
        }] = &ev
        else {
            panic!("{ev:?}")
        };
        assert_eq!(*channel, 4);
        let got = [&[*t_start, *t_end], &ctx_times[..]].concat();
        let want = [12.0, 12.5, 11.9, 12.1, 12.3, 12.6];
        assert_eq!(got.len(), want.len());
        assert!(got.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-12));
    }

    #[test]
    fn shift_moves_the_final_text_with_its_characters_and_callsigns() {
        let mut o = StreamOffsets {
            time_offset_s: 10.0,
            id_offset: 3,
            call_offset: 7,
            ..StreamOffsets::default()
        };
        let EngineEvent::CallCandidate(call) = cand(2) else {
            unreachable!()
        };
        let mut ev = [EngineEvent::FinalText {
            channel: 1,
            t: 4.0,
            chars: vec![cw_core::decoder::DecodedChar::new(6, 2.0, 1.0)],
            calls: vec![call],
        }];
        o.shift(&mut ev);
        let [EngineEvent::FinalText {
            channel,
            t,
            chars,
            calls,
        }] = &ev
        else {
            panic!("{ev:?}")
        };
        let c = &calls[0];
        assert_eq!((*channel, c.channel, c.id), (4, 3, 9));
        let got = [*t, chars[0].time_s, c.t_first, c.t_last];
        let want = [14.0, 12.0, 11.0, 12.0];
        assert!(
            got.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-12),
            "{got:?}"
        );
        assert_eq!((o.max_id, o.next_call_id), (4, 10));
    }

    #[test]
    fn shift_moves_the_settled_time_and_channel_after_a_rebuild() {
        let mut o = StreamOffsets {
            time_offset_s: 10.0,
            id_offset: 3,
            ..StreamOffsets::default()
        };
        let mut ev = vec![EngineEvent::Settled {
            channel: 1,
            t: 2.5,
            late: 4,
        }];
        o.shift(&mut ev);
        match &ev[0] {
            EngineEvent::Settled { channel, t, late } => {
                assert_eq!((*channel, *late), (4, 4));
                assert!((t - 12.5).abs() < 1e-12);
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(o.max_id, 4);
    }
}
