//! The mode "Band" of the live SDR in the program (T44.11, M44): a thread takes the IQ stream of a receiver into a
//! [`cw_sdr::band::BandRunner`] (the spectrum rows of the picture, the tracks found by the detector and one decoder for each), plays
//! the signal the person listens to, and keeps what the window needs in [`BandView`]. The window polls it, never waits for it.
//!
//! The decoding is that of `cw_iq::live` (the same code `cw-cli sdr decode` runs). Nothing here starts a thread until the person
//! starts the band mode (threshold U1c as for the receiver mode).

use cw_audio::Playback;
use cw_core::decoder::chars_to_string;
use cw_decode::Model;
use cw_engine::EngineEvent;
use cw_iq::live::{CloseReason, LiveConfig, LiveEvent, WaterRow};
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
/// The longest text kept of a track, characters.
const KEEP_TEXT: usize = 240;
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
}

/// The table of signals, built from the events of the decoder.
#[derive(Default)]
pub struct TrackTable {
    entries: BTreeMap<u32, TrackEntry>,
}

impl TrackTable {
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
                });
                // a track that went on after a segment (or was skipped before) is decoded now
                e.state = TrackState::Decoding;
                e.bb_hz = *bb_hz;
                e.rf_hz = *rf_hz;
                e.snr_db = *snr_db;
            }
            LiveEvent::Engine(t) => {
                if let EngineEvent::Char { ch, .. } = &t.event {
                    if let Some(e) = self.entries.get_mut(&t.track) {
                        e.text.push_str(&chars_to_string(std::slice::from_ref(ch)));
                        cut_front(&mut e.text, KEEP_TEXT);
                    }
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
                    // the finished text has the revision and the context; the live text was only the characters as they came
                    if let Some(last) = tx.last() {
                        if !last.text.trim().is_empty() {
                            e.text = last.text.trim().to_string();
                            cut_front(&mut e.text, KEEP_TEXT);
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
                }
                None => break,
            }
        }
    }

    /// The entries, the running ones first, then by frequency.
    pub fn list(&self) -> Vec<TrackEntry> {
        let mut v: Vec<TrackEntry> = self.entries.values().cloned().collect();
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
    pub sound_error: Option<String>,
    /// The sample rate of the stream, frames per second.
    pub rate: u32,
    /// Callsign readings of the finished transmissions (each with the exact radio frequency of its track, T44.13) that the window has not
    /// taken yet; the oldest go first when the window does not take them.
    pub readings: Vec<cw_spots::Reading>,
    /// Unix time of stream time 0 (the clock when the thread started).
    pub start_unix: f64,
}

/// Readings the thread keeps for the window at most.
const PENDING_READINGS: usize = 256;

enum Cmd {
    Retune(f64),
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
    handle: Option<std::thread::JoinHandle<()>>,
    /// The name of the device (empty for the Demo).
    pub name: String,
}

impl BandRun {
    /// Starts decoding what `rx` delivers. `device` is the output device for listening (`None` = the system default). An error is
    /// the text for the person (the model or the rate cannot be used).
    pub fn start(
        rx: Receiver,
        name: String,
        model: Arc<Model>,
        max_tracks: usize,
        rtty: bool,
        device: Option<String>,
    ) -> Result<BandRun, String> {
        let settings = rx.settings();
        let mut cfg = LiveConfig::new(settings.sample_rate, Some(settings.center_hz));
        cfg.max_tracks = max_tracks.clamp(1, 32);
        cfg.row_hz = ROW_HZ;
        cfg.rtty = rtty;
        let runner = BandRunner::new(rx, cfg, model).map_err(|e| e.to_string())?;
        let shared = Arc::new(Mutex::new(BandView {
            rate: settings.sample_rate,
            settings: Some(settings),
            ..BandView::default()
        }));
        let (tx, cmd_rx) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        let (sh, q) = (Arc::clone(&shared), Arc::clone(&quit));
        let handle = std::thread::Builder::new()
            .name("band".into())
            .spawn(move || run(runner, cmd_rx, sh, q, device))
            .map_err(|e| e.to_string())?;
        Ok(BandRun {
            shared,
            tx,
            quit,
            handle: Some(handle),
            name,
        })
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
        let _ = self.tx.send(Cmd::Retune(center_hz));
    }

    /// Listens to the signal at baseband frequency `bb_hz`.
    pub fn listen_bb(&self, bb_hz: f64) {
        let _ = self.tx.send(Cmd::ListenBb(bb_hz));
    }

    /// Listens to a track of the table (at the frequency it has now).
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

/// The body of the thread.
fn run(
    mut runner: BandRunner,
    cmds: CmdRx<Cmd>,
    shared: Arc<Mutex<BandView>>,
    quit: Arc<AtomicBool>,
    device: Option<String>,
) {
    let mut table = TrackTable::default();
    let mut events: Vec<LiveEvent> = Vec::new();
    let mut audio: Vec<f32> = Vec::new();
    let mut carry: Vec<f32> = Vec::new();
    let mut playback: Option<Playback> = None;
    let mut volume = 0.5f32;
    let mut sound_error: Option<String> = None;
    let mut listening: Option<f64> = None;
    let mut last_status = Instant::now() - STATUS_EVERY;
    let mut overload_until: Option<Instant> = None;
    let mut geometry = runner.band().row_geometry();
    // the callsign readings of the tracks (the spot server of the window turns them into spots)
    let start_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let mut tap = cw_spots::LiveReadings::new(start_unix);
    let mut pending: Vec<cw_spots::Reading> = Vec::new();
    if let Ok(mut v) = shared.lock() {
        v.start_unix = start_unix;
    }
    while !quit.load(Ordering::Relaxed) {
        while let Ok(c) = cmds.try_recv() {
            match c {
                Cmd::Command(c) => {
                    let _ = runner.receiver().command(c);
                }
                Cmd::Retune(hz) => {
                    let _ = runner.receiver().command(Command::Retune(hz));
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
        let n = runner.pump(PUMP_FRAMES, &mut events);
        let new_rows = runner.band_mut().take_rows();
        for e in &events {
            table.apply(e);
            feed_readings(&mut tap, &table, e, &mut pending);
        }
        events.clear();
        pending.extend(tap.tick(runner.band().time_s()));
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
            if let Some(e) = pb.error() {
                sound_error = Some(format!("{e:?}"));
            }
        }
        let peak = runner.receiver().counters().take_peak();
        let now = Instant::now();
        if peak >= OVERLOAD_PEAK {
            overload_until = Some(now + OVERLOAD_HOLD);
        }
        let status_due = now.duration_since(last_status) >= STATUS_EVERY;
        if !new_rows.is_empty() || status_due || !pending.is_empty() {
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
                if status_due {
                    let rx = runner.receiver();
                    v.link = Some(rx.link_state());
                    v.counters = rx.counters().snapshot();
                    v.settings = Some(rx.settings());
                    v.overload = overload_until.is_some_and(|t| now < t);
                    v.tracks = table.list();
                    v.found = runner.band().found_tracks();
                    v.time_s = runner.band().time_s();
                    v.listening = listening;
                    v.sound_error = sound_error.clone();
                    v.error = runner.error().map(str::to_string);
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
        LiveEvent::Engine(t) => {
            if let EngineEvent::Char { ch, .. } = &t.event {
                if let Some((rf, snr)) = table.rf_snr_of(t.track) {
                    // RTTY text makes spots that say RTTY (T44.20); the frequency is the middle of the pair
                    if t.track >= cw_iq::rttyband::RTTY_ID_BASE {
                        tap.mark_rtty(t.track);
                    }
                    out.extend(tap.push_char(t.track, ch, rf, Some(snr as f32), None));
                }
            }
        }
        LiveEvent::Closed { track, reason, .. } => {
            if !matches!(reason, CloseReason::Segment) {
                out.extend(tap.close_channel(*track));
            }
        }
        LiveEvent::Gap { .. } | LiveEvent::Retune { .. } => tap.discard_all(),
        LiveEvent::Opened { .. } | LiveEvent::Skipped { .. } | LiveEvent::RttyInfo { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn start_listening(
    runner: &mut BandRunner,
    bb: f64,
    playback: &mut Option<Playback>,
    device: &Option<String>,
    volume: f32,
    sound_error: &mut Option<String>,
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
            Err(e) => *sound_error = Some(e.to_string()),
        }
    }
    carry.clear();
    if let Some(pb) = playback.as_mut() {
        pb.flush();
    }
    match runner.band_mut().listen_start(bb, None, None) {
        Ok(()) => *listening = Some(bb),
        Err(e) => *sound_error = Some(e.to_string()),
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
}
