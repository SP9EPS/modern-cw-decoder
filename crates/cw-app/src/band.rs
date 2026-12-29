//! The mode "Band" of the live SDR in the program (T44.11, M44): a thread takes the IQ stream of a receiver into a
//! [`cw_sdr::band::BandRunner`] (the spectrum rows of the picture, the tracks found by the detector and one decoder for each), plays
//! the signal the person listens to, and keeps what the window needs in [`BandView`]. The window polls it, never waits for it.
//!
//! The decoding is that of `cw_iq::live` (the same code `cw-cli sdr decode` runs). Nothing here starts a thread until the person
//! starts the band mode (threshold U1c as for the receiver mode).

use crate::iqlisten::ListenError;
use cw_audio::Playback;
use cw_core::decoder::chars_to_string;
use cw_core::token::SPACE;
use cw_decode::Model;
use cw_engine::utc::StreamClock;
use cw_engine::{ContextConfig, EngineEvent};
use cw_iq::live::{CloseReason, LiveConfig, LiveEvent, WaterRow};
use cw_iq::trackdec::TrackContext;
use cw_sdr::band::BandRunner;
use cw_sdr::rx::{OVERLOAD_HOLD, OVERLOAD_PEAK};
use cw_sdr::{Command, CountersSnapshot, LinkState, Receiver, Settings};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver as CmdRx, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Rows of the picture the thread makes per second.
pub const ROW_HZ: f64 = 10.0;
/// Rows of the picture kept by the window (one minute).
pub const KEEP_ROWS: usize = 600;
/// Rows that wait for the window at most (the window is not drawing, e.g. minimised): the oldest go.
const PENDING_ROWS: usize = 1200;
/// Tracks the table keeps: the ended ones go first when there are more.
pub const KEEP_TRACKS: usize = 64;
/// The longest text kept of a track, characters: all its overs together, the oldest characters go first (SPEC, the table of signals).
pub(crate) const KEEP_TEXT: usize = 240;
/// Frames the thread takes from the receiver at a time.
const PUMP_FRAMES: usize = 32_768;
/// Seconds of audio the thread keeps queued on the output device.
const QUEUE_S: f64 = 0.4;
/// How often the status of the receiver is read.
const STATUS_EVERY: Duration = Duration::from_millis(250);

/// What a track is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackState {
    /// A decoder is running on it.
    Decoding,
    /// It ended (the signal went away).
    Ended,
    /// It has no decoder: all are busy with stronger signals.
    Skipped,
    /// A stronger signal took its decoder.
    Shed,
    /// The stream broke (a gap or a retune) and the track ended with it.
    Broken,
}

/// One row of the table of signals.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackEntry {
    /// The number of the track.
    pub id: u32,
    /// The frequency in the baseband of the stream, Hz.
    pub bb_hz: f64,
    /// The radio frequency, Hz.
    pub rf_hz: Option<f64>,
    /// The ratio of the peak to the floor, dB.
    pub snr_db: f64,
    /// When it appeared, seconds of the stream.
    pub t_first: f64,
    /// What it is doing.
    pub state: TrackState,
    /// The end of its text.
    pub text: String,
    /// The time of its newest character, seconds of the stream (0 without any).
    pub t_text: f64,
    /// Its last word is still being sent ([`cw_lang::wordfeed::WordEnds`], the rule of the transcript: a space or a silence ends it).
    pub word_open: bool,
}

/// The table of signals, built from the events of the decoder.
#[derive(Default)]
pub struct TrackTable {
    entries: BTreeMap<u32, TrackEntry>,
    /// The end of the text of each track, character by character with its time: what a revision or the finished text of a transmission
    /// replaces. The text of the entry ends with it.
    tails: BTreeMap<u32, Vec<(f64, String)>>,
    /// Whether the last word of each track is still being sent.
    ends: cw_lang::wordfeed::WordEnds,
    /// The first error of a decoder that stopped (FUNC7.8): every track has its own engine, one message is enough for all of them.
    failed: Option<String>,
}

impl TrackTable {
    /// Why a decoder of a track stopped (its model failed), the first such error since the start.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Takes one event of the decoder into the table.
    pub fn apply(&mut self, ev: &LiveEvent) {
        match ev {
            LiveEvent::Opened {
                track,
                bb_hz,
                rf_hz,
                t_first,
                snr_db,
            } => {
                let e = self.entries.entry(*track).or_insert_with(|| TrackEntry {
                    id: *track,
                    bb_hz: *bb_hz,
                    rf_hz: *rf_hz,
                    snr_db: *snr_db,
                    t_first: *t_first,
                    state: TrackState::Decoding,
                    text: String::new(),
                    t_text: 0.0,
                    word_open: false,
                });
                // a track that went on after a segment (or was skipped before) is decoded now
                e.state = TrackState::Decoding;
                self.ends.end_word(*track);
                e.bb_hz = *bb_hz;
                e.rf_hz = *rf_hz;
                e.snr_db = *snr_db;
                // a new decoder knows nothing of the text before it: a space keeps its first word off the last one
                if !e.text.is_empty() && !e.text.ends_with(' ') {
                    let tail = self.tails.entry(*track).or_default();
                    let at = tail.last().map_or(*t_first, |(t, _)| *t);
                    tail.push((at, " ".to_string()));
                    e.text.push(' ');
                    cut_front(&mut e.text, KEEP_TEXT);
                }
            }
            LiveEvent::Moved {
                track,
                bb_hz,
                rf_hz,
                ..
            } => {
                if let Some(e) = self.entries.get_mut(track) {
                    e.bb_hz = *bb_hz;
                    e.rf_hz = *rf_hz;
                }
            }
            LiveEvent::Engine(t) => {
                match &t.event {
                    EngineEvent::Char { ch, .. } => {
                        if let Some(e) = self.entries.get_mut(&t.track) {
                            let text = chars_to_string(std::slice::from_ref(ch));
                            self.ends.push(t.track, ch);
                            e.text.push_str(&text);
                            if !text.trim().is_empty() {
                                e.t_text = t.time_s;
                            }
                            cut_front(&mut e.text, KEEP_TEXT);
                            let tail = self.tails.entry(t.track).or_default();
                            tail.push((ch.time_s, text));
                            if tail.len() > KEEP_TEXT {
                                tail.drain(..tail.len() - KEEP_TEXT);
                            }
                        }
                    }
                    // the text of a revision (the context, the second opinion) takes the place of the characters it covers
                    EngineEvent::Revision {
                        t_start,
                        t_end,
                        raw_tokens,
                        ctx_tokens,
                        ..
                    } => {
                        if let Some(e) = self.entries.get_mut(&t.track) {
                            let tail = self.tails.entry(t.track).or_default();
                            let spaced = raw_tokens.first() == Some(&SPACE);
                            let new = ctx_tokens
                                .iter()
                                .map(|&k| cw_core::token::token_str(k).unwrap_or("?").to_string());
                            revise_tail(e, tail, (*t_start, *t_end), spaced, new);
                        }
                    }
                    EngineEvent::DecoderStopped(e) => {
                        self.failed.get_or_insert_with(|| e.clone());
                    }
                    _ => {}
                }
            }
            LiveEvent::Closed { track, reason, tx } => {
                if let Some(e) = self.entries.get_mut(track) {
                    e.state = match reason {
                        CloseReason::Ended | CloseReason::Finish => TrackState::Ended,
                        CloseReason::Shed | CloseReason::Rtty => TrackState::Shed,
                        CloseReason::Gap | CloseReason::Retune => TrackState::Broken,
                        // the same track goes on in a new decoder
                        CloseReason::Segment => TrackState::Decoding,
                    };
                    // the finished text has the revision and the context; it takes the place of the characters of the last transmission
                    // alone, the overs before it stay
                    if let Some(last) = tx.last() {
                        let text = last.text.trim();
                        if !text.is_empty() {
                            let tail = self.tails.entry(*track).or_default();
                            let new = text.chars().map(String::from);
                            revise_tail(e, tail, (last.t_start, last.t_end), false, new);
                        }
                    }
                }
            }
            LiveEvent::Skipped {
                track,
                bb_hz,
                snr_db,
            } => {
                let e = self.entries.entry(*track).or_insert_with(|| TrackEntry {
                    id: *track,
                    bb_hz: *bb_hz,
                    rf_hz: None,
                    snr_db: *snr_db,
                    t_first: 0.0,
                    state: TrackState::Skipped,
                    text: String::new(),
                    t_text: 0.0,
                    word_open: false,
                });
                if e.state != TrackState::Decoding {
                    e.state = TrackState::Skipped;
                }
            }
            LiveEvent::Gap { .. } | LiveEvent::Retune { .. } | LiveEvent::RttyInfo { .. } => {}
        }
        self.trim();
    }

    /// Keeps [`KEEP_TRACKS`] entries: the ended ones, oldest first, go before the running ones.
    fn trim(&mut self) {
        while self.entries.len() > KEEP_TRACKS {
            let victim = self
                .entries
                .values()
                .find(|e| !matches!(e.state, TrackState::Decoding))
                .or_else(|| self.entries.values().next())
                .map(|e| e.id);
            match victim {
                Some(id) => {
                    self.entries.remove(&id);
                    self.tails.remove(&id);
                    self.ends.forget(id);
                }
                None => break,
            }
        }
    }

    /// Stream time advanced to `now_s`: a word that no character followed for long enough is over, also without a space.
    pub fn tick(&mut self, now_s: f64) {
        self.ends.tick(now_s);
    }

    /// The entries, the running ones first, then by frequency.
    pub fn list(&self) -> Vec<TrackEntry> {
        let mut v: Vec<TrackEntry> = self.entries.values().cloned().collect();
        for e in &mut v {
            e.word_open = e.state == TrackState::Decoding && self.ends.is_open(e.id);
        }
        v.sort_by(|a, b| {
            (a.state != TrackState::Decoding)
                .cmp(&(b.state != TrackState::Decoding))
                .then(a.bb_hz.total_cmp(&b.bb_hz))
        });
        v
    }

    /// The radio frequency and the signal-to-noise ratio of a track, if it is in the table and has a radio frequency.
    pub fn rf_snr_of(&self, id: u32) -> Option<(f64, f64)> {
        self.entries
            .get(&id)
            .and_then(|e| e.rf_hz.map(|rf| (rf, e.snr_db)))
    }

    /// The frequency of a track in the baseband, if it is in the table.
    pub fn bb_of(&self, id: u32) -> Option<f64> {
        self.entries.get(&id).map(|e| e.bb_hz)
    }

    /// How many tracks have a decoder now.
    #[cfg(test)]
    pub fn decoding(&self) -> usize {
        self.entries
            .values()
            .filter(|e| e.state == TrackState::Decoding)
            .count()
    }
}

/// The text of a revision in the end of the text of a track: the characters of `tail` from `t_start` to `t_end` are replaced by
/// `new`, each with the time of the character it replaces (the last one's when the text got longer, `t_start` when nothing stood
/// there); the characters before and after keep theirs. A space in front that is no part of the revised text (`spaced` is false) stays: it is the
/// one of the long pause before, with the time of the first letter. An empty text takes the characters away. The text of `e` is what stood before
/// the tail and the new tail. Nothing happens when the text of `e` and the tail do not end the same.
fn revise_tail(
    e: &mut TrackEntry,
    tail: &mut Vec<(f64, String)>,
    (t_start, t_end): (f64, f64),
    spaced: bool,
    new: impl Iterator<Item = String>,
) {
    const EPS: f64 = 1e-6;
    let old: String = tail.iter().map(|(_, c)| c.as_str()).collect();
    // the text is cut from the front at [`KEEP_TEXT`] characters and the tail may be longer than that: then nothing stands before it
    let head = match e.text.strip_suffix(old.as_str()) {
        Some(head) => head,
        None if old.ends_with(e.text.as_str()) => "",
        None => return,
    };
    let mut first = tail.partition_point(|(t, _)| *t < t_start - EPS);
    let last = tail.partition_point(|(t, _)| *t <= t_end + EPS);
    if !spaced && first < last && tail[first].1 == " " {
        first += 1;
    }
    let times: Vec<f64> = tail[first..last].iter().map(|(t, _)| *t).collect();
    let fallback = times.last().copied().unwrap_or(t_start);
    let new: Vec<(f64, String)> = new
        .enumerate()
        .map(|(i, text)| (times.get(i).copied().unwrap_or(fallback), text))
        .collect();
    tail.splice(first..last, new);
    let mut text = head.to_string();
    text.extend(tail.iter().map(|(_, c)| c.as_str()));
    e.text = text;
    cut_front(&mut e.text, KEEP_TEXT);
}

/// Cuts `s` to its last `keep` characters.
fn cut_front(s: &mut String, keep: usize) {
    let n = s.chars().count();
    if n > keep {
        let at = s.char_indices().nth(n - keep).map_or(0, |(i, _)| i);
        s.drain(..at);
    }
}

/// What the thread tells the window (read under a lock, a few times a frame at most).
#[derive(Default)]
pub struct BandView {
    /// The state of the link.
    pub link: Option<LinkState>,
    /// The counters of the receiver.
    pub counters: CountersSnapshot,
    /// The settings of the receiver (the centre frequency now).
    pub settings: Option<Settings>,
    /// The error that stopped the decoding or the listening.
    pub error: Option<String>,
    /// The first error of a track's decoder whose model failed (FUNC7.8).
    pub decoder_failed: Option<String>,
    /// The input was overdriven in the last seconds.
    pub overload: bool,
    /// Rows of the picture the window has not taken yet.
    pub rows: VecDeque<WaterRow>,
    /// The lowest baseband frequency of a row (the middle of its first column), Hz, and the width of a column, Hz.
    pub geometry: (f64, f64),
    /// The table of signals, ready to show.
    pub tracks: Vec<TrackEntry>,
    /// Signals found since the start (decoded or not).
    pub found: u64,
    /// Seconds of the stream received.
    pub time_s: f64,
    /// The baseband frequency listened to, if any.
    pub listening: Option<f64>,
    /// Why there is no sound (the system's text).
    pub sound_error: Option<ListenError>,
    /// The sample rate of the stream, frames per second.
    pub rate: u32,
    /// Callsign readings of the finished transmissions (each with the exact radio frequency of its track, T44.13) that the window has not
    /// taken yet; the oldest go first when the window does not take them.
    pub readings: Vec<cw_spots::Reading>,
    /// Unix time of [`BandView::time_s`].
    pub now_unix: f64,
    /// The averages of the spectrum, for the places to call CQ (FUNC4.3), at the frequencies the SDR measures.
    pub(crate) quiet: Option<crate::ears::Quiet>,
    /// Answers of the receiver to the changes asked for that the window has not taken yet (at most [`PENDING_READINGS`]); `settings` is at
    /// least as new.
    pub answers: Vec<cw_sdr::CommandAnswer>,
}

/// Readings the thread keeps for the window at most.
const PENDING_READINGS: usize = 256;

enum Cmd {
    ListenBb(f64),
    ListenTrack(u32),
    ListenStop,
    Volume(f32),
    Command(Command),
}

/// The thread of the band mode and what the window can ask of it.
pub struct BandRun {
    shared: Arc<Mutex<BandView>>,
    tx: Sender<Cmd>,
    quit: Arc<AtomicBool>,
    sending: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// The name of the device (empty for the Demo).
    pub name: String,
}

impl BandRun {
    /// Starts decoding what `rx` delivers. `device` is the output device for listening (`None` = the system default). `context` is the
    /// context of the decoders (T67.7), loaded or still to be loaded by the thread (some hundred milliseconds) before it builds the
    /// decoder; the band works without it when it cannot be loaded. An error is the text for the person (the model or the rate
    /// cannot be used; with a context that error is the one of [`BandView::error`], as the decoder is built in the thread).
    pub fn start(
        rx: Receiver,
        name: String,
        model: Arc<Model>,
        max_tracks: usize,
        rtty: bool,
        device: Option<String>,
        context: Option<BandContext>,
    ) -> Result<BandRun, String> {
        let settings = rx.settings();
        let mut cfg = LiveConfig::new(settings.sample_rate, Some(settings.center_hz));
        cfg.max_tracks = max_tracks.clamp(1, 32);
        cfg.row_hz = ROW_HZ;
        cfg.mean_s = cw_lang::cqplace::ROW_S;
        cfg.rtty = rtty;
        let source = match context {
            None => Source::Ready(Box::new(
                BandRunner::new(rx, cfg, model).map_err(|e| e.to_string())?,
            )),
            Some(context) => Source::Pending(Box::new(Pending {
                rx,
                cfg,
                model,
                context,
            })),
        };
        let shared = Arc::new(Mutex::new(BandView {
            rate: settings.sample_rate,
            settings: Some(settings),
            ..BandView::default()
        }));
        let (tx, cmd_rx) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        let sending = Arc::new(AtomicBool::new(false));
        let (sh, q, s) = (Arc::clone(&shared), Arc::clone(&quit), Arc::clone(&sending));
        let handle = std::thread::Builder::new()
            .name("band".into())
            .spawn(move || run(source, cmd_rx, sh, q, s, device))
            .map_err(|e| e.to_string())?;
        Ok(BandRun {
            shared,
            tx,
            quit,
            sending,
            handle: Some(handle),
            name,
        })
    }

    /// Whether the radio transmits: what the SDR hears then is not the band.
    pub fn sending(&self, on: bool) {
        self.sending.store(on, Ordering::Relaxed);
    }

    /// Looks at the state under the lock.
    pub fn with_view<R>(&self, f: impl FnOnce(&mut BandView) -> R) -> Option<R> {
        self.shared.lock().ok().map(|mut v| f(&mut v))
    }

    /// Sends a command (gain, AGC) to the receiver.
    pub fn command(&self, c: Command) {
        let _ = self.tx.send(Cmd::Command(c));
    }

    /// Tunes the receiver to a new centre frequency.
    pub fn retune(&self, center_hz: f64) {
        let _ = self.tx.send(Cmd::Command(Command::Retune(center_hz)));
    }

    /// Listens to the signal at baseband frequency `bb_hz`.
    pub fn listen_bb(&self, bb_hz: f64) {
        let _ = self.tx.send(Cmd::ListenBb(bb_hz));
    }

    /// Listens to a track of the table, at the frequency the table has for it now ([`LiveEvent::Moved`] keeps it up to date). The listener
    /// stays there, as a receiver does.
    pub fn listen_track(&self, id: u32) {
        let _ = self.tx.send(Cmd::ListenTrack(id));
    }

    /// Stops the listening.
    pub fn listen_stop(&self) {
        let _ = self.tx.send(Cmd::ListenStop);
    }

    /// The volume of the sound, 0 to 1.
    pub fn volume(&self, v: f32) {
        let _ = self.tx.send(Cmd::Volume(v));
    }
}

impl Drop for BandRun {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// What the thread starts from: the decoder, or what it needs to build one after it has loaded the context.
enum Source {
    Ready(Box<BandRunner>),
    Pending(Box<Pending>),
}

/// The parts of a decoder whose context is loaded by the thread.
struct Pending {
    rx: Receiver,
    cfg: LiveConfig,
    model: Arc<Model>,
    context: BandContext,
}

/// The context of the decoders of the band mode.
pub enum BandContext {
    /// Loaded where the receiver was opened, so that a Stop has nothing to wait for (T44.42); `None` = it cannot be loaded.
    Loaded(Option<Arc<TrackContext>>),
    /// The settings were changed since: the thread of the band loads it.
    ToLoad(Box<ContextConfig>),
}

/// The decoder of a [`Source`]: for a pending one the context is loaded first (without it when that fails) and then the decoder is built.
fn build_runner(source: Source) -> Result<BandRunner, String> {
    match source {
        Source::Ready(runner) => Ok(*runner),
        Source::Pending(p) => {
            let Pending {
                rx,
                mut cfg,
                model,
                context,
            } = *p;
            cfg.context = match context {
                BandContext::Loaded(c) => c,
                BandContext::ToLoad(c) => TrackContext::load(*c).ok().map(Arc::new),
            };
            BandRunner::new(rx, cfg, model).map_err(|e| e.to_string())
        }
    }
}

/// The body of the thread.
fn run(
    source: Source,
    cmds: CmdRx<Cmd>,
    shared: Arc<Mutex<BandView>>,
    quit: Arc<AtomicBool>,
    sending: Arc<AtomicBool>,
    device: Option<String>,
) {
    let mut runner = match build_runner(source) {
        Ok(r) => r,
        Err(e) => {
            if let Ok(mut v) = shared.lock() {
                v.error = Some(e);
            }
            return;
        }
    };
    let (mut feed, mut feed_tx) = (cw_lang::cqplace::QuietFeed::default(), false);
    let mut table = TrackTable::default();
    let mut events: Vec<LiveEvent> = Vec::new();
    let mut audio: Vec<f32> = Vec::new();
    let mut carry: Vec<f32> = Vec::new();
    let mut playback: Option<Playback> = None;
    let mut volume = 0.5f32;
    let mut sound_error: Option<ListenError> = None;
    let mut listening: Option<f64> = None;
    let mut last_status = Instant::now() - STATUS_EVERY;
    let mut overload_until: Option<Instant> = None;
    let mut geometry = runner.band().row_geometry();
    // the callsign readings of the tracks (the spot server of the window turns them into spots)
    let start_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let mut clock = StreamClock::new(start_unix);
    let mut tap = cw_spots::LiveReadings::new(clock.clone());
    let mut pending: Vec<cw_spots::Reading> = Vec::new();
    let mut answers: Vec<cw_sdr::CommandAnswer> = Vec::new();
    runner.set_start(start_unix);
    if let Ok(mut v) = shared.lock() {
        v.now_unix = start_unix;
    }
    while !quit.load(Ordering::Relaxed) {
        while let Ok(c) = cmds.try_recv() {
            match c {
                Cmd::Command(c) => {
                    if let Err(e) = runner.receiver().command(c.clone()) {
                        answers.push(cw_sdr::CommandAnswer {
                            id: 0,
                            command: c,
                            result: Err(e.to_string()),
                        });
                    }
                }
                Cmd::ListenBb(bb) => {
                    start_listening(
                        &mut runner,
                        bb,
                        &mut playback,
                        &device,
                        volume,
                        &mut sound_error,
                        &mut listening,
                        &mut carry,
                    );
                }
                Cmd::ListenTrack(id) => {
                    if let Some(bb) = table.bb_of(id) {
                        start_listening(
                            &mut runner,
                            bb,
                            &mut playback,
                            &device,
                            volume,
                            &mut sound_error,
                            &mut listening,
                            &mut carry,
                        );
                    }
                }
                Cmd::ListenStop => {
                    runner.band_mut().listen_stop();
                    listening = None;
                    carry.clear();
                    if let Some(pb) = playback.as_mut() {
                        pb.flush();
                        pb.arm(false);
                    }
                }
                Cmd::Volume(v) => {
                    volume = v.clamp(0.0, 1.0);
                    if let Some(pb) = playback.as_mut() {
                        pb.set_volume(volume);
                    }
                }
            }
        }
        answers.extend(std::iter::from_fn(|| runner.receiver().take_answer()));
        let n = runner.pump(PUMP_FRAMES, &mut events);
        // the hours of the readings follow the receiver that came back after an outage (T44.41)
        if let Some(c) = runner.clock().filter(|c| **c != clock) {
            clock = c.clone();
            tap.set_clock(clock.clone());
        }
        let new_rows = runner.band_mut().take_rows();
        let tx = sending.load(Ordering::Relaxed);
        feed_tx |= tx;
        if let Some(q) = crate::ears::feed_quiet(runner.band_mut(), &mut feed, feed_tx) {
            feed_tx = tx;
            if let Ok(mut v) = shared.lock() {
                v.quiet = Some(q);
            }
        }
        // what was heard before a loss of the receiver says nothing of the band after it
        if feed.quiet().is_some() && runner.receiver().link_state() != LinkState::Running {
            feed.reset();
            if let Ok(mut v) = shared.lock() {
                v.quiet = None;
            }
        }
        for e in &events {
            table.apply(e);
            feed_readings(&mut tap, &table, e, &mut pending);
        }
        events.clear();
        pending.extend(tap.tick(runner.band().time_s()));
        table.tick(runner.band().time_s());
        if pending.len() > PENDING_READINGS {
            let cut = pending.len() - PENDING_READINGS;
            pending.drain(..cut);
        }
        // a gap or a retune ends the listening inside the decoder
        if listening.is_some() && runner.band().listening().is_none() {
            listening = None;
            carry.clear();
            if let Some(pb) = playback.as_mut() {
                pb.flush();
                pb.arm(false);
            }
        }
        audio.clear();
        runner.band_mut().take_listen_audio(&mut audio);
        if let Some(pb) = playback.as_mut() {
            carry.extend_from_slice(&audio);
            let k = if pb.queued_s() < QUEUE_S || !carry.is_empty() {
                pb.push(&carry)
            } else {
                0
            };
            carry.drain(..k);
            // keep at most two seconds of what the device would not take
            if carry.len() > 16_000 {
                let cut = carry.len() - 16_000;
                carry.drain(..cut);
            }
            pb.arm(listening.is_some());
            if pb.error().is_some() {
                // a playback that dies has lost its device; said in the language of the window, as in the view of an IQ file (B12)
                sound_error = Some(ListenError::DeviceMissing(pb.device_name().to_string()));
            }
        }
        let peak = runner.receiver().counters().take_peak();
        let now = Instant::now();
        if peak >= OVERLOAD_PEAK {
            overload_until = Some(now + OVERLOAD_HOLD);
        }
        let status_due = now.duration_since(last_status) >= STATUS_EVERY;
        if !new_rows.is_empty() || status_due || !pending.is_empty() || !answers.is_empty() {
            if status_due {
                last_status = now;
                geometry = runner.band().row_geometry();
            }
            if let Ok(mut v) = shared.lock() {
                for r in new_rows {
                    v.rows.push_back(r);
                }
                while v.rows.len() > PENDING_ROWS {
                    v.rows.pop_front();
                }
                v.geometry = geometry;
                v.readings.append(&mut pending);
                if v.readings.len() > PENDING_READINGS {
                    let cut = v.readings.len() - PENDING_READINGS;
                    v.readings.drain(..cut);
                }
                if !answers.is_empty() {
                    v.settings = Some(runner.receiver().settings());
                    v.answers.append(&mut answers);
                    let cut = v.answers.len().saturating_sub(PENDING_READINGS);
                    v.answers.drain(..cut);
                }
                if status_due {
                    let rx = runner.receiver();
                    v.link = Some(rx.link_state());
                    v.counters = rx.counters().snapshot();
                    v.settings = Some(rx.settings());
                    // (a receiver that brings nothing is not overdriven: its link says what is the matter)
                    v.overload = v.link == Some(LinkState::Running)
                        && overload_until.is_some_and(|t| now < t);
                    v.tracks = table.list();
                    v.found = runner.band().found_tracks();
                    v.time_s = runner.band().time_s();
                    v.now_unix = clock.at(v.time_s);
                    v.listening = listening;
                    v.sound_error = sound_error.clone();
                    v.error = runner.error().map(str::to_string);
                    v.decoder_failed = table.failed().map(str::to_string);
                }
            }
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    let mut last = Vec::new();
    let _ = runner.finish(&mut last);
}

/// Takes one event of the decoder into the readings: a character of a track goes to its transmission with the track's radio frequency
/// and SNR, the end of a track (not a segment break) closes its transmission, a gap or a retune forgets the open ones (what was heard
/// before and after is not one signal).
fn feed_readings(
    tap: &mut cw_spots::LiveReadings,
    table: &TrackTable,
    ev: &LiveEvent,
    out: &mut Vec<cw_spots::Reading>,
) {
    match ev {
        LiveEvent::Engine(t) => match &t.event {
            EngineEvent::Char { ch, .. } => {
                if let Some((rf, snr)) = table.rf_snr_of(t.track) {
                    // RTTY text makes spots that say RTTY (T44.20); the frequency is the middle of the pair
                    if t.track >= cw_iq::rttyband::RTTY_ID_BASE {
                        tap.mark_rtty(t.track);
                    }
                    out.extend(tap.push_char(t.track, ch, rf, Some(snr as f32), None));
                }
            }
            EngineEvent::WordCut { .. } => tap.cut_word(t.track),
            // the spots wait for the second opinion (T67.16)
            EngineEvent::FinalText { t: upto, chars, .. } => {
                out.extend(tap.final_text(t.track, *upto, chars));
            }
            _ => {}
        },
        LiveEvent::Closed { track, reason, .. } => {
            if !matches!(reason, CloseReason::Segment) {
                out.extend(tap.close_channel(*track));
            }
        }
        LiveEvent::Gap { .. } | LiveEvent::Retune { .. } => tap.discard_all(),
        LiveEvent::Opened { .. }
        | LiveEvent::Moved { .. }
        | LiveEvent::Skipped { .. }
        | LiveEvent::RttyInfo { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn start_listening(
    runner: &mut BandRunner,
    bb: f64,
    playback: &mut Option<Playback>,
    device: &Option<String>,
    volume: f32,
    sound_error: &mut Option<ListenError>,
    listening: &mut Option<f64>,
    carry: &mut Vec<f32>,
) {
    if playback.as_ref().is_some_and(|p| p.error().is_some()) {
        *playback = None;
    }
    if playback.is_none() {
        match Playback::new(device.as_deref()) {
            Ok(mut pb) => {
                pb.set_volume(volume);
                *sound_error = None;
                *playback = Some(pb);
            }
            Err(e) => *sound_error = Some(crate::iqlisten::output_error(&e)),
        }
    }
    carry.clear();
    if let Some(pb) = playback.as_mut() {
        pb.flush();
    }
    match runner.band_mut().listen_start(bb, None, None) {
        Ok(()) => *listening = Some(bb),
        Err(e) => *sound_error = Some(ListenError::Other(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_iq::decode::TrackEvent;

    fn opened(track: u32, bb: f64, snr: f64) -> LiveEvent {
        LiveEvent::Opened {
            track,
            bb_hz: bb,
            rf_hz: Some(7_000_000.0 + bb),
            t_first: 1.0,
            snr_db: snr,
        }
    }

    fn ch(track: u32, token: u8) -> LiveEvent {
        LiveEvent::Engine(TrackEvent {
            track,
            time_s: 2.0,
            event: EngineEvent::Char {
                channel: track,
                ch: DecodedChar::new(token, 2.0, 0.9),
            },
        })
    }

    /// T67.46c, B4: the last word of a track is open while it is being sent and over after a silence, although no space came.
    #[test]
    fn a_word_of_the_table_is_over_after_a_silence_without_a_space() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 100.0, 10.0));
        t.apply(&ch(1, 2));
        t.tick(2.1);
        assert!(t.list()[0].word_open);
        t.tick(2.4);
        assert!(t.list()[0].word_open, "a gap between letters");
        t.tick(30.0);
        assert!(!t.list()[0].word_open);
        assert!(!t.list()[0].text.ends_with(' '), "the text stays as it is");
        t.apply(&ch(1, 2));
        t.tick(30.1);
        assert!(t.list()[0].word_open);
    }

    /// FUNC7.8: a track whose model failed stays in the table and writes nothing; the window is told why, with the first error.
    #[test]
    fn the_error_of_a_decoder_of_a_track_is_kept_for_the_window() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 100.0, 10.0));
        assert_eq!(t.failed(), None);
        for (track, e) in [(1, "first"), (2, "second")] {
            t.apply(&LiveEvent::Engine(TrackEvent {
                track,
                time_s: 2.0,
                event: EngineEvent::DecoderStopped(e.into()),
            }));
        }
        assert_eq!(t.failed(), Some("first"));
    }

    /// T70.6: a station that moved has its new frequency in the table, for a click and for the readings the spots are made of; an unknown track changes nothing.
    #[test]
    fn a_station_that_moved_has_its_new_frequency_in_the_table() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 100.0, 10.0));
        for track in [1, 7] {
            t.apply(&LiveEvent::Moved {
                track,
                at_s: 60.0,
                bb_hz: 140.0,
                rf_hz: Some(7_030_140.0),
            });
        }
        assert_eq!((t.bb_of(1), t.bb_of(7)), (Some(140.0), None));
    }

    #[test]
    fn the_characters_of_an_rtty_track_make_a_reading_marked_rtty() {
        use cw_core::token::{encode, SPACE};
        let id = cw_iq::rttyband::RTTY_ID_BASE + 1;
        let mut table = TrackTable::default();
        let mut tap = cw_spots::LiveReadings::new(1_800_000_000.0);
        let mut out = Vec::new();
        let mut take = |e: &LiveEvent, table: &mut TrackTable, out: &mut Vec<_>| {
            table.apply(e);
            feed_readings(&mut tap, table, e, out);
        };
        take(&opened(id, 5_000.0, 18.0), &mut table, &mut out);
        for (i, c) in "CQ TEST SP9ABC SP9ABC".chars().enumerate() {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            let e = LiveEvent::Engine(TrackEvent {
                track: id,
                time_s: 2.0 + 0.3 * i as f64,
                event: EngineEvent::Char {
                    channel: id,
                    ch: DecodedChar::new(tok, 2.0 + 0.3 * i as f64, 0.95),
                },
            });
            take(&e, &mut table, &mut out);
        }
        take(
            &LiveEvent::Closed {
                track: id,
                reason: CloseReason::Ended,
                tx: Vec::new(),
            },
            &mut table,
            &mut out,
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].rtty);
        assert!(out[0].wpm.is_none());
    }

    #[test]
    fn the_characters_of_a_track_become_a_reading_at_the_exact_radio_frequency_of_the_track() {
        use cw_core::token::{encode, SPACE};
        let mut table = TrackTable::default();
        let mut tap = cw_spots::LiveReadings::new(1_800_000_000.0);
        let mut out = Vec::new();
        let mut take = |e: &LiveEvent, table: &mut TrackTable, out: &mut Vec<_>| {
            table.apply(e);
            feed_readings(&mut tap, table, e, out);
        };
        take(&opened(7, 5_000.0, 18.0), &mut table, &mut out);
        for (i, c) in "CQ TEST SP9ABC SP9ABC".chars().enumerate() {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            let e = LiveEvent::Engine(TrackEvent {
                track: 7,
                time_s: 2.0 + 0.3 * i as f64,
                event: EngineEvent::Char {
                    channel: 7,
                    ch: DecodedChar::new(tok, 2.0 + 0.3 * i as f64, 0.95),
                },
            });
            take(&e, &mut table, &mut out);
        }
        // a break of the same track into segments is no end of the transmission
        take(
            &LiveEvent::Closed {
                track: 7,
                reason: CloseReason::Segment,
                tx: Vec::new(),
            },
            &mut table,
            &mut out,
        );
        assert!(out.is_empty());
        take(
            &LiveEvent::Closed {
                track: 7,
                reason: CloseReason::Ended,
                tx: Vec::new(),
            },
            &mut table,
            &mut out,
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].call, "SP9ABC");
        // the frequency is the centre plus the offset of the track, not an audio tone
        assert!((out[0].rf_hz - 7_005_000.0).abs() < 1e-6);
        assert!((out[0].snr_db - 18.0).abs() < 1e-6);
        // a retune forgets what was open
        take(&opened(8, 1_000.0, 12.0), &mut table, &mut out);
        take(&ch(8, encode("E").unwrap()[0]), &mut table, &mut out);
        take(
            &LiveEvent::Retune {
                at_s: 3.0,
                center_hz: 7_100_000.0,
            },
            &mut table,
            &mut out,
        );
        take(
            &LiveEvent::Closed {
                track: 8,
                reason: CloseReason::Retune,
                tx: Vec::new(),
            },
            &mut table,
            &mut out,
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_track_gets_its_row_its_text_and_its_end() {
        let mut t = TrackTable::default();
        t.apply(&opened(3, 5_000.0, 20.0));
        t.apply(&opened(1, -9_000.0, 15.0));
        // the running ones are listed by frequency
        let l = t.list();
        assert_eq!(l.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(t.decoding(), 2);
        assert_eq!(t.bb_of(3), Some(5_000.0));
        assert_eq!(l[1].rf_hz, Some(7_005_000.0));
        // a character of a track nobody opened is nothing
        t.apply(&ch(9, 1));
        assert_eq!(t.list().len(), 2);
        t.apply(&LiveEvent::Closed {
            track: 3,
            reason: CloseReason::Ended,
            tx: Vec::new(),
        });
        let l = t.list();
        // the ended one goes behind the running one
        assert_eq!(l.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(l[1].state, TrackState::Ended);
        assert_eq!(t.decoding(), 1);
    }

    #[test]
    fn the_ended_tracks_go_first_when_the_table_is_full() {
        let mut t = TrackTable::default();
        for i in 0..(KEEP_TRACKS as u32 + 10) {
            t.apply(&opened(i, f64::from(i) * 100.0, 10.0));
            t.apply(&ch(i, 2));
            if i < 5 {
                t.apply(&LiveEvent::Closed {
                    track: i,
                    reason: CloseReason::Ended,
                    tx: Vec::new(),
                });
            }
        }
        let ids: Vec<u32> = t.list().iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), KEEP_TRACKS);
        // the five ended ones were the first to go
        assert!((0..5).all(|i| !ids.contains(&i)));
        assert!(ids.contains(&(KEEP_TRACKS as u32 + 9)));
        // the characters kept for a revision go with their row
        assert_eq!(t.tails.keys().filter(|id| !ids.contains(id)).count(), 0);
        assert_eq!(t.tails.len(), KEEP_TRACKS);
    }

    #[test]
    fn a_skipped_track_that_gets_a_decoder_is_decoded_and_a_cut_segment_goes_on() {
        let mut t = TrackTable::default();
        t.apply(&LiveEvent::Skipped {
            track: 4,
            bb_hz: 1_000.0,
            snr_db: 9.0,
        });
        assert_eq!(t.list()[0].state, TrackState::Skipped);
        t.apply(&opened(4, 1_000.0, 9.0));
        assert_eq!(t.list()[0].state, TrackState::Decoding);
        t.apply(&LiveEvent::Closed {
            track: 4,
            reason: CloseReason::Segment,
            tx: Vec::new(),
        });
        assert_eq!(t.list()[0].state, TrackState::Decoding);
        t.apply(&LiveEvent::Closed {
            track: 4,
            reason: CloseReason::Retune,
            tx: Vec::new(),
        });
        assert_eq!(t.list()[0].state, TrackState::Broken);
    }

    #[test]
    fn a_long_text_keeps_its_end_whole_characters() {
        let mut s = "ąęć".repeat(200);
        cut_front(&mut s, KEEP_TEXT);
        assert_eq!(s.chars().count(), KEEP_TEXT);
        let mut short = String::from("CQ");
        cut_front(&mut short, 10);
        assert_eq!(short, "CQ");
    }

    fn revision(track: u32, t0: f64, t1: f64, ctx: &str, second: bool) -> LiveEvent {
        use cw_core::token::encode;
        LiveEvent::Engine(TrackEvent {
            track,
            time_s: t0,
            event: EngineEvent::Revision {
                channel: track,
                t_start: t0,
                t_end: t1,
                raw: String::new(),
                ctx: ctx.into(),
                alternatives: Vec::new(),
                raw_tokens: Vec::new(),
                ctx_tokens: encode(ctx).unwrap(),
                ctx_times: Vec::new(),
                second,
                apart: false,
            },
        })
    }

    fn typed(track: u32, text: &str, from_s: f64) -> Vec<LiveEvent> {
        use cw_core::token::{encode, SPACE};
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                let tok = if c == ' ' {
                    SPACE
                } else {
                    encode(&c.to_string()).unwrap()[0]
                };
                let t = from_s + 0.3 * i as f64;
                LiveEvent::Engine(TrackEvent {
                    track,
                    time_s: t,
                    event: EngineEvent::Char {
                        channel: track,
                        ch: DecodedChar::new(tok, t, 0.9),
                    },
                })
            })
            .collect()
    }

    /// T67.7: a revision takes the place of the characters of its stretch in the text of the row, the characters before and after keep
    /// their times, so that a second revision finds its own stretch; an empty one takes the characters away.
    #[test]
    fn a_revision_replaces_the_characters_of_its_stretch_in_the_text_of_the_row() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        for e in typed(1, "CQ DE SP9ABL K", 10.0) {
            t.apply(&e);
        }
        assert_eq!(t.list()[0].text, "CQ DE SP9ABL K");
        // the letters of SP9ABL are the characters 6 to 11, at 11.8 to 13.3 s
        t.apply(&revision(1, 11.8, 13.3, "SP9ABC", true));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K");
        // a longer text keeps the characters around it; a second revision finds the stretch of the first by its times
        t.apply(&revision(1, 11.8, 13.3, "SP9ABC/P", false));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC/P K");
        // nobody sent it: the stretch goes, the rest stays
        t.apply(&revision(1, 11.8, 13.4, "", true));
        assert_eq!(t.list()[0].text, "CQ DE  K");
        // a track nobody opened, or a revision before any text, is nothing
        t.apply(&revision(9, 1.0, 2.0, "X", true));
        assert_eq!(t.list().len(), 1);
        // a character that comes later goes to the end as before
        for e in typed(1, "R", 20.0) {
            t.apply(&e);
        }
        assert_eq!(t.list()[0].text, "CQ DE  KR");
    }

    /// T67.7: the space of a long pause has the time of the first letter after it. It is no part of the text of the revision, so it stays between
    /// the two transmissions; a space that is a part of the revised text goes with it.
    #[test]
    fn a_revision_keeps_the_space_of_the_pause_before_its_transmission() {
        let table = || {
            let mut t = TrackTable::default();
            t.apply(&opened(1, 1_000.0, 20.0));
            let mut events = typed(1, "CQ DE SP9ABC K", 10.0);
            events.extend(typed(1, " ", 20.0));
            events.extend(typed(1, "DL1ABL", 20.0));
            events.iter().for_each(|e| t.apply(e));
            t
        };
        let mut t = table();
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K DL1ABL");
        t.apply(&revision(1, 20.0, 21.5, "DL1ABC", true));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K DL1ABC");
        // the text of the event begins with that space
        let mut t = table();
        let mut e = revision(1, 20.0, 21.5, " DL1ABC", true);
        if let LiveEvent::Engine(TrackEvent {
            event: EngineEvent::Revision { raw_tokens, .. },
            ..
        }) = &mut e
        {
            *raw_tokens = cw_core::token::encode(" DL1ABL").unwrap();
        }
        t.apply(&e);
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K DL1ABC");
    }

    /// T67.7: the end of a segment with no text of its own keeps the text and the times of the row, so a revision that comes after it still
    /// finds its stretch.
    #[test]
    fn a_revision_after_the_end_of_a_segment_finds_its_stretch() {
        let mut t = TrackTable::default();
        t.apply(&opened(2, 1_000.0, 20.0));
        for e in typed(2, "CQ DE", 10.0) {
            t.apply(&e);
        }
        t.apply(&LiveEvent::Closed {
            track: 2,
            reason: CloseReason::Segment,
            tx: Vec::new(),
        });
        t.apply(&revision(2, 10.0, 10.3, "TU", true));
        assert_eq!(t.list()[0].text, "TU DE");
    }

    /// A finished transmission as the decoder writes it at the end of a track.
    fn finished(track: u32, t_start: f64, t_end: f64, text: &str) -> cw_iq::decode::TxLine {
        serde_json::from_value(serde_json::json!({
            "ev": "tx", "track": track, "seq": 0, "t_start": t_start, "t_end": t_end, "unix_start": null, "bb_hz": 0.0, "rf_hz": null,
            "wpm": null, "level": null, "snr_db": 20.0, "text": text, "calls": [], "conf_min": 0.9, "conf_mean": 0.9,
            "cut_start": false, "cut_end": false, "dup_of": null, "gaps": 0, "gap_s": 0.0, "chars": []
        }))
        .unwrap()
    }

    fn closed(track: u32, reason: CloseReason, tx: Vec<cw_iq::decode::TxLine>) -> LiveEvent {
        LiveEvent::Closed { track, reason, tx }
    }

    /// T67.33b: the end of a track puts the finished text in the place of its last transmission only; the overs before it stay. A new
    /// decoder of the same track goes on after them, and its end leaves them too.
    #[test]
    fn the_end_of_a_track_keeps_the_overs_before_the_last_one() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        let mut events = typed(1, "CQ DE SP9ABC K", 10.0);
        events.extend(typed(1, " ", 20.0));
        events.extend(typed(1, "UR 5NM", 20.0));
        events.iter().for_each(|e| t.apply(e));
        t.apply(&closed(
            1,
            CloseReason::Segment,
            vec![
                finished(1, 9.8, 13.9, "CQ DE SP9ABC K"),
                finished(1, 19.8, 21.5, "UR 5NN"),
            ],
        ));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K UR 5NN");
        // the correction of the last over may still come
        t.apply(&revision(1, 20.0, 21.5, "UR 599", true));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K UR 599");
        t.apply(&opened(1, 1_000.0, 20.0));
        for e in typed(1, "TV", 30.0) {
            t.apply(&e);
        }
        t.apply(&closed(
            1,
            CloseReason::Ended,
            vec![finished(1, 29.8, 30.3, "TU")],
        ));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K UR 599 TU");
    }

    /// T67.33b: the second opinion of an over that comes when the next one has begun changes its own over, and the end of the track the
    /// last one.
    #[test]
    fn a_second_opinion_that_comes_after_the_next_over_began_changes_its_own_over() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        let mut events = typed(1, "CQ DE SP9ABL K", 10.0);
        events.extend(typed(1, " ", 20.0));
        events.extend(typed(1, "UR", 20.0));
        events.push(revision(1, 10.0, 13.9, "CQ DE SP9ABC K", true));
        events.extend(typed(1, " 5NM", 20.6));
        events.iter().for_each(|e| t.apply(e));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K UR 5NM");
        let last = finished(1, 19.8, 21.5, "UR 5NN");
        t.apply(&closed(1, CloseReason::Ended, vec![last]));
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC K UR 5NN");
    }

    /// T67.33b: the limit of the text of a row holds for all its overs together, and the end of a track finds its over behind the cut.
    #[test]
    fn many_overs_keep_the_newest_characters_of_the_row() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        for i in 0..30 {
            for e in typed(1, "CQ DE SP9ABL ", 10.0 + 10.0 * f64::from(i)) {
                t.apply(&e);
            }
        }
        t.apply(&closed(
            1,
            CloseReason::Ended,
            vec![finished(1, 299.8, 303.4, "CQ DE SP9ABC")],
        ));
        let text = t.list()[0].text.clone();
        assert!(
            text.trim_end().ends_with("CQ DE SP9ABL CQ DE SP9ABC"),
            "{text}"
        );
        assert!(text.chars().count() <= KEEP_TEXT, "{text}");
        // an over longer than the limit keeps its end
        let long = format!("{}SP9ABC", "TEST ".repeat(60));
        t.apply(&opened(2, 2_000.0, 20.0));
        for e in typed(2, &long, 10.0) {
            t.apply(&e);
        }
        let last = finished(2, 9.8, 10.0 + 0.3 * long.len() as f64, &long);
        t.apply(&closed(2, CloseReason::Ended, vec![last]));
        let l = t.list();
        let row = l.iter().find(|e| e.id == 2).unwrap();
        assert_eq!(row.text.chars().count(), KEEP_TEXT);
        assert!(row.text.ends_with("TEST SP9ABC"), "{}", row.text);
    }

    /// The rows a station of three overs gets from the real decoder, the second over `d` Hz higher and the third `2 d`.
    fn rows_of_three_overs(d: f64) -> Vec<TrackEntry> {
        use cw_sim::iq::{render_iq, IqScene, IqStation};
        let model = cw_iq::trackdec::load_model(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7"),
        )
        .unwrap();
        let rate = 48_000u32;
        let over = |text: &str, start_s: f64, shift: f64| IqStation {
            text: text.into(),
            wpm: 28.0,
            offset_hz: 3_000.0 + shift,
            snr_db: 20.0,
            start_s,
            repeat_gap_s: None,
            carrier: false,
        };
        let x = render_iq(&IqScene {
            seed: 1,
            sample_rate: rate,
            duration_s: 58.0,
            noise_dbfs: -45.0,
            stations: vec![
                over("CQ CQ DE SP9ABC K", 2.0, 0.0),
                over("DL1ABC DE SP9ABC UR 599", 14.0, d),
                over("NAME IS ADAM QTH KRAKOW", 28.0, 2.0 * d),
            ],
        });
        let cfg = LiveConfig::new(rate, Some(7_000_000.0));
        let mut b = cw_iq::live::LiveBand::new(cfg, model).unwrap();
        let (mut table, mut out) = (TrackTable::default(), Vec::new());
        for x in x.chunks(rate as usize / 10) {
            b.push(x, &mut out).unwrap();
            out.drain(..).for_each(|e| table.apply(&e));
        }
        b.finish(&mut out).unwrap();
        out.drain(..).for_each(|e| table.apply(&e));
        table.list()
    }

    fn all_three_overs_are_in_one_row(rows: &[TrackEntry]) {
        assert_eq!(rows.len(), 1, "{rows:?}");
        for over in ["DE SP9ABC K", "DL1ABC DE SP9ABC UR 599", "ADAM QTH KRAKOW"] {
            assert!(rows[0].text.contains(over), "{over}: {rows:?}");
        }
    }

    /// T67.33b: a station with short pauses on one frequency keeps one row with all its overs.
    #[test]
    fn a_station_with_short_pauses_keeps_its_overs_in_its_row() {
        all_three_overs_are_in_one_row(&rows_of_three_overs(0.0));
    }

    /// T67.33b: the same when each over is 10 Hz higher than the one before.
    #[test]
    fn a_station_that_drifts_a_little_keeps_its_overs_in_its_row() {
        all_three_overs_are_in_one_row(&rows_of_three_overs(10.0));
    }
}
