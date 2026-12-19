//! The engine on a background thread, controlled by messages (T6.2).

use crate::engine::{ContextConfig, DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use crate::error::EngineError;
use crate::recorder::Recorder;
use crate::segrec::SegmentedRecorder;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

const READ_BLOCK: usize = 4096;
const STATUS_PERIOD_S: f64 = 0.5;
const IDLE_SLEEP: Duration = Duration::from_millis(5);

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
    /// it (for RTTY the context carries the callsign book of the marks only, T52.4), so that a switch of the receiver rebuilds the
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
    fn take_discontinuity(&mut self) -> bool {
        false
    }
}

/// Handle of the background engine thread.
pub struct Worker {
    handle: Option<JoinHandle<()>>,
    tx: Sender<Command>,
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
                | EngineEvent::ChannelClosed { channel, time_s } => {
                    *time_s += self.time_offset_s;
                    *channel = channel.saturating_add(self.id_offset);
                    self.max_id = self.max_id.max(*channel);
                }
                EngineEvent::Revision {
                    channel,
                    t_start,
                    t_end,
                    ..
                }
                | EngineEvent::ZoneWarnings {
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
                EngineEvent::Settled { channel, t, .. } => {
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
                EngineEvent::CallCandidate(c) => {
                    c.id = c.id.saturating_add(self.call_offset);
                    c.t_first += self.time_offset_s;
                    c.t_last += self.time_offset_s;
                    self.next_call_id = self.next_call_id.max(c.id.saturating_add(1));
                }
                EngineEvent::Status { .. }
                | EngineEvent::Error(_)
                | EngineEvent::RecordingStarted { .. }
                | EngineEvent::RecordingStopped => {}
            }
        }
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
        self.status(events);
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
    /// a missing model) leaves the running engine in place and reports an error.
    fn rebuild(&mut self, cfg: EngineConfig, events: &mut Vec<EngineEvent>) {
        match Engine::new(cfg.clone()) {
            Ok(new) => {
                let from = events.len();
                self.engine.finish(events);
                self.shift(events, from);
                self.offsets.advance(self.engine.stream_time_s());
                self.engine = new;
                self.engine.set_key_runs(self.key_runs);
                self.cfg = cfg;
                self.next_status_s = 0.0;
                // deliver the initial ChannelOpened without waiting for audio
                self.push(&[], events);
            }
            Err(e) => events.push(EngineEvent::Error(e.to_string())),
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
                self.engine.set_mode(mode, events);
                self.shift(events, from);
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
            }
            Command::SetAfc(on) => {
                self.cfg.afc = on;
                self.engine.set_afc(on);
            }
            Command::SetKeyRuns(on) => {
                self.key_runs = on;
                self.engine.set_key_runs(on);
            }
            Command::SetDecoder(kind) => {
                let mut cfg = self.cfg.clone();
                cfg.decoder = kind;
                self.rebuild(cfg, events);
            }
            Command::SetRtty(rtty) => {
                let mut cfg = self.cfg.clone();
                cfg.rtty = rtty;
                self.rebuild(cfg, events);
            }
            Command::SetReceiver(rtty, context) => {
                let mut cfg = self.cfg.clone();
                cfg.rtty = rtty;
                cfg.context = context;
                self.rebuild(cfg, events);
            }
            Command::SetContext(context) => {
                let mut cfg = self.cfg.clone();
                cfg.context = context;
                self.rebuild(cfg, events);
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
            state.rebuild(cfg, &mut events);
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
        let (ctx, crx) = channel();
        let (etx, erx) = channel();
        let state = State {
            engine,
            cfg,
            next_status_s: 0.0,
            offsets: StreamOffsets::default(),
            recorder: None,
            segments: None,
            key_runs: false,
        };
        let handle = std::thread::Builder::new()
            .name("cw-engine".into())
            .spawn(move || run(state, source, crx, etx))
            .map_err(|e| EngineError::Thread(e.to_string()))?;
        Ok((
            Worker {
                handle: Some(handle),
                tx: ctx,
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

    /// Stops the thread and waits for it.
    pub fn stop(mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // dropping the handle without `stop`: ask the thread to end, but do not wait
        let _ = self.tx.send(Command::Stop);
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
        }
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
