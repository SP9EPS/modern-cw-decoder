//! GUI state driven by engine events. Pure logic, testable without a window.

use crate::alert::AlertCenter;
use crate::revision::AppliedRevision;
use crate::waterfall::WfHistory;
use cw_core::decoder::DecodedChar;
use cw_core::token::token_str;
use cw_engine::{CallCandidate, EngineEvent};

/// Callsign candidates the panel keeps (newest first).
pub const MAX_CALLS: usize = 12;

/// One decoded channel as the GUI sees it.
#[derive(Clone, Debug)]
pub struct ChannelView {
    /// Channel id.
    pub id: u32,
    /// Current frequency (follows AFC through status events).
    pub freq_hz: f64,
    /// Speed estimate, if known.
    pub wpm: Option<f32>,
    /// Decoded characters.
    pub chars: Vec<DecodedChar>,
    /// Revised transmissions (applied when the text is drawn; the raw `chars` stay).
    pub revisions: Vec<AppliedRevision>,
    /// Zone warnings (T10.4): (end of the transmission, message), drawn as a marker.
    pub zone_marks: Vec<(f64, String)>,
    /// The newest "settled up to" time of the channel (T48.5): its text up to this stream time will not change any more.
    /// `None` while "revise as it goes" is not in force (the text has its ordinary look); with it in force, `NEG_INFINITY` until the first
    /// `Settled` event of the channel (all its text may still change), then the time of the event.
    pub settled_t: Option<f64>,
    /// True once the engine closed the channel.
    pub closed: bool,
    /// Stream time at which the channel was closed.
    pub closed_at_s: Option<f64>,
}

/// One character of the transcript written next to a recording.
#[derive(Clone, Debug, PartialEq)]
pub struct RecChar {
    /// Channel id.
    pub channel: u32,
    /// Time since the start of the recording, seconds.
    pub time_s: f64,
    /// The character (prosigns as `<SK>`).
    pub text: String,
}

/// The tooltip of a zone warning marker.
pub fn zone_message(w: &cw_engine::ZoneWarning) -> String {
    let allowed: Vec<String> = w.allowed.iter().map(|z| format!("{z:02}")).collect();
    crate::strings::fill(
        crate::strings::s().zone_mismatch,
        &[&format!("{:02}", w.zone), &w.call, &allowed.join(", ")],
    )
}

/// A line in the transcript that says from when another work area is in force (T15.13).
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    /// Stream time at which the area was switched.
    pub t_s: f64,
    /// The text of the line, e.g. `— Contest · CQ WW CW —`.
    pub text: String,
}

/// What [`AppState::clear_text`] takes away, kept for "Undo".
#[derive(Clone, Debug)]
pub struct TextSnapshot {
    calls: Vec<CallCandidate>,
    exch: cw_lang::qso::QsoBank,
    dx: cw_lang::dxwatch::DxWatch,
    notes: cw_lang::qsonotes::QsoNotes,
    dividers: Vec<Divider>,
    channels: Vec<ChannelView>,
}

/// A speed measured within this many Hz is the speed of the same signal after a restart of the session.
const LAST_WPM_HZ: f64 = 20.0;
/// How long (stream seconds) a measured speed stands for a signal that has not measured its own yet: the restart of a session lasts
/// a moment, a different station on the same frequency minutes later is not that station (RC6-12).
pub const LAST_WPM_KEEP_S: f64 = 20.0;
/// How many frequencies keep their last speed; the oldest is dropped for a new one.
pub const LAST_WPM_MAX: usize = 32;

/// Everything the panels draw.
#[derive(Clone, Debug, Default)]
pub struct AppState {
    /// Channels in order of opening.
    pub channels: Vec<ChannelView>,
    /// Spectrum history.
    pub waterfall: WfHistory,
    /// Where the confirmed tracks are, from the same spectrum rows: a click in the waterfall snaps to one (T39.67).
    pub tracks: cw_engine::waterfall::TrackFinder,
    /// Callsign candidates (T14.11), newest first, at most [`MAX_CALLS`]; a candidate that gets
    /// more evidence moves to the top.
    pub calls: Vec<CallCandidate>,
    /// How many candidates are kept (the setting); 0 means [`MAX_CALLS`].
    pub calls_limit: usize,
    /// The "my callsign" alarm (T15.9): the matcher, the banner, the history, the highlights.
    pub alert: AlertCenter,
    /// The exchange of the last contest QSO (T15.17); a view over the decoded words.
    pub exch: cw_lang::qso::QsoBank,
    /// The zone warnings of the engine that wait for the evidence of the card: the sign in the text is drawn when the card is sure
    /// (RU5-3): channel id, end of the transmission and the text of the warning.
    zone_hold: cw_lang::qso::ZoneSignHold<(u32, f64, String)>,
    /// The latest measured speed at a frequency (frequency in Hz, WPM, stream time of the measurement): a restart of the session that
    /// keeps the signal ("Set" on the DX card) shows it again at once instead of "--" (RU5-16). It lives [`LAST_WPM_KEEP_S`] seconds
    /// of stream time, at most [`LAST_WPM_MAX`] frequencies (the oldest goes) and Clear forgets it (RC6-12).
    last_wpm: Vec<(f64, f32, f64)>,
    /// The channel whose card is shown while the cards are per channel (`None` = the one that spoke last).
    pub card_channel: Option<u32>,
    /// The rhythm of the DX station (T15.18); a view over the decoded words.
    pub dx: cw_lang::dxwatch::DxWatch,
    /// The notes of the ragchew QSO (T15.19); a view over the decoded words.
    pub notes: cw_lang::qsonotes::QsoNotes,
    /// Stream times of the operator's "decoded wrongly" marks (T15.20).
    pub marks: Vec<f64>,
    /// Lines marking work-area switches, in time order.
    pub dividers: Vec<Divider>,
    /// Last problem reported by the engine, shown in red.
    pub last_error: Option<String>,
    /// Stream time of the latest status event.
    pub stream_time_s: f64,
    /// Input peak of the latest status event, dBFS (-120 before the first one).
    pub input_peak_dbfs: f32,
    /// The input counts as overloaded until this stream time (T15.11).
    pub overload_until_s: f64,
    /// Seconds recorded so far, while a recording runs.
    pub recording_s: Option<f64>,
    /// Stream time of the last decoded character that is not a space (the indicator of the reception state, T51.2).
    last_char_s: Option<f64>,
    /// Stream time of the start of the running recording.
    rec_start_s: Option<f64>,
    /// Characters decoded during the running recording.
    rec_log: Vec<RecChar>,
    rec_finished: bool,
    /// Seconds added to the stream times of the engine session that is running (a later session starts at 0 again).
    time_base_s: f64,
    /// Added to the channel numbers of the running engine session.
    channel_base: u32,
    /// Added to the numbers of its callsign candidates.
    call_base: u32,
    /// Where dimming could apply, by stream time (B2): which receiver the text of a paragraph came from.
    pub dim_scope: crate::transcript::DimScope,
    /// When the operator transmitted (T40.9, from the PTT of the radio): what is decoded then is the operator's own signal, so it makes
    /// no alarm, chip, card or note, and its paragraph is labelled with the own sender. Empty without a source of the transmit state.
    pub tx: cw_lang::txgate::TxGate,
    /// "Revise as it goes" is in force in the running engine session (T48.5): a channel without a `Settled` event yet is dimmed whole.
    /// Set by the app from its settings while a session runs, and off when there is none, so a session that ended or was interrupted
    /// never leaves text dimmed.
    rolling_active: bool,
    /// The learning view (M49): the reveal logic shared with the page (`cw_lang::reveal`); fed with every engine event.
    pub learn: cw_lang::reveal::LearnModel,
    /// The quiz after an exchange in the Learn area (T49.12): the question that is open; nothing of it is saved.
    pub quiz: cw_lang::quiz::QuizModel,
    /// The key-down stretches for the dots-and-dashes bar of the Learn area (T49.6), from `EngineEvent::KeyRun`.
    pub keybar: cw_lang::keybar::KeyBar,
    /// The chain of overs of each channel and the repeats in it (T49.14).
    pub repeats: cw_lang::repeat::RepeatTracker,
    /// The speed and the strength of every channel in time, for the trace under the rows of the Learn area (T49.15).
    pub trace: cw_lang::trace::TraceBoard,
    /// The "Stations" card of the Learn area (T49.8): frequency, speed, strength and the light of every open channel, from the status events.
    pub stations: cw_lang::station_grade::StationBoard,
    /// The "Radar" card of the Contest area (M50): the stations of the received slice with the phase of their newest transmission. A reader
    /// of the events that decides nothing; fed only while [`AppState::radar_on`].
    pub radar: cw_lang::radar::RadarBoard,
    /// The work area is the Contest: the radar is fed (a board that is off keeps nothing).
    pub radar_on: bool,
    /// Smart S&P and the queue "Next Best Station" (M50, T50.3 and T50.4) over the rows of the radar: a reader that decides nothing about the
    /// decoding and sends nothing anywhere.
    pub sap: cw_lang::sap::SapBoard,
    /// The last characters of the main reading with their time and tone: what "Magic selection" shows as the original next to its re-reading
    /// (T50.7). Written to here and only read there.
    pub heard: cw_lang::magnify::HeardLog,
}

impl AppState {
    /// Starts a later engine session on the text that is already here (a file played over a sound-card capture): the
    /// open channels are closed, and from now on the times, channel numbers and candidate numbers of the engine are
    /// shifted so that they continue after the earlier ones. Returns the stream time at which the new session starts.
    #[cfg(test)]
    pub fn begin_session(&mut self) -> f64 {
        self.begin_session_not_before(0.0)
    }

    /// Like [`AppState::begin_session`], and the new session does not start before the stream time `min_start_s`: with the
    /// UTC anchor of the capture, that is the place the wall clock has reached, so that a file opened ten minutes after the
    /// earlier one ended has the time of its start in its UTC times (L6-4), as on the page.
    pub fn begin_session_not_before(&mut self, min_start_s: f64) -> f64 {
        let end = self
            .channels
            .iter()
            .flat_map(|c| c.chars.last().map(|ch| ch.time_s))
            .fold(self.stream_time_s, f64::max);
        let mut shut = Vec::new();
        for c in self.channels.iter_mut().filter(|c| !c.closed) {
            c.closed = true;
            c.closed_at_s = Some(end);
            shut.push(c.id);
        }
        // the open words of the closed channels end, and the CQ station of the capture names nobody in the file (L8-a15)
        for id in shut {
            self.radar.on_closed(id, end);
            self.exch.end_channel(id);
        }
        // the text of the earlier session is final: nothing of it stays dimmed as "not settled yet" (T48.5)
        self.clear_settled();
        // the candidate ids of the next session start after the ones of this one (RC-10: this was computed after the cards were
        // emptied, so it never saw them)
        let next_call_base = self
            .calls
            .iter()
            .map(|c| c.id + 1)
            .max()
            .unwrap_or(0)
            .max(self.call_base);
        // the text stays, the cards start fresh: the chips, the exchange, the DX rhythm and the notes
        // of the capture name nobody in the file
        self.fresh_cards();
        self.tracks.clear();
        self.time_base_s = (end + 1.0).max(if min_start_s.is_finite() {
            min_start_s
        } else {
            0.0
        });
        self.channel_base = self
            .channels
            .iter()
            .map(|c| c.id + 1)
            .max()
            .unwrap_or(0)
            .max(self.channel_base);
        self.call_base = next_call_base;
        self.stream_time_s = self.time_base_s;
        self.time_base_s
    }

    /// Whether the text here comes in part from an engine session that ended before the running one began
    /// ([`AppState::begin_session`] was called).
    pub fn has_earlier_session(&self) -> bool {
        self.time_base_s > 0.0
    }

    /// Seconds of stream time since the later of the start of the running session and the last decoded character that is not a
    /// space (T51.2): how long nothing has been read. The characters of an earlier session count only by their time, so they
    /// never make a later session look heard.
    pub fn quiet_for_s(&self) -> f64 {
        let since = self
            .last_char_s
            .unwrap_or(f64::NEG_INFINITY)
            .max(self.time_base_s);
        (self.stream_time_s - since).max(0.0)
    }

    /// Whether the stream of the running session has begun: a status event of this session arrived. The stream time of an
    /// earlier session stays until then, so it does not say that a later session has begun (the page resets it at each start).
    pub fn session_begun(&self) -> bool {
        self.stream_time_s > self.time_base_s
    }

    /// Seconds of the engine session that is running (the place in a file that plays over earlier text); the whole
    /// stream time when no earlier session came before.
    pub fn session_time_s(&self) -> f64 {
        (self.stream_time_s - self.time_base_s).max(0.0)
    }

    /// The event of the running engine session in the numbering of this state (see [`AppState::begin_session`]).
    /// The event as [`State::apply`] sees it (channel numbers and times shifted by the bases of the session), for the spot feed, which keeps
    /// to the same numbers and the same stream time as the transmit gate. Only the events the feed reads are copied.
    pub(crate) fn shifted_for_feed(&self, ev: &EngineEvent) -> EngineEvent {
        match ev {
            EngineEvent::Char { .. }
            | EngineEvent::Status { .. }
            | EngineEvent::ChannelOpened { .. }
            | EngineEvent::ChannelClosed { .. } => self.shifted(ev.clone()),
            _ => EngineEvent::RecordingStopped,
        }
    }

    fn shifted(&self, mut ev: EngineEvent) -> EngineEvent {
        let (t, ch, call) = (self.time_base_s, self.channel_base, self.call_base);
        if t == 0.0 && ch == 0 && call == 0 {
            return ev;
        }
        match &mut ev {
            EngineEvent::ChannelOpened {
                channel, time_s, ..
            }
            | EngineEvent::ChannelClosed { channel, time_s } => {
                *channel += ch;
                *time_s += t;
            }
            EngineEvent::Char { channel, ch: c } => {
                *channel += ch;
                c.time_s += t;
            }
            EngineEvent::Status {
                stream_time_s,
                channels,
                ..
            } => {
                *stream_time_s += t;
                for c in channels {
                    c.channel += ch;
                }
            }
            EngineEvent::RecordingStarted { stream_time_s } => *stream_time_s += t,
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
                *channel += ch;
                *t_start += t;
                *t_end += t;
            }
            EngineEvent::CallCandidate(c) => {
                c.id += call;
                // the cards per channel route the candidate by its channel: the numbering of this state, as the channel's own
                c.channel += ch;
                c.t_first += t;
                c.t_last += t;
            }
            EngineEvent::Features { channel, .. } => *channel += ch,
            EngineEvent::KeyRun {
                channel,
                t_start,
                t_end,
            } => {
                *channel += ch;
                *t_start += t;
                *t_end += t;
            }
            EngineEvent::Settled {
                channel,
                t: settled,
                ..
            } => {
                *channel += ch;
                *settled += t;
            }
            EngineEvent::Spectrum { .. }
            | EngineEvent::RecordingStopped
            | EngineEvent::Error(_) => {}
        }
        ev
    }

    /// Forgets the "settled up to" times of all channels (T48.5): the text looks as it did before, e.g. when "revise as it goes"
    /// is switched off or the area has another profile.
    pub fn clear_settled(&mut self) {
        for c in &mut self.channels {
            c.settled_t = None;
        }
    }

    /// Whether "revise as it goes" is in force in the running session ([`AppState::set_rolling_active`]).
    #[cfg(test)]
    pub fn rolling_active(&self) -> bool {
        self.rolling_active
    }

    /// Tells the state whether "revise as it goes" is in force in the running engine session (T48.5). In force: a channel that has
    /// no `Settled` event yet is dimmed whole until its first one (the text of the first transmission is not final before it); the
    /// text that is here already, from before the option was switched on, keeps its look. Not in force (the option off, another
    /// area or decoder, an IQ file, no session): every time is forgotten and the text has its ordinary look. Calling it again with
    /// the same value changes nothing.
    pub fn set_rolling_active(&mut self, on: bool) {
        if on == self.rolling_active {
            return;
        }
        self.rolling_active = on;
        if !on {
            self.clear_settled();
            return;
        }
        for c in self.channels.iter_mut().filter(|c| !c.closed) {
            if c.settled_t.is_none() {
                c.settled_t = Some(c.chars.last().map_or(f64::NEG_INFINITY, |ch| ch.time_s));
            }
        }
    }

    /// Applies one engine event.
    pub fn apply(&mut self, ev: EngineEvent) {
        let ev = self.shifted(ev);
        match ev {
            EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
            } => {
                self.exch.set_channel_freq(channel, freq_hz);
                if self.radar_on {
                    self.radar.on_opened(channel, freq_hz, time_s);
                }
                self.channels.push(ChannelView {
                    zone_marks: Vec::new(),
                    id: channel,
                    freq_hz,
                    wpm: None,
                    chars: Vec::new(),
                    revisions: Vec::new(),
                    // with the option in force a new channel is dimmed until its first `Settled` (T48.5)
                    settled_t: self.rolling_active.then_some(f64::NEG_INFINITY),
                    closed: false,
                    closed_at_s: None,
                });
            }
            EngineEvent::KeyRun {
                channel,
                t_start,
                t_end,
            } => self.keybar.on_run(channel, t_start, t_end),
            EngineEvent::Char { channel, ch } => {
                self.learn.on_char(channel, &ch);
                if token_str(ch.token).is_some_and(|t| !t.trim().is_empty()) {
                    self.last_char_s = Some(ch.time_s);
                }
                // characters from before the recording are not in the file: leave them out
                if let Some(start) = self.rec_start_s.filter(|&t| ch.time_s >= t) {
                    self.rec_log.push(RecChar {
                        channel,
                        time_s: ch.time_s - start,
                        text: token_str(ch.token).unwrap_or("?").to_string(),
                    });
                }
                let freq_hz = self
                    .channels
                    .iter()
                    .find(|c| c.id == channel)
                    .map_or(0.0, |c| c.freq_hz);
                self.heard
                    .push(ch.time_s, freq_hz, token_str(ch.token).unwrap_or("?"));
                // the operator's own transmission (PTT, T40.9): the text stays in the transcript, nothing else reads it
                if !self.tx.covers(ch.time_s) {
                    self.alert.on_char(channel, &ch, freq_hz);
                    self.exch.push(channel, &ch);
                    self.dx.push(channel, &ch);
                    self.notes.push(channel, &ch);
                    if self.radar_on {
                        self.radar.on_char(channel, &ch);
                    }
                }
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
                    c.chars.push(ch);
                }
            }
            EngineEvent::RecordingStarted { stream_time_s } => {
                self.rec_start_s = Some(stream_time_s);
                self.rec_log.clear();
                self.rec_finished = false;
                self.recording_s = Some(0.0);
            }
            EngineEvent::RecordingStopped => {
                self.rec_start_s = None;
                self.recording_s = None;
                self.rec_finished = true;
            }
            EngineEvent::ChannelClosed { channel, time_s } => {
                self.learn.on_closed(channel);
                if let Some(c) = self
                    .channels
                    .iter_mut()
                    .rev()
                    .find(|c| c.id == channel && !c.closed)
                {
                    c.closed = true;
                    c.closed_at_s = Some(time_s);
                }
                let freq_hz = self
                    .channels
                    .iter()
                    .rev()
                    .find(|c| c.id == channel)
                    .map_or(0.0, |c| c.freq_hz);
                self.alert.on_closed(channel, freq_hz);
                if self.radar_on {
                    self.radar.on_closed(channel, time_s);
                }
                self.exch.end_channel(channel);
                self.dx.end_channel(channel);
                self.notes.end_channel(channel);
            }
            EngineEvent::Status {
                stream_time_s,
                channels,
                recording_s,
                input_peak_dbfs,
            } => {
                self.stream_time_s = stream_time_s;
                self.input_peak_dbfs = input_peak_dbfs;
                self.stations.on_status(
                    channels
                        .iter()
                        .map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db)),
                );
                self.trace.on_status(
                    stream_time_s,
                    channels.iter().map(|c| (c.channel, c.wpm, c.snr_db)),
                );
                if self.radar_on {
                    self.radar.on_status(
                        stream_time_s,
                        channels
                            .iter()
                            .map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db, c.key_silence_s)),
                    );
                }
                for c in &channels {
                    self.learn
                        .on_status(c.channel, c.key_silence_s, stream_time_s);
                    self.exch.set_key_silence(c.channel, c.key_silence_s);
                    self.dx.set_key_silence(c.channel, c.key_silence_s);
                    self.notes.set_key_silence(c.channel, c.key_silence_s);
                }
                self.exch.tick(stream_time_s);
                self.dx.tick(stream_time_s);
                self.notes.tick(stream_time_s);
                self.release_zone_signs(stream_time_s, false);
                if crate::waterfall::overloaded(input_peak_dbfs) {
                    self.overload_until_s = stream_time_s + crate::waterfall::OVERLOAD_SHOWN_S;
                }
                let known = &self.channels;
                self.alert.on_tick(stream_time_s, |id| {
                    known
                        .iter()
                        .rev()
                        .find(|c| c.id == id)
                        .map_or(0.0, |c| c.freq_hz)
                });
                if self.rec_start_s.is_some() {
                    self.recording_s = recording_s;
                }
                for info in channels {
                    if let Some(c) = self
                        .channels
                        .iter_mut()
                        .find(|c| c.id == info.channel && !c.closed)
                    {
                        c.freq_hz = info.freq_hz;
                        c.wpm = info.wpm.or_else(|| {
                            // nothing measured yet in this session: the speed last measured within 20 Hz
                            let now = self.stream_time_s;
                            self.last_wpm
                                .iter()
                                .filter(|(f, _, t)| {
                                    (f - info.freq_hz).abs() <= LAST_WPM_HZ
                                        && (0.0..=LAST_WPM_KEEP_S).contains(&(now - t))
                                })
                                .min_by(|a, b| {
                                    (a.0 - info.freq_hz)
                                        .abs()
                                        .total_cmp(&(b.0 - info.freq_hz).abs())
                                })
                                .map(|(_, w, _)| *w)
                        });
                        if let Some(w) = info.wpm {
                            let now = self.stream_time_s;
                            match self
                                .last_wpm
                                .iter_mut()
                                .find(|(f, _, _)| (f - info.freq_hz).abs() <= LAST_WPM_HZ)
                            {
                                Some(e) => *e = (info.freq_hz, w, now),
                                None => {
                                    if self.last_wpm.len() >= LAST_WPM_MAX {
                                        // the oldest measurement goes, the new one is kept
                                        if let Some(i) = self
                                            .last_wpm
                                            .iter()
                                            .enumerate()
                                            .min_by(|a, b| a.1 .2.total_cmp(&b.1 .2))
                                            .map(|(i, _)| i)
                                        {
                                            self.last_wpm.remove(i);
                                        }
                                    }
                                    self.last_wpm.push((info.freq_hz, w, now));
                                }
                            }
                        }
                        self.exch.set_channel_freq(info.channel, info.freq_hz);
                    }
                }
            }
            // a callsign read while the operator transmitted is the operator's own CQ: no chip, no card (T40.9)
            EngineEvent::CallCandidate(c) if self.tx.overlaps(c.t_first, c.t_last) => {}
            EngineEvent::CallCandidate(c) => {
                if self.radar_on {
                    self.radar.on_call(&c);
                }
                self.exch.set_call_for(&c.text, c.channel);
                // one chip per callsign: the same reading from an earlier session ("Set", a new file) is the same station (RU5-16)
                self.calls
                    .retain(|x| x.id != c.id && (x.text != c.text || c.text.contains('?')));
                self.calls.insert(0, c);
                let limit = if self.calls_limit == 0 {
                    MAX_CALLS
                } else {
                    self.calls_limit
                };
                self.calls.truncate(limit);
            }
            EngineEvent::Error(msg) => self.last_error = Some(msg),
            EngineEvent::Spectrum { power, .. } => {
                self.waterfall.push_row(&power);
                self.tracks.push_row(&power);
            }
            EngineEvent::Features { .. } => {}
            // "settled up to" (T48.3, T48.5): the characters of the channel later than `t` are drawn dimmed
            EngineEvent::Settled { channel, t, .. } => {
                if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                    c.settled_t = Some(c.settled_t.map_or(t, |old| old.max(t)));
                }
            }
            EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                raw,
                alternatives,
                raw_tokens,
                ctx_tokens,
                ..
            } => {
                if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                    c.revisions.push(AppliedRevision {
                        t_start,
                        t_end,
                        raw,
                        alternatives,
                        raw_tokens,
                        ctx_tokens,
                    });
                }
            }
            EngineEvent::ZoneWarnings {
                channel,
                t_start,
                t_end,
                warnings,
                ..
            } => {
                if self.channels.iter().any(|c| c.id == channel) {
                    for w in warnings {
                        self.zone_hold.hold(
                            channel,
                            t_start,
                            t_end,
                            &w.call,
                            (channel, t_end, zone_message(&w)),
                        );
                    }
                }
            }
        }
    }

    /// The transcript of a recording that has just ended, once.
    pub fn take_recording_log(&mut self) -> Option<Vec<RecChar>> {
        if self.rec_finished {
            self.rec_finished = false;
            Some(std::mem::take(&mut self.rec_log))
        } else {
            None
        }
    }

    /// Back to an empty window for a playback of an IQ file that starts again (T43.4b): no channels, no text, fresh cards, no
    /// dividers or marks, the times and numbers of the engine session from zero. The settings that live here (the number of candidates,
    /// the alarm matchers) stay; the alarms heard (the history, the marks) are forgotten, so that a recording played again does not
    /// count its alarms twice (decision of T43.4c).
    pub fn reset_playback(&mut self) {
        self.waterfall.clear_now();
        self.tracks.clear();
        self.alert.forget_heard();
        self.fresh_cards();
        self.channels.clear();
        self.dividers.clear();
        self.marks.clear();
        self.zone_hold.clear();
        self.learn.clear();
        self.quiz.clear();
        self.keybar.clear();
        self.repeats.clear();
        self.trace.clear();
        self.stations.clear();
        self.radar.reset();
        self.heard.clear();
        self.card_channel = None;
        self.last_error = None;
        self.stream_time_s = 0.0;
        self.overload_until_s = 0.0;
        self.last_char_s = None;
        self.time_base_s = 0.0;
        self.channel_base = 0;
        self.call_base = 0;
        self.tx.reset(0.0);
    }

    /// True when there is no decoded text and no chip: a clear would take nothing away.
    pub fn text_is_empty(&self) -> bool {
        self.calls.is_empty() && self.channels.iter().all(|c| c.chars.is_empty())
    }

    /// The receive frequency moved: the automaton's cards are empty and the Radar forgets its rows (as the page's retune, M50).
    pub fn retune(&mut self) {
        self.exch.retune();
        self.radar.reset();
    }

    /// Clears all decoded text and forgets closed channels (open channels keep running).
    pub fn clear_text(&mut self) {
        self.waterfall.clear_now(); // no edge flash stays lit after a clear (CR38-6)
        self.fresh_cards();
        self.dividers.clear();
        self.channels.retain(|c| !c.closed);
        self.zone_hold.clear();
        self.learn.clear();
        self.quiz.clear();
        self.keybar.clear();
        self.repeats.clear();
        self.trace.clear();
        for c in &mut self.channels {
            c.chars.clear();
            c.revisions.clear();
            c.zone_marks.clear();
        }
    }

    /// Draws the zone signs the card is sure about (RU5-3); `all` at the end of a stream. The others are the card's quiet note only.
    pub fn release_zone_signs(&mut self, now_s: f64, all: bool) {
        for (channel, t_end, msg) in self.zone_hold.release(now_s, all, &self.exch) {
            if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                c.zone_marks.push((t_end, msg));
            }
        }
    }

    /// Every card starts fresh: the chips, the exchange (a fresh [`QsoModel`](cw_lang::qso::QsoModel): the operator stays the operator,
    /// L7-5), the DX rhythm and the notes. Clear and a file opened over a capture do this; the text is not touched.
    fn fresh_cards(&mut self) {
        self.last_wpm.clear();
        self.calls.clear();
        self.radar.reset();
        self.exch = self.exch.fresh();
        self.dx = cw_lang::dxwatch::DxWatch::new(None);
        self.notes.new_qso();
    }

    /// A copy of what [`AppState::clear_text`] is about to take away.
    pub fn snapshot_text(&self) -> TextSnapshot {
        TextSnapshot {
            calls: self.calls.clone(),
            exch: self.exch.clone(),
            dx: self.dx.clone(),
            notes: self.notes.clone(),
            dividers: self.dividers.clone(),
            channels: self.channels.clone(),
        }
    }

    /// Takes back a [`AppState::clear_text`]: the text comes back before what was decoded since, the
    /// chips that arrived since stay on top, the exchange, the DX rhythm and the notes are the ones
    /// from before.
    pub fn restore_text(&mut self, snap: TextSnapshot) {
        let mut calls = std::mem::take(&mut self.calls);
        let old: Vec<CallCandidate> = snap
            .calls
            .into_iter()
            .filter(|c| {
                // one chip per callsign, as the page keeps it (T59.5): the newer chip has the whole count of the tracker
                !calls
                    .iter()
                    .any(|n| n.id == c.id || (n.text == c.text && !c.text.contains('?')))
            })
            .collect();
        calls.extend(old);
        self.calls = calls;
        self.exch = snap.exch;
        self.dx = snap.dx;
        self.notes = snap.notes;
        let mut dividers = snap.dividers;
        dividers.append(&mut self.dividers);
        self.dividers = dividers;
        let mut now = std::mem::take(&mut self.channels);
        let mut merged: Vec<ChannelView> = Vec::new();
        for mut old in snap.channels {
            if let Some(i) = now.iter().position(|c| c.id == old.id) {
                let mut cur = now.remove(i);
                old.chars.append(&mut cur.chars);
                old.revisions.append(&mut cur.revisions);
                old.zone_marks.append(&mut cur.zone_marks);
                old.freq_hz = cur.freq_hz;
                old.wpm = cur.wpm;
                old.closed = cur.closed;
                old.closed_at_s = cur.closed_at_s;
            }
            merged.push(old);
        }
        merged.append(&mut now);
        self.channels = merged;
    }

    /// Drops channels closed more than `keep_s` ago (stream time) and trims each
    /// text to its last `max_chars` characters.
    pub fn prune(&mut self, keep_s: f64, max_chars: usize) {
        let now = self.stream_time_s;
        self.tx.prune_before(now - keep_s);
        self.channels
            .retain(|c| !c.closed || c.closed_at_s.is_none_or(|t| now - t <= keep_s));
        for c in &mut self.channels {
            if c.chars.len() > max_chars {
                let cut = c.chars.len() - max_chars;
                c.chars.drain(..cut);
            }
            // a revision of text that has been trimmed away must not reappear
            match c.chars.first().map(|x| x.time_s) {
                Some(first) => c.revisions.retain(|r| r.t_end >= first),
                None => c.revisions.clear(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_engine::ChannelInfo;

    fn ch(token: u8, t: f64) -> DecodedChar {
        DecodedChar::new(token, t, 1.0)
    }

    fn opened(id: u32) -> EngineEvent {
        EngineEvent::ChannelOpened {
            channel: id,
            freq_hz: 600.0,
            time_s: 0.0,
        }
    }

    fn call(id: u32, text: &str, seen: u32) -> EngineEvent {
        EngineEvent::CallCandidate(CallCandidate {
            id,
            text: text.into(),
            min_conf: 0.9,
            mean_conf: 0.95,
            seen,
            agree: seen,
            pos_conf: Vec::new(),
            t_first: 1.0,
            t_last: 2.0,
            status: cw_engine::CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        })
    }

    #[test]
    fn the_last_speed_of_a_signal_survives_a_restart_of_the_session() {
        // RU5-16: after "Set" the new session has measured nothing yet; the speed last measured within 20 Hz stands
        let status = |id: u32, hz: f64, wpm: Option<f32>| EngineEvent::Status {
            stream_time_s: 1.0,
            channels: vec![cw_engine::ChannelInfo {
                channel: id,
                freq_hz: hz,
                wpm,
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(status(0, 600.0, Some(24.0)));
        assert_eq!(s.channels[0].wpm, Some(24.0));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 2.0,
        });
        s.apply(opened(1));
        s.apply(status(1, 604.0, None));
        assert_eq!(s.channels[1].wpm, Some(24.0), "the same signal, 4 Hz off");
        s.apply(EngineEvent::ChannelOpened {
            channel: 2,
            freq_hz: 900.0,
            time_s: 3.0,
        });
        s.apply(status(2, 900.0, None));
        assert_eq!(
            s.channels[2].wpm, None,
            "another frequency: nothing measured"
        );
    }

    #[test]
    fn the_last_speed_is_short_lived_forgotten_by_clear_and_the_oldest_goes_at_the_limit() {
        // RC6-12: a speed measured long ago is not the speed of a signal that opens there now; Clear forgets it; the 33rd frequency is kept
        let status = |t: f64, id: u32, hz: f64, wpm: Option<f32>| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![cw_engine::ChannelInfo {
                channel: id,
                freq_hz: hz,
                wpm,
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(status(1.0, 0, 600.0, Some(24.0)));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 2.0,
        });
        // a restart a few seconds later: kept; minutes later: a different station
        s.apply(opened(1));
        s.apply(status(5.0, 1, 604.0, None));
        assert_eq!(s.channels[1].wpm, Some(24.0));
        s.apply(opened(2));
        s.apply(status(300.0, 2, 604.0, None));
        assert_eq!(s.channels[2].wpm, None, "measured minutes ago: not shown");
        // Clear forgets what was measured
        s.apply(status(310.0, 2, 604.0, Some(18.0)));
        s.clear_text();
        s.apply(opened(3));
        s.apply(status(311.0, 3, 604.0, None));
        let c = s.channels.iter().find(|c| c.id == 3).unwrap();
        assert_eq!(c.wpm, None, "after Clear nothing is remembered");
        // the limit: the oldest frequency goes, the newest is stored
        let mut s = AppState::default();
        for i in 0..(LAST_WPM_MAX + 3) {
            s.apply(opened(i as u32));
            s.apply(status(
                1.0 + i as f64 * 0.01,
                i as u32,
                300.0 + 50.0 * i as f64,
                Some(20.0 + i as f32),
            ));
        }
        assert_eq!(s.last_wpm.len(), LAST_WPM_MAX);
        let newest = 300.0 + 50.0 * (LAST_WPM_MAX + 2) as f64;
        assert!(s
            .last_wpm
            .iter()
            .any(|(f, _, _)| (*f - newest).abs() < 1e-9));
        assert!(!s.last_wpm.iter().any(|(f, _, _)| (*f - 300.0).abs() < 1e-9));
    }

    #[test]
    fn one_chip_per_callsign_across_sessions() {
        // RU5-16: the same callsign from a later session (another id) replaces the older chip; a reading with `?` does not
        let mut s = AppState::default();
        s.apply(call(0, "ZL7DX", 5));
        s.apply(call(7, "OK1ABC", 1));
        s.apply(call(20, "ZL7DX", 2));
        let texts: Vec<String> = s
            .calls
            .iter()
            .map(|c| format!("{}x{}", c.text, c.seen))
            .collect();
        assert_eq!(texts, ["ZL7DXx2", "OK1ABCx1"]);
        s.apply(call(21, "ZL?DX", 1));
        s.apply(call(22, "ZL?DX", 1));
        assert_eq!(
            s.calls.len(),
            4,
            "readings with a question mark are kept apart"
        );
    }

    #[test]
    fn call_candidates_are_kept_newest_first_replaced_by_id_and_limited() {
        let mut s = AppState::default();
        s.apply(call(0, "SP9ABC", 1));
        s.apply(call(1, "DL1XYZ", 1));
        let texts = |s: &AppState| -> Vec<String> {
            s.calls
                .iter()
                .map(|c| format!("{}x{}", c.text, c.seen))
                .collect()
        };
        assert_eq!(texts(&s), ["DL1XYZx1", "SP9ABCx1"]);
        // more evidence for the first: replaced, not duplicated, moved to the top
        s.apply(call(0, "SP9ABC", 2));
        assert_eq!(texts(&s), ["SP9ABCx2", "DL1XYZx1"]);
        for i in 2..30 {
            s.apply(call(i, &format!("OK{i}ABC"), 1));
        }
        assert_eq!(s.calls.len(), MAX_CALLS);
        assert_eq!(s.calls[0].id, 29);
        // the setting "number of callsigns": a smaller and a larger list
        s.calls_limit = 5;
        s.apply(call(40, "OK2ABC", 1));
        assert_eq!(s.calls.len(), 5);
        s.calls_limit = 20;
        for i in 50..80 {
            s.apply(call(i, &format!("OK3A{i}"), 1));
        }
        assert_eq!(s.calls.len(), 20);
        s.clear_text();
        assert!(s.calls.is_empty());
    }

    #[test]
    fn open_char_close() {
        let mut s = AppState::default();
        s.apply(opened(3));
        assert_eq!(s.channels.len(), 1);
        s.apply(EngineEvent::Char {
            channel: 3,
            ch: ch(5, 1.0),
        });
        assert_eq!(s.channels[0].chars.len(), 1);
        s.apply(EngineEvent::ChannelClosed {
            channel: 3,
            time_s: 2.0,
        });
        assert!(s.channels[0].closed);
        assert_eq!(s.channels[0].closed_at_s, Some(2.0));
    }

    #[test]
    fn char_for_unknown_channel_is_ignored() {
        let mut s = AppState::default();
        s.apply(opened(1));
        s.apply(EngineEvent::Char {
            channel: 9,
            ch: ch(5, 1.0),
        });
        assert!(s.channels[0].chars.is_empty());
    }

    #[test]
    fn status_updates_speed_frequency_and_time() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::Status {
            stream_time_s: 12.5,
            channels: vec![ChannelInfo {
                channel: 0,
                freq_hz: 612.0,
                wpm: Some(22.0),
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        assert!((s.stream_time_s - 12.5).abs() < 1e-9);
        assert!((s.channels[0].freq_hz - 612.0).abs() < 1e-9);
        assert_eq!(s.channels[0].wpm, Some(22.0));
    }

    #[test]
    fn spectrum_rows_reach_the_waterfall() {
        let mut s = AppState::default();
        s.apply(EngineEvent::Spectrum {
            time_s: 0.1,
            power: vec![1e-6; 513],
        });
        assert_eq!(s.waterfall.version(), 1);
    }

    #[test]
    fn clear_text_keeps_open_channels_empty() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(opened(1));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(5, 1.0),
        });
        s.apply(EngineEvent::ChannelClosed {
            channel: 1,
            time_s: 1.0,
        });
        s.clear_text();
        assert_eq!(s.channels.len(), 1);
        assert!(s.channels[0].chars.is_empty());
    }

    #[test]
    fn a_clear_of_the_text_can_be_taken_back() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(opened(1));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(5, 1.0),
        });
        s.apply(EngineEvent::Char {
            channel: 1,
            ch: ch(6, 1.5),
        });
        s.apply(EngineEvent::ChannelClosed {
            channel: 1,
            time_s: 2.0,
        });
        let before = s.channels.clone();
        let snap = s.snapshot_text();
        s.clear_text();
        // the open channel goes on after the clear
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(7, 3.0),
        });
        s.restore_text(snap);
        assert_eq!(s.channels.len(), 2, "the closed channel is back");
        assert_eq!(s.channels[1].chars, before[1].chars);
        let times: Vec<f64> = s.channels[0].chars.iter().map(|c| c.time_s).collect();
        assert_eq!(times, [1.0, 3.0], "old text first, then what came since");
    }

    #[test]
    fn the_chips_that_came_after_a_clear_win_over_the_old_chip_of_the_same_callsign() {
        // T59.5: the tracker keeps counting across a Clear, so the newer chip has the whole count; "Undo" must not show both
        let mut s = AppState::default();
        s.apply(call(1, "G3XYZ", 2));
        s.apply(call(2, "DL1ABC", 1));
        let snap = s.snapshot_text();
        s.clear_text();
        s.apply(call(7, "G3XYZ", 3));
        s.restore_text(snap);
        let g: Vec<u32> = s
            .calls
            .iter()
            .filter(|c| c.text == "G3XYZ")
            .map(|c| c.seen)
            .collect();
        assert_eq!(g, vec![3]);
        assert!(s.calls.iter().any(|c| c.text == "DL1ABC"));
    }

    #[test]
    fn a_mark_of_the_second_session_covers_its_own_text_and_not_the_first_one() {
        // T59.1: the program offsets the times of a later session, so a mark (a stream time) belongs to one session only; the page
        // orders its marks by (session, time) to give the same result
        let status = |t: f64| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        for (i, t) in [10.0, 10.2].into_iter().enumerate() {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(5 + i as u8, t),
            });
        }
        s.apply(status(12.0));
        s.begin_session();
        s.apply(opened(0));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(5, 28.0),
        });
        s.apply(status(30.0));
        let mark_t = s.stream_time_s;
        let paras = crate::transcript::paragraphs(&s.channels, None);
        let covered: Vec<bool> = paras
            .iter()
            .map(|p| crate::session::mark_covers(mark_t, p.t_start_s, p.t_end_s))
            .collect();
        assert_eq!(paras.len(), 2, "one paragraph per session");
        assert!(
            paras[0].t_end_s < paras[1].t_start_s,
            "the second session comes after the first"
        );
        assert_eq!(covered, vec![false, true]);
    }

    #[test]
    fn recording_collects_a_transcript_relative_to_its_start() {
        let mut s = AppState::default();
        s.apply(opened(0));
        // before the recording: not logged
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(5, 3.0),
        });
        s.apply(EngineEvent::RecordingStarted {
            stream_time_s: 10.0,
        });
        assert_eq!(s.recording_s, Some(0.0));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(5, 12.5),
        });
        s.apply(EngineEvent::Status {
            stream_time_s: 13.0,
            channels: vec![],
            recording_s: Some(3.0),
            input_peak_dbfs: -120.0,
        });
        assert_eq!(s.recording_s, Some(3.0));
        assert!(s.take_recording_log().is_none());
        s.apply(EngineEvent::RecordingStopped);
        assert_eq!(s.recording_s, None);
        let log = s.take_recording_log().unwrap();
        assert_eq!(log.len(), 1);
        assert!((log[0].time_s - 2.5).abs() < 1e-9);
        assert!(
            s.take_recording_log().is_none(),
            "the transcript is handed out once"
        );
    }

    fn revision(t0: f64, t1: f64) -> EngineEvent {
        EngineEvent::Revision {
            channel: 0,
            t_start: t0,
            t_end: t1,
            raw: "AB".into(),
            ctx: "A8".into(),
            alternatives: vec!["A6".into()],
            raw_tokens: vec![2, 3],
            ctx_tokens: vec![2, 9],
        }
    }

    #[test]
    fn a_revision_is_stored_next_to_the_raw_characters() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(2, 1.0),
        });
        s.apply(revision(1.0, 1.5));
        assert_eq!(s.channels[0].chars.len(), 1, "the raw text stays");
        assert_eq!(s.channels[0].revisions.len(), 1);
        assert_eq!(s.channels[0].revisions[0].ctx_tokens, vec![2, 9]);
        // a revision for an unknown channel is ignored
        let mut other = AppState::default();
        other.apply(revision(1.0, 1.5));
        assert!(other.channels.is_empty());
        // clearing the text clears its revisions too
        s.clear_text();
        assert!(s.channels[0].revisions.is_empty());
    }

    #[test]
    fn trimmed_text_takes_its_revisions_with_it() {
        let mut s = AppState::default();
        s.apply(opened(0));
        for i in 0..10 {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(2, f64::from(i)),
            });
        }
        s.apply(revision(1.0, 2.0)); // old: its characters are trimmed away
        s.apply(revision(8.0, 9.0)); // recent: stays
        s.prune(1000.0, 4); // keeps the characters at 6..=9 s
        let times: Vec<f64> = s.channels[0].revisions.iter().map(|r| r.t_start).collect();
        assert_eq!(times, vec![8.0]);
    }

    #[test]
    fn error_is_stored() {
        let mut s = AppState::default();
        s.apply(EngineEvent::Error("no model".into()));
        assert_eq!(s.last_error.as_deref(), Some("no model"));
    }

    #[test]
    fn the_callsign_of_the_operator_in_the_text_queues_an_alarm_with_the_channel_frequency() {
        let mut s = AppState::default();
        s.alert.configure("SP9XYZ", true, true, None);
        s.apply(opened(0));
        s.apply(EngineEvent::Status {
            stream_time_s: 1.0,
            channels: vec![cw_engine::ChannelInfo {
                channel: 0,
                freq_hz: 612.0,
                wpm: Some(25.0),
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        for (i, c) in "SP9XYZ".chars().enumerate() {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(
                    cw_core::token::encode(&c.to_string()).unwrap()[0],
                    2.0 + 0.1 * i as f64,
                ),
            });
        }
        let p = s.alert.take_pending();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].hit.kind, cw_lang::owncall::OwnCallKind::Exact);
        assert!((p[0].freq_hz - 612.0).abs() < 1e-9);
    }

    /// The characters of `text` one per 0.1 s from `t0` on channel 0.
    fn say(s: &mut AppState, text: &str, t0: f64) {
        for (i, c) in text.chars().enumerate() {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(
                    cw_core::token::encode(&c.to_string()).unwrap()[0],
                    t0 + 0.1 * i as f64,
                ),
            });
        }
    }

    fn candidate_at(id: u32, text: &str, t_first: f64, t_last: f64) -> EngineEvent {
        match call(id, text, 1) {
            EngineEvent::CallCandidate(mut c) => {
                c.t_first = t_first;
                c.t_last = t_last;
                EngineEvent::CallCandidate(c)
            }
            other => other,
        }
    }

    #[test]
    fn while_the_operator_transmits_the_text_stays_but_nothing_reads_it() {
        let mut s = AppState::default();
        s.alert.configure("SP9XYZ", true, true, None);
        s.apply(opened(0));
        // the PTT of the radio: on from 1.0 s to 4.0 s of stream time
        s.tx.report(cw_lang::txgate::TxSource::Radio, 1.0, true);
        say(&mut s, "SP9XYZ", 2.0);
        s.apply(call(1, "SP9XYZ", 1));
        s.apply(candidate_at(2, "SP9XYZ", 2.0, 2.5));
        s.tx.report(cw_lang::txgate::TxSource::Radio, 4.0, false);
        assert!(
            s.alert.take_pending().is_empty(),
            "no alarm for the own transmission"
        );
        assert!(s.calls.is_empty(), "no chip for the own CQ");
        assert_eq!(
            s.channels[0].chars.len(),
            6,
            "the text is kept for the transcript"
        );
        // after the transmission everything works as before
        say(&mut s, "SP9XYZ", 8.0);
        s.apply(candidate_at(3, "DL1ABC", 8.0, 8.5));
        assert_eq!(s.alert.take_pending().len(), 1);
        assert_eq!(s.calls.len(), 1);
        assert_eq!(s.calls[0].text, "DL1ABC");
    }

    #[test]
    fn without_a_source_of_the_transmit_state_nothing_changes() {
        let mut s = AppState::default();
        s.alert.configure("SP9XYZ", true, true, None);
        s.apply(opened(0));
        say(&mut s, "SP9XYZ", 2.0);
        s.apply(candidate_at(1, "SP9XYZ", 2.0, 2.5));
        assert_eq!(s.alert.take_pending().len(), 1);
        assert_eq!(s.calls.len(), 1);
        assert!(s.tx.is_empty());
    }

    #[test]
    fn a_reply_right_after_the_transmission_is_read_again() {
        let mut s = AppState::default();
        s.alert.configure("SP9XYZ", true, true, None);
        s.apply(opened(0));
        s.tx.report(cw_lang::txgate::TxSource::Radio, 0.0, true);
        s.tx.report(cw_lang::txgate::TxSource::Radio, 3.0, false);
        // the other station answers 1 s after the key is up: outside the hold
        say(&mut s, "SP9XYZ", 4.0);
        assert_eq!(s.alert.take_pending().len(), 1);
    }

    #[test]
    fn the_notes_keep_a_callsign_whole_on_a_slowly_keyed_channel() {
        // 12 WPM: 1.4 s between the stamps of characters, the last `C` 1.7 s after the `B`; the
        // status events (the ticks of the word feed) come every 0.5 s of stream time. A fixed
        // second of silence cut the word into `DL1AB` and `C` (T21.15).
        let mut s = AppState::default();
        s.apply(opened(0));
        let status = |t: f64| EngineEvent::Status {
            stream_time_s: t,
            channels: Vec::new(),
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let mut chars: Vec<(f64, char)> = "DE"
            .chars()
            .enumerate()
            .map(|(i, c)| (1.0 + 1.4 * i as f64, c))
            .collect();
        chars.push((4.5, ' '));
        for (i, c) in "DL1AB".chars().enumerate() {
            chars.push((6.0 + 1.4 * i as f64, c));
        }
        chars.push((6.0 + 1.4 * 4.0 + 1.7, 'C'));
        let mut next = 0;
        for k in 1..=60 {
            let tick = 0.5 * f64::from(k);
            while next < chars.len() && chars[next].0 <= tick {
                let (t, c) = chars[next];
                let tok = if c == ' ' {
                    cw_core::token::SPACE
                } else {
                    cw_core::token::encode(&c.to_string()).unwrap()[0]
                };
                s.apply(EngineEvent::Char {
                    channel: 0,
                    ch: ch(tok, t),
                });
                next += 1;
            }
            s.apply(status(tick));
        }
        let v = s.notes.view();
        assert_eq!(v.text(cw_lang::qsonotes::NoteField::TheirCall), "DL1ABC");
    }

    #[test]
    fn the_input_peak_and_the_overload_hold_come_from_status() {
        let mut s = AppState::default();
        let status = |t: f64, peak: f32| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: peak,
        };
        s.apply(status(1.0, -20.0));
        assert!((s.input_peak_dbfs + 20.0).abs() < 1e-6);
        assert!(s.stream_time_s >= s.overload_until_s, "no overload yet");
        s.apply(status(2.0, -0.5));
        assert!((s.overload_until_s - 4.0).abs() < 1e-9);
        // the warning stays after the peak fell, until its time is over
        s.apply(status(2.5, -30.0));
        assert!(s.stream_time_s < s.overload_until_s);
        s.apply(status(4.5, -30.0));
        assert!(s.stream_time_s >= s.overload_until_s);
    }

    #[test]
    fn the_silence_counts_from_the_last_character_or_the_start_of_the_session() {
        let status = |t: f64| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: -30.0,
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(status(7.0));
        assert!((s.quiet_for_s() - 7.0).abs() < 1e-9, "from the start");
        // a space is not a character heard
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(cw_core::token::SPACE, 7.0),
        });
        assert!((s.quiet_for_s() - 7.0).abs() < 1e-9);
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(cw_core::token::encode("E").unwrap()[0], 8.0),
        });
        s.apply(status(12.0));
        assert!((s.quiet_for_s() - 4.0).abs() < 1e-9, "from the last letter");
        // a later session starts counting at its own start, whatever the earlier one heard
        assert!(s.session_begun());
        let start = s.begin_session();
        assert!(
            !s.session_begun(),
            "the stream time of the earlier session is not a start of this one"
        );
        s.apply(status(3.0));
        assert!(s.session_begun());
        assert!(start > 8.0);
        assert!((s.quiet_for_s() - 3.0).abs() < 1e-9, "{}", s.quiet_for_s());
    }

    #[test]
    fn prune_drops_old_closed_channels_and_trims_text() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(opened(1));
        for i in 0..10 {
            s.apply(EngineEvent::Char {
                channel: 1,
                ch: ch(i + 1, f64::from(i)),
            });
        }
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 1.0,
        });
        s.stream_time_s = 100.0;
        s.prune(30.0, 4);
        assert_eq!(s.channels.len(), 1);
        assert_eq!(s.channels[0].id, 1);
        let tokens: Vec<u8> = s.channels[0].chars.iter().map(|c| c.token).collect();
        assert_eq!(tokens, vec![7, 8, 9, 10]);
    }

    #[test]
    fn prune_keeps_recently_closed_channels() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 90.0,
        });
        s.stream_time_s = 100.0;
        s.prune(30.0, 100);
        assert_eq!(s.channels.len(), 1);
    }

    #[test]
    fn reused_id_closes_the_latest_open_channel() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 1.0,
        });
        s.apply(opened(0));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 2.0,
        });
        assert_eq!(s.channels[0].closed_at_s, Some(1.0));
        assert_eq!(s.channels[1].closed_at_s, Some(2.0));
    }
    #[test]
    fn zone_warnings_become_marks_of_their_channel_when_the_card_is_sure() {
        // RU5-3: the sign in the text follows the card: a sender named after `DE` gets it (after the hold), one the card is not sure
        // about does not (the card's quiet note says it)
        let mut s = AppState::default();
        s.exch.set_own_call("SP9XYZ");
        s.apply(opened(3));
        let mut toks = cw_core::token::encode("SP9XYZ DE SP9ABC 5NN 14").unwrap();
        toks.push(cw_core::token::SPACE);
        for (i, t) in toks.into_iter().enumerate() {
            s.exch.push(
                3,
                &cw_core::decoder::DecodedChar::new(t, 1.0 + 0.1 * i as f64, 0.9),
            );
        }
        let warn = |call: &str| EngineEvent::ZoneWarnings {
            channel: 3,
            t_start: 1.0,
            t_end: 2.5,
            text: "TU 5NN 14".into(),
            warnings: vec![cw_engine::ZoneWarning {
                word: 2,
                call: call.into(),
                zone: 14,
                allowed: vec![15],
            }],
        };
        s.apply(warn("SP9ABC"));
        s.apply(warn("S52AB"));
        assert!(
            s.channels[0].zone_marks.is_empty(),
            "held until the card has its evidence"
        );
        s.exch.tick(8.0);
        s.release_zone_signs(8.0, false);
        let c = &s.channels[0];
        assert_eq!(c.zone_marks.len(), 1, "only the sender the card is sure of");
        assert!((c.zone_marks[0].0 - 2.5).abs() < 1e-9);
        assert_eq!(
            c.zone_marks[0].1,
            "strefa 14 nie pasuje do SP9ABC (strefy kraju: 15)"
        );
        // the end of a stream releases what waits (the last seconds of a file have no later status), the others stay dropped
        s.apply(warn("SP9ABC"));
        s.apply(warn("S52AB"));
        assert_eq!(s.channels[0].zone_marks.len(), 1);
        s.release_zone_signs(2.6, true);
        assert_eq!(
            s.channels[0].zone_marks.len(),
            2,
            "the sign of the last seconds is drawn at the end"
        );
        // an unknown channel is ignored; clearing the text clears the marks
        s.apply(EngineEvent::ZoneWarnings {
            channel: 9,
            t_start: 0.0,
            t_end: 0.0,
            text: String::new(),
            warnings: Vec::new(),
        });
        s.clear_text();
        assert!(s.channels[0].zone_marks.is_empty());
    }

    #[test]
    fn a_later_session_continues_after_the_text_of_the_earlier_one() {
        let mut st = AppState::default();
        st.apply(opened(0));
        st.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(1, 3.0),
        });
        st.apply(call(0, "SP9ABC", 1));
        st.apply(EngineEvent::Status {
            stream_time_s: 5.0,
            channels: vec![ChannelInfo {
                channel: 0,
                freq_hz: 600.0,
                wpm: Some(20.0),
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -20.0,
        });
        // a file starts over the capture: the engine counts from zero again, with the same channel and candidate numbers
        let at = st.begin_session();
        assert!(
            at > 5.0 - 1e-9,
            "the new session starts after the old text: {at}"
        );
        assert!(st.channels[0].closed, "the old channel is closed");
        st.apply(opened(0));
        st.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(2, 0.5),
        });
        st.apply(call(0, "DL1XYZ", 1));
        assert_eq!(st.channels.len(), 2, "text of both sessions stays");
        assert_eq!(
            st.channels[0].chars.len(),
            1,
            "the earlier text is untouched"
        );
        assert_eq!(
            st.channels[1].chars.len(),
            1,
            "the new text is in the new channel"
        );
        assert!(st.channels[1].chars[0].time_s > st.channels[0].chars[0].time_s);
        assert!((st.channels[1].chars[0].time_s - (at + 0.5)).abs() < 1e-9);
        assert_eq!(
            st.calls.len(),
            1,
            "the cards start fresh: only the file's candidate is there"
        );
        assert_eq!(st.calls[0].text, "DL1XYZ");
        // RC-10: the ids of the file's candidates start after the capture's, and its channel is the shifted one
        assert_eq!(st.calls[0].id, 1, "after the capture's candidate 0");
        assert_eq!(st.calls[0].channel, st.channels[1].id);
        assert!(st.stream_time_s >= at - 1e-9);
    }

    /// T48.5b: with the option in force a channel is dimmed whole until its first `Settled`; switching it off, or a session that
    /// ended, leaves nothing dimmed.
    #[test]
    fn a_channel_is_dimmed_whole_until_its_first_settled_while_the_option_is_in_force() {
        let mut st = AppState::default();
        st.set_rolling_active(true);
        st.apply(opened(0));
        assert_eq!(st.channels[0].settled_t, Some(f64::NEG_INFINITY));
        st.apply(EngineEvent::Settled {
            channel: 0,
            t: 3.0,
            late: 0,
        });
        assert_eq!(st.channels[0].settled_t, Some(3.0));
        // a channel of the next session starts dimmed again
        st.apply(opened(1));
        assert_eq!(st.channels[1].settled_t, Some(f64::NEG_INFINITY));
        // off (no session any more, another area, the option switched off): nothing stays dimmed
        st.set_rolling_active(false);
        assert!(st.channels.iter().all(|c| c.settled_t.is_none()));
        st.apply(opened(2));
        assert_eq!(st.channels[2].settled_t, None);
        // switched on in the middle of a session: the text that is here keeps its look, what comes next is dimmed
        let mut st = AppState::default();
        st.apply(opened(0));
        st.apply(EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(2, 4.0, 0.9),
        });
        st.set_rolling_active(true);
        assert_eq!(st.channels[0].settled_t, Some(4.0));
        st.set_rolling_active(true); // again: nothing changes
        assert_eq!(st.channels[0].settled_t, Some(4.0));
        // a channel that is closed already has no more events to settle it: it stays as it is
        let mut st = AppState::default();
        st.apply(opened(0));
        st.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 5.0,
        });
        st.set_rolling_active(true);
        assert_eq!(st.channels[0].settled_t, None);
    }

    #[test]
    fn a_settled_event_is_shifted_and_sets_the_settled_time_of_its_channel() {
        let mut st = AppState::default();
        st.apply(opened(0));
        st.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(1, 3.0),
        });
        let at = st.begin_session();
        match st.shifted(EngineEvent::Settled {
            channel: 0,
            t: 2.0,
            late: 1,
        }) {
            EngineEvent::Settled { channel, t, late } => {
                assert_eq!((channel, late), (1, 1));
                assert!((t - (at + 2.0)).abs() < 1e-9);
            }
            e => panic!("{e:?}"),
        }
        // the channel of the earlier session is untouched; the one of this session gets the time
        st.apply(opened(0));
        assert_eq!(st.channels.len(), 2);
        assert_eq!(st.channels[0].settled_t, None);
        st.apply(EngineEvent::Settled {
            channel: 0,
            t: 2.0,
            late: 0,
        });
        assert_eq!(st.channels[0].settled_t, None);
        let want = at + 2.0;
        assert!((st.channels[1].settled_t.unwrap() - want).abs() < 1e-9);
        // never backwards
        st.apply(EngineEvent::Settled {
            channel: 0,
            t: 1.0,
            late: 0,
        });
        assert!((st.channels[1].settled_t.unwrap() - want).abs() < 1e-9);
        // a later session: the text of this one is final, nothing of it stays dimmed
        st.begin_session();
        assert!(st.channels.iter().all(|c| c.settled_t.is_none()));
        st.apply(opened(0));
        st.apply(EngineEvent::Settled {
            channel: 0,
            t: 1.0,
            late: 0,
        });
        assert!(st.channels.last().unwrap().settled_t.is_some());
        st.clear_settled();
        assert!(st.channels.iter().all(|c| c.settled_t.is_none()));
    }

    #[test]
    fn the_place_in_a_later_session_counts_from_its_own_start() {
        let mut st = AppState::default();
        assert!(!st.has_earlier_session());
        st.stream_time_s = 30.0;
        assert!((st.session_time_s() - 30.0).abs() < 1e-9);
        let at = st.begin_session();
        assert!(st.has_earlier_session());
        assert!(st.session_time_s().abs() < 1e-9, "{}", st.session_time_s());
        st.stream_time_s = at + 4.5;
        assert!((st.session_time_s() - 4.5).abs() < 1e-9);
    }

    #[test]
    fn clearing_the_text_keeps_the_own_callsign_of_the_tracker() {
        let mut s = AppState::default();
        s.exch.set_own_call("DL1ABC");
        s.clear_text();
        assert_eq!(s.exch.own_call(), Some("DL1ABC"));
    }

    /// T57.5 (the program edition): the Radar row names the leading station of the CQ (the same rule as the card), not the caller heard
    /// last, and its tail has the words apart and the current transmission only.
    #[test]
    fn the_radar_row_names_the_leading_station_and_its_tail_has_spaces() {
        let mut s = AppState {
            radar_on: true,
            ..AppState::default()
        };
        s.apply(opened(0));
        let mut t = 1.0;
        let say = |s: &mut AppState, text: &str, t: &mut f64| {
            for word in text.split(' ') {
                for tok in cw_core::token::encode(word).unwrap() {
                    s.apply(EngineEvent::Char {
                        channel: 0,
                        ch: ch(tok, *t),
                    });
                    *t += 0.2;
                }
                s.apply(EngineEvent::Char {
                    channel: 0,
                    ch: ch(cw_core::token::SPACE, *t),
                });
                *t += 0.2;
            }
        };
        say(&mut s, "CQ TEST DL1ABC TEST", &mut t);
        s.apply(call(1, "DL1ABC", 2));
        t += 6.0;
        say(&mut s, "OK1ABC 5NN 14", &mut t);
        // the tracker's newest candidate is the caller: the old row named it
        s.apply(call(2, "OK1ABC", 3));
        let rows = s.radar.rows(t, true);
        assert_eq!(
            rows[0].call.as_ref().map(|c| c.text.as_str()),
            Some("DL1ABC")
        );
        assert_eq!(rows[0].tail, "OK1ABC 5NN 14");
    }

    /// A retune forgets the rows of the Radar, as the page does (M50 review): the stations of the old slice are not on the new one.
    #[test]
    fn a_retune_forgets_the_radar_rows() {
        let mut s = AppState::default();
        s.radar.on_opened(3, 640.0, 10.0);
        assert_eq!(s.radar.rows(10.0, true).len(), 1);
        let epoch = s.radar.epoch();
        s.retune();
        assert!(s.radar.rows(10.0, true).is_empty());
        assert_ne!(s.radar.epoch(), epoch);
    }
}
