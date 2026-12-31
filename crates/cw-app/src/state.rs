//! GUI state driven by engine events. Pure logic, testable without a window.

use crate::alert::AlertCenter;
use crate::revision::{shows_a_letter, AppliedRevision};
use crate::waterfall::WfHistory;
use cw_core::decoder::DecodedChar;
use cw_core::token::{token_str, SPACE};
use cw_engine::waterfall::TUNE_BAND_HZ;
use cw_engine::{CallCandidate, EngineEvent};
use cw_lang::firstwords::{AreaFirst, FirstWords};
use cw_lang::revised::stretch;
use std::collections::VecDeque;

/// Callsign candidates the panel keeps (newest first).
pub const MAX_CALLS: usize = 12;

/// Revisions kept of a channel whose raw text is not on the screen: enough for the ten seconds in which a Clear can be taken back.
const MAX_UNPLACED: usize = 8;

/// The same of all channels together: those of 32 channels.
const MAX_UNPLACED_ALL: usize = 32 * MAX_UNPLACED;

/// One decoded channel as the GUI sees it.
#[derive(Clone, Debug)]
pub struct ChannelView {
    /// Channel id.
    pub id: u32,
    /// Current frequency (follows AFC through status events).
    pub freq_hz: f64,
    /// Speed estimate, if known.
    pub wpm: Option<f32>,
    /// The channel has had a speed of its own: when that is lost, no speed remembered from before stands in for it (T67.33f).
    pub measured: bool,
    /// How its decoder stamps the letters (the rows of slow keying, `cw_lang::over::RowTracker`); `None`: RTTY.
    pub stamp: Option<cw_lang::wf_letters::Stamp>,
    /// Decoded characters.
    pub chars: Vec<DecodedChar>,
    /// Revised transmissions (applied when the text is drawn; the raw `chars` stay).
    pub revisions: Vec<AppliedRevision>,
    /// Zone warnings (T10.4): (end of the transmission, message), drawn as a marker.
    pub zone_marks: Vec<(f64, String)>,
    /// Where the receiver was away, stream time: the row of the table has a `…` there (T44.41).
    pub gaps: Vec<f64>,
    /// The newest "settled up to" time of the channel (T48.5): its text up to this stream time will not change any more.
    /// `None` while "revise as it goes" is not in force (the text has its ordinary look); with it in force, `NEG_INFINITY` until the first
    /// `Settled` event of the channel (all its text may still change), then the time of the event.
    pub settled_t: Option<f64>,
    /// True once the engine closed the channel.
    pub closed: bool,
    /// Stream time at which the channel was closed.
    pub closed_at_s: Option<f64>,
    /// How far the tones moved since `freq_hz` was reported, Hz (the dial of the radio, a tuning from the window): its station is that far from there.
    /// A fast turn can close the channel before the engine reports its new tone.
    pub moved_hz: f64,
    /// The radio was tuned away from it after it was closed: it is not in the table any more, also when the radio is tuned back.
    pub tuned_out: bool,
    /// The last word of the channel is still being keyed (T34.31: the rule of
    /// `cw_lang::wordfeed::WordEnds`, the page's too): it is drawn without the colour of its kind.
    pub word_open: bool,
    /// The program ended the reading of the channel in the middle of its last word (`EngineEvent::WordCut`): the word is never a callsign.
    pub cut: bool,
    /// The channel began in the middle of its first word (`EngineEvent::WordCut` with `start`, T67.69): the time of the last letter of that word, which is
    /// never a callsign either.
    pub cut_start_s: Option<f64>,
    /// The times of the letters of the words that a hole in the sound cut (T44.43): these are never callsigns either.
    pub cuts: Vec<f64>,
}

/// The most letters of cut words kept of a channel.
const CUTS_KEPT: usize = 128;

impl ChannelView {
    /// The word that is sent now has no beginning (`start`) or no end; its letters are known up to `time_s`.
    fn cut_word(&mut self, time_s: f64, start: bool) {
        self.cut |= !start;
        let spaced = |c: &DecodedChar| c.token == cw_core::token::SPACE;
        // (the first letter of a word without its beginning is told before it comes)
        let open = self.chars.last().is_some_and(|c| !spaced(c));
        let from = match open {
            true => (self.chars.iter().rposition(spaced)).map_or(0, |i| i + 1),
            false => self.chars.len(),
        };
        if self.chars[..from].iter().all(spaced) && start {
            self.cut_start_s = Some(time_s);
            return;
        }
        // (a word with one such letter is plain; the decoder may have glued a whole word to it, which the second opinion parts from it)
        // (without an end: the classic decoder stamps a letter with its beginning, the event carries its end)
        let last_s = self.chars.last().filter(|_| open && !start);
        self.cuts.push(last_s.map_or(time_s, |c| c.time_s));
        if self.cuts.len() > CUTS_KEPT {
            self.cuts.remove(0);
        }
    }

    /// The last word is not finished: it is being keyed, or the program cut it.
    pub fn unfinished(&self) -> bool {
        self.cut || self.word_open && !self.closed
    }

    /// Whether the text with its revisions ends with a letter at `t`: a transmission that ended there has no space after it.
    fn ends_with_a_letter(&self, t: f64) -> bool {
        const EPS: f64 = 1e-9;
        let n = self.chars.partition_point(|c| c.time_s <= t + EPS);
        let Some(last) = self.chars[..n].last() else {
            return false;
        };
        let holds = |r: &&AppliedRevision| r.t_start <= last.time_s && last.time_s <= r.t_end;
        let token = match self.revisions.iter().rev().find(holds) {
            Some(r) => r.ctx_tokens.last().copied(),
            None => Some(last.token),
        };
        token.is_some_and(|k| k != SPACE)
    }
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
    dx_listen: cw_lang::dxlisten::DxListenTracker,
    notes: cw_lang::qsonotes::QsoNotes,
    dividers: Vec<Divider>,
    channels: Vec<ChannelView>,
    moved_hz: f64,
    radar: cw_lang::radar::RadarBoard,
    sap: cw_lang::sap::SapBoard,
    playback: u32,
}

/// A speed measured within this many Hz is the speed of the same signal after a restart of the session.
const LAST_WPM_HZ: f64 = 20.0;
/// How long (stream seconds) a measured speed stands for a signal that has not measured its own yet: the restart of a session lasts
/// a moment, a different station on the same frequency minutes later is not that station (RC6-12).
pub const LAST_WPM_KEEP_S: f64 = 20.0;
/// How many frequencies keep their last speed; the oldest is dropped for a new one.
pub const LAST_WPM_MAX: usize = 32;

/// Everything the panels draw.
#[derive(Default)]
pub struct AppState {
    /// Channels in order of opening.
    pub channels: Vec<ChannelView>,
    /// Spectrum history.
    pub waterfall: WfHistory,
    /// The sound of the waterfall and the finer picture of a zoomed view (FUNC8).
    pub zoomed: crate::wf_zoom::ZoomPicture,
    /// The stopped picture of the waterfall moved back in time (FUNC8.5); `None` while the live one is seen.
    pub past: Option<Box<crate::wf_back::Past>>,
    /// How long nothing is heard on the frequency of the radio (FUNC4.3), from the same rows.
    pub cq_here: cw_lang::cqplace::QuietHere,
    /// Where the confirmed tracks are, from the same spectrum rows: a click in the waterfall snaps to one (T39.67).
    pub tracks: cw_engine::waterfall::TrackFinder,
    /// When the dial of the radio was turned fast: a word of the text from that time has not the look of a callsign.
    pub turns: cw_lang::turns::TextTurns,
    /// How far the tones have moved since the start, Hz (the dial of the radio, a tuning from the window).
    moved_hz: f64,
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
    /// How far the second opinion has judged the text of each channel (T67.16): what of the first reading waits for it.
    judged: cw_lang::reread::Judged,
    /// The channel and the time of the characters that wait for the second opinion, for [`AppState::dx_unjudged`].
    dx_heard: VecDeque<(u32, f64)>,
    /// The final text of what was sent before the last Clear, for the undo.
    cleared: cw_lang::reread::Cleared,
    /// What the first reading had where only the second opinion read a value of the card.
    pub(crate) first: FirstWords,
    /// The channel whose card is shown while the cards are per channel (`None` = the one that spoke last).
    pub card_channel: Option<u32>,
    /// The rhythm of the DX station (T15.18); a view over the decoded words.
    pub dx: cw_lang::dxwatch::DxWatch,
    /// Where it really listens (FUNC3): its answers joined with the callers read next to it.
    pub dx_listen: cw_lang::dxlisten::DxListenTracker,
    /// The callers are read ([`AppState::set_dx_listen`]).
    dx_listen_on: bool,
    /// The notes of the ragchew QSO (T15.19); a view over the decoded words.
    pub notes: cw_lang::qsonotes::QsoNotes,
    /// Stream times of the operator's "decoded wrongly" marks (T15.20).
    pub marks: Vec<f64>,
    /// When the last word of each channel ends (T34.31; [`ChannelView::word_open`]).
    word_ends: cw_lang::wordfeed::WordEnds,
    /// Where the paragraphs of each channel begin (as the transcript draws them): a new paragraph ends the open word.
    word_paras: std::collections::BTreeMap<u32, cw_lang::over::RowTracker>,
    /// Lines marking work-area switches, in time order.
    pub dividers: Vec<Divider>,
    /// Last problem reported by the engine, shown in red.
    pub last_error: Option<String>,
    /// Why the decoder stopped (its model failed): no more text comes until a new session or a channel that writes.
    pub decoder_failed: Option<String>,
    /// Stream time of the latest status event.
    pub stream_time_s: f64,
    /// The newest moment of the sound that any event told, stream time: a status comes every 0.5 s only ([`AppState::sound_now_s`]).
    sound_s: f64,
    /// Input peak of the latest status event, dBFS (-120 before the first one).
    pub input_peak_dbfs: f32,
    /// The input counts as overloaded until this stream time (T15.11).
    pub overload_until_s: f64,
    /// Seconds recorded so far, while a recording runs.
    pub recording_s: Option<f64>,
    /// Stream time of the last decoded character that is not a space (the indicator of the reception state, T51.2).
    last_char_s: Option<f64>,
    /// Where the line of the last outage of the receiver stands ([`AppState::note_outage`]).
    outage_line_s: Option<f64>,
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
    /// That bar is collected: the window sets it in the Learn area, the only one that draws it.
    pub keybar_on: bool,
    /// The chain of overs of each channel and the repeats in it (T49.14).
    pub repeats: cw_lang::repeat::RepeatTracker,
    /// The speed and the strength of every channel in time, for the trace under the rows of the Learn area (T49.15).
    pub trace: cw_lang::trace::TraceBoard,
    /// The "Stations" card of the Learn area (T49.8): frequency, speed, strength and the light of every open channel, from the status events.
    pub stations: cw_lang::station_grade::StationBoard,
    /// The "Radar" card of the Contest area (M50): the stations of the received slice with the phase of their newest transmission. A reader
    /// of the events that decides nothing; fed only while [`AppState::radar_on`].
    pub radar: cw_lang::radar::RadarBoard,
    /// The check of the last tuning with the key and the tone the station should be on, Hz (FUNC2.8).
    pub tune_check: Option<(cw_lang::tunecheck::TuneCheck, f64)>,
    /// The channels that were open when the radio went somewhere else: what their decoders still give is of the station before, and only the
    /// transcript has it (FUNC2.12).
    left: std::collections::BTreeSet<u32>,
    /// The stream time of that: a character from before it is of the station before, too.
    left_s: Option<f64>,
    /// The work area is the Contest: the radar is fed (a board that is off keeps nothing).
    pub radar_on: bool,
    /// How many times a playback began anew ([`AppState::reset_playback`]).
    playback: u32,
    /// Smart S&P and the queue "Next Best Station" (M50, T50.3 and T50.4) over the rows of the radar: a reader that decides nothing about the
    /// decoding and sends nothing anywhere.
    pub sap: cw_lang::sap::SapBoard,
    /// The last revisions whose raw text is not on the screen (a Clear took it away), each with its channel: an Undo brings the text back, and
    /// they find it there.
    unplaced: Vec<(u32, AppliedRevision)>,
    /// The last characters of the main reading with their time and tone: what "Magic selection" shows as the original next to its re-reading
    /// (T50.7). Written to here and only read there.
    pub heard: cw_lang::magnify::HeardLog,
    /// The letters of the waterfall (FUNC6): the same reading as the text. They belong to the picture, so Clear leaves them.
    pub letters: cw_lang::wf_letters::LetterLog,
    /// How the running decoder stamps its letters; `None` for the RTTY receiver, whose characters are not drawn on the picture. Set by the
    /// app before the events of a frame; a channel keeps what was in force when it opened.
    pub letter_stamp: Option<cw_lang::wf_letters::Stamp>,
}

/// Whether the DX card shows something that only the first reading has (T67.30; `dx_unjudged` of `cw-web` is the twin): a station it answered, where it listens or
/// "free now" was read from one of the characters `heard`, which the second opinion has not judged yet.
fn dx_unjudged(v: &cw_lang::dxwatch::DxView, heard: &VecDeque<(u32, f64)>) -> bool {
    let cq = v.last_cq_or_qrz_t.filter(|_| v.free_since.is_some());
    let shown = (v.worked.iter().map(|w| w.t)).chain(v.listening.iter().map(|l| l.t));
    let waits = |t: f64| heard.iter().any(|(_, h)| (h - t).abs() < 1e-3);
    shown.chain(cq).any(waits)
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
        self.cq_here.reset();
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
            self.letters.on_closed(id);
            self.judged.close(id, end);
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
        self.exch.forget_tones();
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
        self.sound_s = self.time_base_s;
        self.time_base_s
    }

    /// The receiver came back at `t_s` after an outage: `line` parts the text of before from what comes. No text before it, no line; when nothing was
    /// read since the outage before, its line gives way to this one.
    pub(crate) fn note_outage(&mut self, t_s: f64, line: String) {
        let Some(last) = self.last_char_s else {
            return;
        };
        if let Some(before) = self.outage_line_s.replace(t_s) {
            if last < before {
                self.dividers
                    .retain(|d| d.t_s.to_bits() != before.to_bits());
            }
        }
        let at = self.dividers.partition_point(|d| d.t_s <= t_s);
        self.dividers.insert(at, Divider { t_s, text: line });
        for c in self.channels.iter_mut().filter(|c| !c.chars.is_empty()) {
            c.gaps.push(t_s);
        }
    }

    /// The stream time at which the running engine session began (0, or later for a file played over a capture).
    pub fn session_start_s(&self) -> f64 {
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
            | EngineEvent::FinalText { .. }
            | EngineEvent::WordCut { .. }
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
            | EngineEvent::WordCut {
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
                ctx_times,
                ..
            } => {
                *channel += ch;
                *t_start += t;
                *t_end += t;
                ctx_times.iter_mut().for_each(|x| *x += t);
            }
            EngineEvent::ZoneWarnings {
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
            EngineEvent::KeyDown { channel, t: down } => {
                *channel += ch;
                *down += t;
            }
            EngineEvent::Settled {
                channel,
                t: settled,
                ..
            } => {
                *channel += ch;
                *settled += t;
            }
            EngineEvent::FinalText {
                channel,
                t: judged,
                chars,
                calls,
            } => {
                *channel += ch;
                *judged += t;
                chars.iter_mut().for_each(|c| c.time_s += t);
                for c in calls {
                    c.id += call;
                    c.channel += ch;
                    c.t_first += t;
                    c.t_last += t;
                }
            }
            EngineEvent::Spectrum { time_s, .. } | EngineEvent::DialTurned { time_s, .. } => {
                *time_s += t
            }
            EngineEvent::PileupWord(w) => {
                w.word.t_start += t;
                w.word.t_end += t;
            }
            EngineEvent::RecordingStopped
            | EngineEvent::PileupReset
            | EngineEvent::Error(_)
            | EngineEvent::DecoderStopped(_) => {}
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
                self.left.remove(&channel);
                self.judged.open(channel);
                if self.exch.open_channel(channel, freq_hz) {
                    self.radar.next_station();
                }
                self.dx.set_tones(self.exch.tones());
                if self.radar_on {
                    self.radar.on_opened(channel, freq_hz, time_s);
                }
                self.learn.set_stamp(self.letter_stamp);
                if let Some(stamp) = self.letter_stamp {
                    self.letters.on_opened(channel, stamp);
                }
                self.channels.push(ChannelView {
                    zone_marks: Vec::new(),
                    gaps: Vec::new(),
                    id: channel,
                    freq_hz,
                    wpm: None,
                    measured: false,
                    stamp: self.letter_stamp,
                    chars: Vec::new(),
                    revisions: Vec::new(),
                    // with the option in force a new channel is dimmed until its first `Settled` (T48.5)
                    settled_t: self.rolling_active.then_some(f64::NEG_INFINITY),
                    closed: false,
                    closed_at_s: None,
                    moved_hz: 0.0,
                    tuned_out: false,
                    word_open: false,
                    cut: false,
                    cut_start_s: None,
                    cuts: Vec::new(),
                });
            }
            EngineEvent::KeyRun {
                channel,
                t_start,
                t_end,
            } => {
                if self.keybar_on {
                    self.keybar.on_run(channel, t_start, t_end);
                }
                // (the operator's own key says nothing of the DX station)
                if !self.tx.overlaps(t_start, t_end) {
                    self.dx.key_run(channel, t_start, t_end);
                }
            }
            EngineEvent::KeyDown { channel, t } => {
                if !self.tx.covers(t) {
                    self.dx.key_down(channel, t);
                }
                self.sound_s = self.sound_s.max(t);
            }
            EngineEvent::PileupReset => self.dx_listen.forget_readings(),
            EngineEvent::PileupWord(w) => {
                if self.dx_listen_on && !self.tx.covers(w.word.t_end) {
                    self.dx_listen.heard(&w.word, w.offset_hz);
                }
            }
            EngineEvent::Char { channel, ch } => {
                self.decoder_failed = None; // it writes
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
                let c = self.channels.iter_mut().find(|c| c.id == channel);
                let freq_hz = c.map_or(0.0, |c| {
                    // after a hole in the sound another word comes: the one that it cut is not the last any more
                    c.cut &= ch.token == cw_core::token::SPACE;
                    c.freq_hz
                });
                self.heard
                    .push(ch.time_s, freq_hz, token_str(ch.token).unwrap_or("?"));
                self.letters.on_char(channel, &ch, freq_hz);
                // the operator's own transmission (PTT, T40.9): the text stays in the transcript, nothing else reads it
                if !self.tx.covers(ch.time_s) && !self.is_left(channel, ch.time_s) {
                    let waits = self.judged.hear(channel, ch.time_s);
                    if waits {
                        self.first.push(channel, &ch);
                        self.dx_heard.push_back((channel, ch.time_s));
                        // [`AppState::dx_unjudged`] tidies up only while the DX card is on the screen
                        let from = ch.time_s - cw_lang::reread::KEEP_S;
                        while self.dx_heard.pop_front_if(|(_, t)| *t < from).is_some() {}
                    }
                    self.alert.on_char(channel, &ch, freq_hz);
                    self.exch.hear(channel, &ch, waits);
                    self.dx.hear(channel, &ch, waits);
                    if !waits {
                        self.notes.push(channel, &ch);
                    }
                    if let Some((check, tone)) = &mut self.tune_check {
                        check.on_char(channel, freq_hz - *tone, &ch);
                    }
                    if self.radar_on {
                        self.radar.hear(channel, &ch, waits);
                    }
                }
                // the end of the last word: a space, a new paragraph or a pause (T34.31, the page's rule)
                let views = &self.channels;
                let rows = self.word_paras.entry(channel).or_insert_with(|| {
                    let view = views.iter().rev().find(|c| c.id == channel);
                    cw_lang::over::RowTracker::new(view.and_then(|c| c.stamp))
                });
                if rows.on_char(&ch) {
                    self.word_ends.end_word(channel);
                }
                self.word_ends.push(channel, &ch);
                let open = self.word_ends.is_open(channel);
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
                    c.chars.push(ch);
                    c.word_open = open;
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
            // the program began or ended the reading in the middle of a word: the text keeps the letters, nobody else reads them as a word
            EngineEvent::WordCut {
                channel,
                time_s,
                start,
            } => {
                let (cut, waits) = (DecodedChar::word_cut(time_s), self.judged.awaits(channel));
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
                    c.cut_word(time_s, start);
                }
                self.letters.word_cut(channel, time_s, start);
                self.alert.on_char(channel, &cut, 0.0);
                self.exch.hear(channel, &cut, waits);
                self.dx.hear(channel, &cut, waits);
                if !waits {
                    self.notes.push(channel, &cut);
                }
                if self.radar_on {
                    self.radar.hear(channel, &cut, waits);
                }
            }
            EngineEvent::ChannelClosed { channel, time_s } => {
                self.learn.on_closed(channel);
                self.letters.on_closed(channel);
                if let Some(c) = self
                    .channels
                    .iter_mut()
                    .rev()
                    .find(|c| c.id == channel && !c.closed)
                {
                    c.closed = true;
                    c.closed_at_s = Some(time_s);
                    c.word_open = false;
                }
                self.word_ends.forget(channel);
                self.word_paras.remove(&channel);
                let freq_hz = self
                    .channels
                    .iter()
                    .rev()
                    .find(|c| c.id == channel)
                    .map_or(0.0, |c| c.freq_hz);
                self.alert.on_closed(channel, freq_hz);
                // also while another area is shown: a row must not stand there as heard when the operator comes back
                self.radar.on_closed(channel, time_s);
                self.exch.end_channel(channel);
                self.dx.end_channel(channel);
                self.notes.end_channel(channel);
                self.judged.close(channel, time_s);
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
                self.letters.on_status(
                    stream_time_s,
                    channels
                        .iter()
                        .map(|c| (c.channel, c.freq_hz, c.key_silence_s)),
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
                    self.word_ends.set_key_silence(c.channel, c.key_silence_s);
                }
                for id in self.word_ends.tick(stream_time_s) {
                    if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
                        c.word_open = false;
                    }
                }
                self.exch.tick(stream_time_s);
                self.dx.set_tones(self.exch.tones());
                self.dx.tick(stream_time_s);
                if self.dx_listen_on {
                    self.dx_listen
                        .follow(&self.dx.view(stream_time_s), stream_time_s);
                }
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
                        c.moved_hz = 0.0;
                        c.measured |= info.wpm.is_some();
                        c.wpm = info.wpm.or_else(|| {
                            // nothing measured yet in this session: the speed last measured within 20 Hz. A speed that was measured and lost
                            // is gone at once, as on the page: it can be that of the station before (T67.33f)
                            if c.measured {
                                return None;
                            }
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
            EngineEvent::DialTurned {
                delta_hz,
                tone_hz,
                time_s,
            } => {
                self.exch.note_turn(delta_hz, time_s);
                self.exch.turn_dial(delta_hz, tone_hz, TUNE_BAND_HZ);
                self.radar.turn_dial(delta_hz, time_s, TUNE_BAND_HZ);
                self.shift_picture(delta_hz);
                self.letters.note_turn(delta_hz, time_s);
                self.turns.note(delta_hz, time_s);
            }
            // a callsign read while the operator transmitted is the operator's own CQ: no chip, no card (T40.9)
            EngineEvent::CallCandidate(c)
                if self.tx.overlaps(c.t_first, c.t_last) || self.is_left(c.channel, c.t_first) => {}
            // the final text of what was sent then is out: it has said which callsigns there were
            EngineEvent::CallCandidate(c) if self.judged.covers(c.channel, c.t_last) => {}
            EngineEvent::CallCandidate(c) => {
                let waits = self.judged.awaits(c.channel);
                if self.radar_on {
                    self.radar.on_candidate(&c, waits);
                }
                self.exch.candidate(&c, waits);
                match waits {
                    true if crate::callpanel::display_worthy(&c.text) => {
                        self.judged.hear_call(c.channel, c.t_last)
                    }
                    true => {}
                    false => self.list_call(c),
                }
            }
            // what waits for the second opinion reads its text now (T67.16): the list of callsigns and the notes for the first time, the cards, the
            // DX card and the Radar in the place of the first reading; the alarm for a callsign that the first reading did not have
            EngineEvent::FinalText {
                channel,
                t,
                mut chars,
                mut calls,
            } => {
                // a transmission that is over ends its word on the screen too, not only for the list, the cards and the spots (T67.41)
                let over = chars.last().is_some_and(|c| c.token == SPACE);
                if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                    if over && c.ends_with_a_letter(t) {
                        c.revisions.push(AppliedRevision::word_end(t));
                    }
                }
                self.judged.final_text(channel, t, &mut chars, &mut calls);
                let of = self.channels.iter().rev().find(|c| c.id == channel);
                let freq_hz = of.map_or(0.0, |c| c.freq_hz);
                self.alert.final_text(channel, t, &chars, freq_hz);
                self.first.final_text(channel, t, &chars);
                self.exch.final_text(channel, t, &chars, &calls);
                self.dx.final_text(channel, t, &chars);
                // also while another area is shown: what its rows heard before waits for it
                self.radar.final_text(channel, t, &chars, &calls);
                self.cleared.take_out(channel, t, &mut chars, &mut calls);
                self.notes.final_text(channel, &chars);
                self.list_final(calls);
            }
            EngineEvent::Error(msg) => self.last_error = Some(msg),
            EngineEvent::DecoderStopped(msg) => self.decoder_failed = Some(msg),
            EngineEvent::Spectrum {
                time_s,
                power,
                sound,
            } => {
                self.sound_s = self.sound_s.max(time_s);
                self.waterfall.row_no = self.zoomed.hear(&sound);
                self.waterfall.push_row(&power, time_s);
                // the letters stand on the columns of the picture, so they take its speed (from this row on when it changed)
                self.letters.set_picture_speed(
                    time_s - crate::waterfall::HALF_ROW_S,
                    1.0 / self.waterfall.column_s(),
                );
                self.tracks.push_row(&power);
                self.letters.on_heard(
                    time_s + crate::waterfall::HALF_ROW_S,
                    &self.tracks.heard_hz(),
                );
                let sending = self.tx.transmitting();
                self.cq_here.push_audio(&power, sending);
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
                second,
                ..
            } => {
                self.letters
                    .on_revision(channel, t_start, t_end, &ctx_tokens, second);
                if second {
                    self.first.second(channel, t_start, t_end);
                }
                if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                    let mut rev = AppliedRevision {
                        t_start,
                        t_end,
                        raw,
                        alternatives,
                        raw_tokens,
                        ctx_tokens,
                        second,
                        own: Vec::new(),
                        was: Vec::new(),
                    };
                    if rev.place(&c.chars) {
                        c.revisions.push(rev);
                    } else {
                        let own = |x: &&(u32, AppliedRevision)| x.0 == channel;
                        let of_channel = self.unplaced.iter().filter(own).count() >= MAX_UNPLACED;
                        let oldest = |x: &(u32, AppliedRevision)| x.0 == channel || !of_channel;
                        if of_channel || self.unplaced.len() >= MAX_UNPLACED_ALL {
                            if let Some(i) = self.unplaced.iter().position(oldest) {
                                self.unplaced.remove(i);
                            }
                        }
                        self.unplaced.push((channel, rev));
                    }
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

    /// What the card showed in the places of the values of `areas` (the run station, the caller) that the second opinion put there (T67.16), for the
    /// marks of the exchange card: the card of the channel `card`, or the one card of all channels.
    pub fn first_marks(
        &mut self,
        areas: &cw_lang::qso::Areas,
        card: Option<u32>,
    ) -> [AreaFirst; 2] {
        let of = |id: u32| card.is_none_or(|c| self.exch.resolve(id) == c);
        let put = self.exch.put_on(card, areas);
        self.first.of_card(card, areas, put, of)
    }

    /// Whether the list of the callsigns may be about to get one: the first reading has it, and the second opinion has not judged it yet (T67.16).
    pub fn calls_wait(&self) -> bool {
        self.judged.calls_wait(&self.cleared, self.stream_time_s)
    }

    /// The stream time for what must not wait for the next status ("call now", T67.46d): that of the newest column of the waterfall, at most a status away.
    pub fn sound_now_s(&self) -> f64 {
        self.sound_s
            .clamp(self.stream_time_s, self.stream_time_s + 1.0)
    }

    /// Whether the DX card, which shows `view`, has something that the second opinion has not judged yet (T67.30).
    pub fn dx_unjudged(&mut self, view: &cw_lang::dxwatch::DxView) -> bool {
        let (now, judged) = (self.stream_time_s, &self.judged);
        let waits = |c: u32, t: f64| {
            t >= now - cw_lang::reread::KEEP_S && judged.awaits(c) && !judged.covers(c, t)
        };
        self.dx_heard.retain(|(c, t)| waits(*c, *t));
        dx_unjudged(view, &self.dx_heard)
    }

    /// Puts a callsign at the top of the list. One chip per callsign: the same reading from an earlier session ("Set", a new file) is the same station
    /// (RU5-16).
    fn list_call(&mut self, c: CallCandidate) {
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

    /// Puts the callsigns of a final text on the list, but for the pieces ([`cw_lang::calltracker::listed`]).
    fn list_final(&mut self, calls: impl IntoIterator<Item = CallCandidate>) {
        let whole = calls.into_iter().filter(cw_lang::calltracker::listed);
        whole.for_each(|c| self.list_call(c));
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
        self.playback = self.playback.wrapping_add(1);
        self.waterfall.clear_now();
        self.waterfall.forget_times();
        self.cq_here.reset();
        self.letters.clear();
        self.turns = Default::default();
        self.tracks.clear();
        self.alert.forget_heard();
        self.fresh_cards();
        self.exch.forget_tones();
        self.exch.forget_tone_calls();
        self.channels.clear();
        self.unplaced.clear();
        self.word_ends = cw_lang::wordfeed::WordEnds::new();
        self.word_paras.clear();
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
        self.decoder_failed = None;
        self.judged = Default::default();
        self.cleared = Default::default();
        self.first = Default::default();
        self.dx_heard.clear();
        self.stream_time_s = 0.0;
        self.sound_s = 0.0;
        self.overload_until_s = 0.0;
        self.last_char_s = None;
        self.outage_line_s = None;
        self.time_base_s = 0.0;
        self.channel_base = 0;
        self.call_base = 0;
        self.tx.reset(0.0);
    }

    /// True when there is no decoded text and no chip: a clear would take nothing away.
    pub fn text_is_empty(&self) -> bool {
        self.calls.is_empty() && self.channels.iter().all(|c| c.chars.is_empty())
    }

    /// True when a copy of the text would be empty: nothing is marked and no letter is shown, also when a revision took the letters away (as the
    /// page's `hasText`; T67.7: the copy must not empty the clipboard).
    pub fn copy_is_empty(&self, revised: bool) -> bool {
        let shown = |c: &ChannelView| shows_a_letter(&c.chars, &c.revisions, revised);
        self.marks.is_empty() && !self.channels.iter().any(shown)
    }

    /// The receive frequency moved: the automaton's cards are empty and the Radar forgets its rows (as the page's retune, M50).
    pub fn retune(&mut self) {
        self.exch.retune();
        self.radar.reset();
    }

    /// The radio was tuned from the window and every tone moved by `delta_hz` (`Command::ShiftTracks`): the callsigns and the rows of the Radar move
    /// with it.
    pub fn shift_freqs(&mut self, delta_hz: f64) {
        self.exch.shift_freqs(delta_hz, TUNE_BAND_HZ);
        self.radar.shift_freqs(delta_hz, TUNE_BAND_HZ);
        self.shift_picture(delta_hz);
    }

    /// The tones moved by `delta_hz`: the tracks of the waterfall, the stations of its letters and the channels move with them.
    fn shift_picture(&mut self, delta_hz: f64) {
        self.tracks.shift(delta_hz);
        self.letters.shift_tones(delta_hz);
        self.moved_hz += delta_hz;
        for c in &mut self.channels {
            let before = c.freq_hz + c.moved_hz;
            c.moved_hz += delta_hz;
            let out = |hz: f64| !TUNE_BAND_HZ.contains(&hz);
            // (it may have been closed there)
            c.tuned_out |= c.closed && (out(before) || out(before + delta_hz));
        }
    }

    /// The radio went somewhere else and every channel is about to be closed: [`AppState::retune`], what the decoders still hold of the
    /// station before does not get to the cards any more, and no callsign from before it names a tone (T39.36).
    pub fn leave(&mut self) {
        self.left = self
            .channels
            .iter()
            .filter(|c| !c.closed)
            .map(|c| c.id)
            .collect();
        self.left_s = Some(self.stream_time_s);
        self.retune();
        self.exch.leave_place();
        self.exch.leave_card();
        self.tracks.leave();
    }

    /// Whether a character of `channel` at stream time `t` is from before the last [`AppState::leave`].
    fn is_left(&self, channel: u32, t: f64) -> bool {
        self.left.contains(&channel)
            || self
                .left_s
                .is_some_and(|l| t < l && l <= self.stream_time_s)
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
            c.gaps.clear();
        }
        self.unplaced.clear();
    }

    /// Draws the zone signs the card is sure about (RU5-3); `all` at the end of a stream. The others are the card's quiet note only.
    pub fn release_zone_signs(&mut self, now_s: f64, all: bool) {
        for (channel, t_end, msg) in self.zone_hold.release(now_s, all, &self.exch) {
            if let Some(c) = self.channels.iter_mut().rev().find(|c| c.id == channel) {
                c.zone_marks.push((t_end, msg));
            }
        }
    }

    /// Tells the state whether the callers of the DX station are read (FUNC3.3). Switched off, what is known of them is forgotten.
    pub fn set_dx_listen(&mut self, on: bool) {
        if self.dx_listen_on && !on {
            self.dx_listen.clear();
        }
        self.dx_listen_on = on;
    }

    /// Every card starts fresh: the chips, the exchange (a fresh [`QsoModel`](cw_lang::qso::QsoModel): the operator stays the operator,
    /// L7-5), the DX rhythm and the notes. Clear and a file opened over a capture do this; the text is not touched.
    fn fresh_cards(&mut self) {
        self.last_wpm.clear();
        self.calls.clear();
        self.cleared.clear(self.last_char_s, &self.judged);
        self.radar.reset();
        self.exch = self.exch.fresh();
        self.dx = cw_lang::dxwatch::DxWatch::new(None);
        self.dx_listen.clear();
        self.notes.new_qso();
    }

    /// A copy of what [`AppState::clear_text`] is about to take away.
    pub fn snapshot_text(&self) -> TextSnapshot {
        TextSnapshot {
            calls: self.calls.clone(),
            exch: self.exch.clone(),
            dx: self.dx.clone(),
            dx_listen: self.dx_listen.clone(),
            notes: self.notes.clone(),
            dividers: self.dividers.clone(),
            moved_hz: self.moved_hz,
            channels: self.channels.clone(),
            radar: self.radar.clone(),
            sap: self.sap.clone(),
            playback: self.playback,
        }
    }

    /// Whether what was cleared can come back: a playback that began anew since then gives the same text again.
    pub fn can_restore(&self, snap: &TextSnapshot) -> bool {
        snap.playback == self.playback
    }

    /// Takes back a [`AppState::clear_text`]: the text comes back before what was decoded since, the
    /// chips that arrived since stay on top, the exchange, the DX rhythm and the notes are the ones
    /// from before.
    pub fn restore_text(&mut self, snap: TextSnapshot) {
        // what the second opinion has said since of the text from before belongs to what comes back
        let late = self.cleared.undo();
        let mut calls = std::mem::replace(&mut self.calls, snap.calls);
        self.list_final(late.iter().flat_map(|x| x.calls.iter().cloned()));
        let old: Vec<CallCandidate> = std::mem::take(&mut self.calls)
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
        // the cards from before heard nothing of the channels that closed since the clear
        let closed_since: Vec<u32> = snap
            .channels
            .iter()
            .filter(|c| !c.closed && !self.channels.iter().any(|n| n.id == c.id && !n.closed))
            .map(|c| c.id)
            .collect();
        self.exch.take_back(snap.exch);
        self.dx = snap.dx;
        if self.dx_listen_on {
            self.dx_listen = snap.dx_listen;
        }
        self.notes = snap.notes;
        // the rows of the Radar and the queue drawn from them ("Next stations"), when they are of the same tone still
        if self.radar.take_back(snap.radar, &late, TUNE_BAND_HZ) {
            self.sap.take_back(snap.sap);
            for id in &closed_since {
                self.radar.on_closed(*id, self.stream_time_s);
            }
        }
        for x in late {
            self.exch.final_text(x.channel, x.t, &x.chars, &x.calls);
            self.dx.final_text(x.channel, x.t, &x.chars);
            self.notes.final_text(x.channel, &x.chars);
        }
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
                old.gaps.append(&mut cur.gaps);
                old.freq_hz = cur.freq_hz;
                old.wpm = cur.wpm;
                old.measured |= cur.measured;
                old.closed = cur.closed;
                old.closed_at_s = cur.closed_at_s;
                old.moved_hz = cur.moved_hz;
                old.tuned_out = cur.tuned_out;
            } else if old.closed {
                old.moved_hz += self.moved_hz - snap.moved_hz;
            }
            merged.push(old);
        }
        merged.append(&mut now);
        self.channels = merged;
        // the revisions of what was being sent at the clear: its raw text is whole again
        for (channel, mut rev) in std::mem::take(&mut self.unplaced) {
            let of = self.channels.iter_mut().rev().find(|c| c.id == channel);
            if let Some(c) = of.filter(|c| rev.place(&c.chars)) {
                c.revisions.push(rev);
            }
        }
        for id in closed_since {
            self.exch.end_channel(id);
            self.dx.end_channel(id);
            self.notes.end_channel(id);
        }
    }

    /// The number of things in the lists that nothing shows, for the test of the long run (T67.35).
    #[cfg(test)]
    pub(crate) fn debug_private_len(&self) -> usize {
        self.last_wpm.len()
            + self.dx_heard.len()
            + self.word_paras.len()
            + self.left.len()
            + self.unplaced.len()
            + self.rec_log.len()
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
            // a revision of text that has been trimmed away must not reappear: neither when only the space after it is left
            let (chars, first) = (&c.chars, c.chars.first().map(|x| x.time_s));
            c.revisions.retain(|r| {
                let letter = |i: usize| chars[i].token != SPACE;
                first.is_some_and(|t| r.t_end >= t)
                    && (r.raw_tokens.iter().all(|&t| t == SPACE)
                        || stretch(chars, r.t_start, r.t_end).any(letter))
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cw_engine::ChannelInfo;

    pub(crate) fn ch(token: u8, t: f64) -> DecodedChar {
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

    /// T67.69: a first word without its beginning has no look of a callsign on the waterfall, in both views; the letters and their places are the same.
    #[test]
    fn a_first_word_without_its_beginning_is_a_plain_word_on_the_waterfall() {
        use cw_lang::wf_letters::{LetterKind, LetterView, LineView, Stamp};
        let view = LetterView {
            letter_cols: 0.2,
            height: 300.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            letter_h: 14.0,
            row_h: 14.0,
            uncertain_below: 0.6,
            unreadable_below: None,
            revised: true,
            front: Vec::new(),
        };
        let lines = LineView {
            letter_w: 7.2,
            row_h: 1.0,
            width: 900.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            uncertain_below: 0.6,
            unreadable_below: None,
            revised: true,
            front: Vec::new(),
        };
        let read = |cut: bool| {
            let mut s = AppState {
                letter_stamp: Some(Stamp::AfterEnd),
                ..Default::default()
            };
            s.apply(opened(0));
            for (i, c) in "1ABC DL1XYZ K".chars().enumerate() {
                let time_s = 1.0 + 0.4 * i as f64;
                say(&mut s, &c.to_string(), time_s);
                if cut && i < 4 {
                    s.apply(EngineEvent::WordCut {
                        channel: 0,
                        time_s,
                        start: true,
                    });
                }
            }
            let words = s.letters.layout(&view, &[], 0.0);
            (words, s.letters.lines(&lines, &[], 0.0))
        };
        let (mut words, mut rows) = read(false);
        let (cut_words, cut_rows) = read(true);
        assert_eq!(words[0].kind, LetterKind::Call);
        assert_eq!(rows[0].words[0].kind, LetterKind::Call);
        // nothing else is different
        words[0].kind = LetterKind::Plain;
        rows[0].words[0].kind = LetterKind::Plain;
        assert_eq!((words, rows), (cut_words, cut_rows));
    }

    /// T44.43: both kinds of `WordCut` reach the waterfall, and a word without its end is marked in the transcript also when the event is later than
    /// its last letter (the classic decoder stamps a letter with its beginning).
    #[test]
    fn a_word_that_a_hole_cut_is_plain_on_the_waterfall_and_in_the_text() {
        use cw_lang::wf_letters::{LetterKind, LetterView, Stamp};
        let view = LetterView {
            letter_cols: 0.2,
            height: 300.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            letter_h: 14.0,
            row_h: 14.0,
            uncertain_below: 0.6,
            unreadable_below: None,
            revised: true,
            front: Vec::new(),
        };
        let mut s = AppState {
            letter_stamp: Some(Stamp::AfterEnd),
            ..Default::default()
        };
        s.apply(opened(0));
        for (i, c) in "K1ABC DL1A 1ABC ".chars().enumerate() {
            let time_s = 1.0 + 0.4 * i as f64;
            say(&mut s, &c.to_string(), time_s);
            // the end of `DL1A` is missing (told 0.3 s after its stamp), and the beginning of `1ABC`
            if i == 9 {
                s.apply(EngineEvent::WordCut {
                    channel: 0,
                    time_s: time_s + 0.3,
                    start: false,
                });
            }
            if (11..15).contains(&i) {
                s.apply(EngineEvent::WordCut {
                    channel: 0,
                    time_s,
                    start: true,
                });
            }
        }
        let words = s.letters.layout(&view, &[], 0.0);
        let kinds: Vec<LetterKind> = words.iter().map(|w| w.kind).collect();
        use LetterKind::{Call, Plain};
        assert_eq!(kinds, [Call, Plain, Plain]);
        let c = &s.channels[0];
        let last_of_cut = c.chars[9].time_s;
        assert!((c.cuts[0] - last_of_cut).abs() < 1e-9, "{:?}", c.cuts);
        let paras = crate::transcript::paragraphs(std::slice::from_ref(c), None);
        let refs: Vec<_> = paras.iter().collect();
        let texts = crate::transcript::paragraph_chars(c, &refs, true, &[], &Default::default());
        let plain: String = texts
            .iter()
            .flatten()
            .map(|c| if c.turned { '-' } else { '+' })
            .collect();
        // (a word with one marked letter is plain)
        assert_eq!(plain, "+++++++++-+----+");
    }

    /// FUNC6.2: the letters of the waterfall are the reading of the text, each at the time of its own signal on the picture.
    #[test]
    fn the_letters_of_the_waterfall_follow_the_text_through_the_sessions() {
        use cw_lang::wf_letters::{LetterView, PictureWord, Stamp};
        let view = LetterView {
            letter_cols: 2.4,
            height: 124.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            letter_h: 13.2,
            row_h: 11.0,
            uncertain_below: 0.6,
            unreadable_below: Some(0.3),
            revised: true,
            front: Vec::new(),
        };
        let words = |s: &AppState| -> Vec<PictureWord> {
            let begins = s.waterfall.begins_s().unwrap_or(f64::MAX);
            s.letters.layout(&view, &[], begins)
        };
        let texts = |s: &AppState| -> Vec<String> {
            words(s)
                .iter()
                .map(|w| w.letters.iter().map(|l| l.text).collect())
                .collect()
        };
        // `seconds` of the picture, and in them the letters of `text`, one every 0.4 s from `t`
        let run = |s: &mut AppState, id: u32, text: &str, from: f64, t: f64, seconds: f64| {
            for k in 0..(seconds * 31.25) as u32 {
                s.apply(EngineEvent::Spectrum {
                    time_s: from + (f64::from(k) + 0.5) * 0.032,
                    power: vec![1e-6; 513],
                    sound: Vec::new(),
                });
            }
            for (k, &token) in cw_core::token::encode(text).unwrap().iter().enumerate() {
                s.apply(EngineEvent::Char {
                    channel: id,
                    ch: ch(token, t + 0.4 * k as f64),
                });
            }
            s.apply(EngineEvent::Status {
                stream_time_s: from + seconds,
                channels: Vec::new(),
                recording_s: None,
                input_peak_dbfs: -20.0,
            });
        };
        let mut s = AppState::default();
        s.waterfall.set_rows_per_s(8);
        s.letter_stamp = Some(Stamp::AfterEnd);
        s.apply(opened(0));
        run(&mut s, 0, "CQ DE", 0.0, 1.0, 6.0);
        assert_eq!(texts(&s), ["CQ", "DE"]);
        // the C (11 dots of 48 ms, stamped 3 dots after its end at 1.0 s) stands over its own signal
        let first = &words(&s)[0];
        let place = |s: &AppState, w: &PictureWord| {
            s.waterfall.place_of(w.at_s).unwrap() + w.letters[0].ahead
        };
        let begins = s.waterfall.place_of(0.0).unwrap();
        let want = (1.0 - (3.0 + 11.0 / 2.0) * 0.048) * 8.0;
        assert!((place(&s, first) - begins - want).abs() < 1.0);
        // a revision takes the place of the letters
        s.apply(EngineEvent::Revision {
            channel: 0,
            t_start: 2.2,
            t_end: 2.6,
            raw: "DE".into(),
            ctx: "TE".into(),
            alternatives: Vec::new(),
            raw_tokens: cw_core::token::encode("DE").unwrap(),
            ctx_tokens: cw_core::token::encode("TE").unwrap(),
            ctx_times: Vec::new(),
            second: false,
            apart: false,
        });
        assert_eq!(texts(&s), ["CQ", "TE"]);
        // Clear takes the text, not the picture with its letters
        s.clear_text();
        assert_eq!(texts(&s), ["CQ", "TE"]);
        // a file played after the capture: its times go on, the letters of both stand on the picture
        let base = s.begin_session();
        s.apply(opened(0));
        run(&mut s, 0, "TU", 0.0, 1.0, 6.0);
        let all = words(&s);
        assert_eq!(texts(&s), ["CQ", "TE", "TU"]);
        assert!(all[2].at_s > base && place(&s, &all[2]) > place(&s, &all[1]));
        // the receiver of RTTY: its characters are not drawn
        s.letter_stamp = None;
        s.apply(opened(1));
        run(&mut s, 1, "RYRY", 6.0, 7.0, 3.0);
        assert_eq!(texts(&s), ["CQ", "TE", "TU"]);
        // nor is a correction of its text (T69.2)
        s.apply(EngineEvent::Revision {
            channel: 1,
            t_start: 6.0,
            t_end: 8.0,
            raw: "RYRY".into(),
            ctx: "RYRT".into(),
            alternatives: Vec::new(),
            raw_tokens: cw_core::token::encode("RYRY").unwrap(),
            ctx_tokens: cw_core::token::encode("RYRT").unwrap(),
            ctx_times: Vec::new(),
            second: false,
            apart: false,
        });
        assert_eq!(texts(&s), ["CQ", "TE", "TU"]);
        // a playback starts again: nothing of it is left, also of the turns of the dial
        s.apply(EngineEvent::DialTurned {
            delta_hz: 300.0,
            tone_hz: None,
            time_s: 8.0,
        });
        assert!(!s.turns.is_empty());
        s.reset_playback();
        assert!(s.turns.is_empty());
        assert!(words(&s).is_empty());
        assert_eq!(s.waterfall.begins_s(), None);
    }

    /// FUNC6.4: the words of the vertical picture end before the trace of the next signal, also of one that nobody reads: it is found on the rows
    /// of the picture.
    #[test]
    fn a_signal_heard_on_the_picture_ends_the_lines_of_words_beside_it() {
        use cw_lang::wf_letters::{LineView, Stamp};
        let view = LineView {
            letter_w: 7.2,
            width: 900.0,
            lo_hz: 300.0,
            hi_hz: 1200.0,
            row_h: 0.6,
            uncertain_below: 0.6,
            unreadable_below: Some(0.3),
            revised: true,
            front: Vec::new(),
        };
        // a station at 600 Hz, and a carrier on the column `other` of the spectrum (7.8125 Hz each) from the first row on
        let lines = |other: Option<usize>| -> Vec<Vec<String>> {
            let mut s = AppState::default();
            s.waterfall.set_rows_per_s(16);
            s.letter_stamp = Some(Stamp::AfterEnd);
            s.apply(opened(0));
            let mut power = vec![1e-6f32; 513];
            if let Some(bin) = other {
                power[bin] = 1e-3;
            }
            let row = |s: &mut AppState, k: u32| {
                s.apply(EngineEvent::Spectrum {
                    time_s: (f64::from(k) + 0.5) * 0.032,
                    power: power.clone(),
                    sound: Vec::new(),
                });
            };
            for k in 0..200 {
                row(&mut s, k);
            }
            let words = cw_core::token::encode("SP9ABC SP9ABC").unwrap();
            for (k, token) in words.into_iter().chain([cw_core::token::SPACE]).enumerate() {
                s.apply(EngineEvent::Char {
                    channel: 0,
                    ch: ch(token, 6.5 + 0.4 * k as f64),
                });
            }
            let text =
                |w: &cw_lang::wf_letters::LineWord| w.letters.iter().map(|l| l.text).collect();
            let all = s.letters.lines(&view, &[], 0.0);
            all.iter()
                .map(|l| l.words.iter().map(text).collect())
                .collect()
        };
        assert_eq!(lines(None).concat(), ["SP9ABC", "SP9ABC"]);
        // 48 Hz (48 points) further there is no room for a callsign, 142 Hz further there is
        assert!(lines(Some(83)).is_empty());
        assert_eq!(lines(Some(95)).concat(), ["SP9ABC", "SP9ABC"]);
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
    fn a_speed_that_the_channel_lost_is_gone_at_once() {
        // T67.33f: 18 WPM stops, another station starts and its letters do not fit yet: "--", as on the page, not the 18 of the station before
        let status = |t: f64, id: u32, wpm: Option<f32>| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![cw_engine::ChannelInfo {
                channel: id,
                freq_hz: 600.0,
                wpm,
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(status(1.0, 0, Some(18.0)));
        s.apply(status(1.5, 0, None));
        assert_eq!(s.channels[0].wpm, None);
        s.apply(status(2.0, 0, Some(36.0)));
        assert_eq!(s.channels[0].wpm, Some(36.0));
        // a new session on the same signal still starts with the speed measured last (RU5-16)
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 2.5,
        });
        s.apply(opened(1));
        s.apply(status(3.0, 1, None));
        assert_eq!(s.channels[1].wpm, Some(36.0));
        s.apply(status(3.5, 1, Some(35.0)));
        s.apply(status(4.0, 1, None));
        assert_eq!(s.channels[1].wpm, None);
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
    fn the_last_word_ends_by_its_pause_a_space_or_the_close_of_the_channel() {
        // T34.31: the rule of `cw_lang::wordfeed::WordEnds`, the page's too
        let status = |t: f64| EngineEvent::Status {
            stream_time_s: t,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: -120.0,
        };
        let say = |s: &mut AppState, text: &str, t0: f64| {
            for (i, tok) in cw_core::token::encode(text)
                .unwrap()
                .into_iter()
                .enumerate()
            {
                s.apply(EngineEvent::Char {
                    channel: 0,
                    ch: DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9),
                });
            }
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        say(&mut s, "SP9ABC", 1.0);
        assert!(s.channels[0].word_open);
        s.apply(status(1.5));
        s.apply(status(2.0));
        assert!(
            s.channels[0].word_open,
            "half a second is a pause inside a word"
        );
        s.apply(status(2.5));
        assert!(
            !s.channels[0].word_open,
            "the one-second floor after the tick it arrived at"
        );
        say(&mut s, "TU", 3.0);
        assert!(s.channels[0].word_open);
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(cw_core::token::SPACE, 3.3, 0.9),
        });
        assert!(!s.channels[0].word_open, "a space ends it at once");
        say(&mut s, "K", 3.5);
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 4.0,
        });
        assert!(!s.channels[0].word_open, "so does the close of the channel");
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
            sound: Vec::new(),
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

    /// The letters of `text` keyed at `wpm` from `t0`, as the neural decoder stamps them (three dots after the end), and the end of the last one.
    fn keyed(text: &str, wpm: f64, t0: f64) -> (Vec<DecodedChar>, f64) {
        let dot_s = 1.2 / wpm;
        let (mut end, mut out) = (t0, Vec::new());
        for token in cw_core::token::encode(text).unwrap() {
            if token == cw_core::token::SPACE {
                out.push(ch(token, end + 5.0 * dot_s));
                end += 4.0 * dot_s;
            } else {
                end += cw_lang::wf_letters::length_dots(token) * dot_s;
                out.push(ch(token, end + 3.0 * dot_s));
                end += 3.0 * dot_s;
            }
        }
        (out, end - 3.0 * dot_s)
    }

    /// The rows of the text as the window draws them: the text and the sender of each.
    fn text_rows(s: &AppState) -> Vec<(String, Option<String>)> {
        crate::transcript::paragraphs(&s.channels, None)
            .iter()
            .map(|p| {
                let chars = &s.channels[p.view].chars[p.range.clone()];
                let line = chars
                    .iter()
                    .filter_map(|c| cw_core::token::token_str(c.token))
                    .collect::<String>();
                let words: Vec<&str> = line.split_whitespace().collect();
                let sender = cw_lang::qsonotes::paragraph_sender(&words);
                (words.join(" "), sender)
            })
            .collect()
    }

    #[test]
    fn a_callsign_at_8_wpm_is_one_row_with_its_sender_also_after_undo_and_a_replay() {
        // finding 3 of the UX review of v0.0.5: `... DE SP9ABC SP` and `9ABC K`, whose sender was `9ABC`
        let (call, end) = keyed("CQ CQ DE SP9ABC SP9ABC K", 8.0, 1.0);
        let (answer, _) = keyed("SP9ABC DE DL1XYZ K", 8.0, end + 4.0);
        let row = |text: &str, sender: &str| (text.to_string(), Some(sender.to_string()));
        let want = [
            row("CQ CQ DE SP9ABC SP9ABC K", "SP9ABC"),
            row("SP9ABC DE DL1XYZ K", "DL1XYZ"),
        ];
        let send = |s: &mut AppState, chars: &[DecodedChar]| {
            for ch in chars {
                s.apply(EngineEvent::Char {
                    channel: 0,
                    ch: ch.clone(),
                });
            }
        };
        let mut s = AppState {
            letter_stamp: Some(cw_lang::wf_letters::Stamp::AfterEnd),
            ..AppState::default()
        };
        s.apply(opened(0));
        send(&mut s, &call);
        // Clear between the two stations, then Undo after the second one
        let snap = s.snapshot_text();
        s.clear_text();
        send(&mut s, &answer);
        assert_eq!(text_rows(&s), want[1..]);
        s.restore_text(snap);
        assert_eq!(text_rows(&s), want);
        // the recording played again from its beginning
        s.reset_playback();
        s.apply(opened(0));
        send(&mut s, &call);
        send(&mut s, &answer);
        assert_eq!(text_rows(&s), want);
        // RTTY keeps the fixed seconds
        s.reset_playback();
        s.letter_stamp = None;
        s.apply(opened(0));
        send(&mut s, &call);
        assert!(text_rows(&s).len() > 1);
    }

    #[test]
    fn an_undone_clear_ends_the_channels_that_closed_in_the_meantime() {
        // the review of T39.36: Clear, a click on one of many stations, Undo: the old channels came back as open ones and stayed for good
        let mut s = AppState::default();
        s.exch.set_collect_channels(true);
        for channel in [0, 1] {
            s.apply(opened(channel));
            s.apply(EngineEvent::Char {
                channel,
                ch: ch(5, 1.0),
            });
        }
        let snap = s.snapshot_text();
        s.clear_text();
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 2.0,
        });
        s.restore_text(snap);
        assert!(s.exch.closed_for(0).is_some());
        assert!(s.exch.closed_for(1).is_none(), "still open");
    }

    #[test]
    fn an_undone_clear_knows_how_far_the_tones_moved_since() {
        let mut s = AppState::default();
        let close = |channel: u32| EngineEvent::ChannelClosed {
            channel,
            time_s: 2.0,
        };
        (0..3).for_each(|c| s.apply(opened(c)));
        s.apply(close(0));
        s.shift_freqs(-10.0);
        let snap = s.snapshot_text();
        s.clear_text();
        s.apply(close(1));
        s.shift_freqs(-30.0);
        s.restore_text(snap);
        let moved: Vec<f64> = s.channels.iter().map(|c| c.moved_hz).collect();
        assert_eq!(moved, [-40.0, -40.0, -40.0]);
        // the engine says where the open one is
        s.apply(EngineEvent::Status {
            stream_time_s: 3.0,
            channels: vec![ChannelInfo {
                channel: 2,
                freq_hz: 561.0,
                wpm: None,
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        assert!((s.channels[2].freq_hz + s.channels[2].moved_hz - 561.0).abs() < 1e-9);
    }

    #[test]
    fn a_station_that_the_dial_took_out_of_the_sound_leaves_the_table() {
        // the UX review: closed on the way, before the engine told of its last tones, the row stood at 206 Hz for half a minute
        let mut s = AppState::default();
        s.apply(opened(0));
        let turned = |time_s: f64| EngineEvent::DialTurned {
            delta_hz: -150.0,
            tone_hz: None,
            time_s,
        };
        s.apply(turned(1.0));
        s.apply(turned(1.25));
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 1.3,
        });
        let rows = |s: &AppState| {
            let policy = crate::textpanel::Policy::default();
            crate::textpanel::table_rows(
                &s.channels,
                &|t| 1.5 - t,
                &policy,
                false,
                false,
                "",
                crate::textpanel::TABLE_CHARS,
            )
            .len()
        };
        assert_eq!(rows(&s), 1);
        s.apply(turned(1.5));
        assert_eq!(rows(&s), 0);
        // and it does not come back with the dial: the station that comes back has a row of its own
        s.shift_freqs(450.0);
        assert_eq!(rows(&s), 0);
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
            ctx_times: Vec::new(),
            second: false,
            apart: false,
        }
    }

    /// The text of a second opinion in the place of `raw`.
    fn second((t_start, t_end): (f64, f64), raw: &str, ctx: &str) -> EngineEvent {
        // `encode` drops the spaces at the ends
        let tokens = |s: &str| -> Vec<u8> {
            let of = |c: char| (0..=u8::MAX).find(|&t| token_str(t) == Some(&c.to_string()));
            s.chars().filter_map(of).collect()
        };
        EngineEvent::Revision {
            channel: 0,
            t_start,
            t_end,
            raw: raw.into(),
            ctx: ctx.into(),
            alternatives: Vec::new(),
            raw_tokens: tokens(raw),
            ctx_tokens: tokens(ctx),
            ctx_times: Vec::new(),
            second: true,
            apart: false,
        }
    }

    /// The two characters of [`revision`], at `t0` and half a second later.
    fn type_ab(s: &mut AppState, t0: f64) {
        for (token, t) in [(2, t0), (3, t0 + 0.5)] {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(token, t),
            });
        }
    }

    /// T67.7: a Clear in the middle of a transmission takes its begin away; the revision of the whole transmission that comes after it does not
    /// bring the cleared text back. An Undo does, and the revision with it.
    #[test]
    fn a_revision_does_not_bring_back_a_text_that_was_cleared() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(2, 1.0),
        });
        let snap = s.snapshot_text();
        s.clear_text();
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(3, 1.5),
        });
        s.apply(revision(1.0, 1.5));
        assert_eq!(s.channels[0].chars.len(), 1);
        assert!(s.channels[0].revisions.is_empty(), "the text is gone");
        s.restore_text(snap);
        assert_eq!(s.channels[0].chars.len(), 2);
        assert_eq!(s.channels[0].revisions.len(), 1, "it is whole again");
        assert_eq!(s.channels[0].revisions[0].own.len(), 2);
        // only the last few wait, and the next Clear forgets them
        for i in 0..20 {
            s.apply(revision(100.0 + f64::from(i), 100.5 + f64::from(i)));
        }
        assert_eq!(s.unplaced.len(), MAX_UNPLACED);
        assert!((s.unplaced[MAX_UNPLACED - 1].1.t_start - 119.0).abs() < 1e-9);
        s.clear_text();
        assert!(s.unplaced.is_empty());
    }

    /// T67.32: with many stations read in parts, those of one do not push out the revisions of the others that an Undo needs.
    #[test]
    fn the_undo_of_a_clear_gives_every_channel_its_revisions_back() {
        let mut s = AppState::default();
        let of = |channel: u32, ev: EngineEvent| match ev {
            EngineEvent::Revision {
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                raw_tokens,
                ctx_tokens,
                ctx_times,
                second,
                ..
            } => EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                raw_tokens,
                ctx_tokens,
                ctx_times,
                second,
                apart: false,
            },
            ev => ev,
        };
        for channel in 0..16 {
            s.apply(opened(channel));
            for (token, t) in [(2, 1.0), (3, 1.5), (2, 4.0), (3, 4.5)] {
                s.apply(EngineEvent::Char {
                    channel,
                    ch: ch(token, t),
                });
            }
        }
        let snap = s.snapshot_text();
        s.clear_text();
        for (t0, t1) in [(1.0, 1.5), (4.0, 4.5)] {
            for channel in 0..16 {
                s.apply(of(channel, revision(t0, t1)));
            }
        }
        s.restore_text(snap);
        for c in &s.channels {
            assert_eq!(c.revisions.len(), 2, "channel {}", c.id);
        }
        // all together have a limit as well
        for channel in 100..200 {
            s.apply(opened(channel));
            for i in 0..20 {
                s.apply(of(
                    channel,
                    revision(100.0 + f64::from(i), 100.5 + f64::from(i)),
                ));
            }
        }
        assert_eq!(s.unplaced.len(), MAX_UNPLACED_ALL);
        assert!(s.unplaced.iter().all(|x| x.0 >= 168), "the last ones");
    }

    #[test]
    fn a_revision_is_stored_next_to_the_raw_characters() {
        let mut s = AppState::default();
        s.apply(opened(0));
        type_ab(&mut s, 1.0);
        s.apply(revision(1.0, 1.5));
        assert_eq!(s.channels[0].chars.len(), 2, "the raw text stays");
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

    /// T67.7: a revision of the second opinion is stored with its flag, and its text (empty or the same) reaches the letters of the waterfall.
    #[test]
    fn a_second_opinion_is_stored_with_its_flag_and_an_empty_one_takes_the_letters_away() {
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: ch(2, 1.0),
        });
        s.apply(EngineEvent::Revision {
            channel: 0,
            t_start: 1.0,
            t_end: 1.5,
            raw: "A".into(),
            ctx: String::new(),
            alternatives: Vec::new(),
            raw_tokens: vec![2],
            ctx_tokens: Vec::new(),
            ctx_times: Vec::new(),
            second: true,
            apart: false,
        });
        let r = &s.channels[0].revisions;
        assert_eq!(r.len(), 1);
        assert!(r[0].second && r[0].ctx_tokens.is_empty());
        // the raw characters stay for the text of the TNC, the spots and the alarm
        assert_eq!(s.channels[0].chars.len(), 1);
        // an ordinary revision is not a second opinion
        type_ab(&mut s, 2.0);
        s.apply(revision(2.0, 2.5));
        assert!(!s.channels[0].revisions[1].second);
    }

    /// The text on the screen with its revisions, as [`crate::revision::display_chars_timed`] draws it.
    fn on_screen(s: &AppState) -> String {
        let c = &s.channels[0];
        let shown = crate::revision::display_chars_timed(&c.chars, &c.revisions, true, &[]);
        shown.into_iter().map(|(_, c)| c.text).collect()
    }

    /// T67.41, the scene of the simulator with the seed 1062: a station ends without a space and the next one begins 2.4 s later. The list, the cards and
    /// the spots had two words there, the screen and the copy one.
    #[test]
    fn a_transmission_that_is_over_ends_its_word_on_the_screen() {
        // the first letters of the next station are here before the final text of the one before, or after it
        for late in [false, true] {
            let mut s = AppState::default();
            s.apply(opened(0));
            // `encode` drops the spaces at the ends
            let tokens = |x: &str| -> Vec<u8> {
                let of = |c: char| (0..=u8::MAX).find(|&t| token_str(t) == Some(&c.to_string()));
                x.chars().filter_map(of).collect()
            };
            let type_in = |s: &mut AppState, text: &str, times: &[f64]| {
                for (token, t) in tokens(text).into_iter().zip(times) {
                    s.apply(EngineEvent::Char {
                        channel: 0,
                        ch: ch(token, *t),
                    });
                }
            };
            let judged = |s: &mut AppState, t: f64, text: &str| {
                s.apply(EngineEvent::FinalText {
                    channel: 0,
                    t,
                    chars: tokens(text).into_iter().map(|k| ch(k, t - 1.5)).collect(),
                    calls: Vec::new(),
                });
            };
            type_in(&mut s, "J3WO", &[21.143, 21.783, 22.119, 22.551]);
            if !late {
                type_in(&mut s, "K2", &[24.951, 25.479]);
            }
            s.apply(second((20.935, 24.055), "J3WO", "JE3A"));
            judged(&mut s, 24.055, "JE3A ");
            if late {
                assert_eq!(on_screen(&s), "JE3A", "no space at the end of the text");
                type_in(&mut s, "K2", &[24.951, 25.479]);
            }
            type_in(&mut s, "5", &[25.911]);
            assert_eq!(on_screen(&s), "JE3A K25");
            s.apply(second((24.951, 27.415), "K25", "5NN 25"));
            // judged, but not over: the word goes on
            judged(&mut s, 27.415, "5NN 25");
            type_in(&mut s, "7 ", &[27.8, 28.0]);
            assert_eq!(on_screen(&s), "JE3A 5NN 257 ");
            // a space that is there is not doubled
            judged(&mut s, 28.5, "7 ");
            type_in(&mut s, "TU", &[29.863, 30.1]);
            assert_eq!(on_screen(&s), "JE3A 5NN 257 TU");
        }
    }

    /// The final text of a channel that closes ends at the very time of its last letter: that letter stays, and stands before the end of its word.
    #[test]
    fn a_letter_at_the_very_end_of_the_final_text_stays_on_the_screen() {
        let mut s = AppState::default();
        s.apply(opened(0));
        let say = |s: &mut AppState, token: u8, t: f64| {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(token, t),
            });
        };
        say(&mut s, 2, 10.0);
        say(&mut s, 9, 10.4);
        let before = on_screen(&s);
        assert_eq!(before.len(), 2);
        s.apply(EngineEvent::FinalText {
            channel: 0,
            t: 10.4,
            chars: vec![ch(2, 10.0), ch(9, 10.4), ch(SPACE, 10.4)],
            calls: Vec::new(),
        });
        assert_eq!(on_screen(&s), before);
        let c = &s.channels[0];
        assert!(crate::revision::shows_a_letter(
            &c.chars[1..],
            &c.revisions,
            true
        ));
        say(&mut s, 2, 12.0);
        assert_eq!(on_screen(&s), format!("{before} {}", &before[..1]));
    }

    #[test]
    fn trimmed_text_takes_its_revisions_with_it() {
        let mut s = AppState::default();
        s.apply(opened(0));
        for i in 0..10 {
            let token = if matches!(i, 2 | 9) { 3 } else { 2 };
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(token, f64::from(i)),
            });
        }
        s.apply(revision(1.0, 2.0)); // old: its characters are trimmed away
        s.apply(revision(8.0, 9.0)); // recent: stays
        s.prune(1000.0, 4); // keeps the characters at 6..=9 s
        let times: Vec<f64> = s.channels[0].revisions.iter().map(|r| r.t_start).collect();
        assert_eq!(times, vec![8.0]);
        // the space after the text is no part of it that would keep it
        let mut s = AppState::default();
        s.apply(opened(0));
        for (token, t) in [(2, 1.0), (3, 1.5), (SPACE, 2.0), (4, 9.0), (5, 9.5)] {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(token, t),
            });
        }
        s.apply(second((1.0, 2.0), "AB ", ""));
        assert_eq!(s.channels[0].revisions.len(), 1);
        s.prune(1000.0, 4);
        assert_eq!(s.channels[0].revisions.len(), 1, "its B is still there");
        s.prune(1000.0, 3);
        assert!(s.channels[0].revisions.is_empty(), "only its space is");
    }

    /// T67.7: there is something to copy while a letter is shown or a mark is there; a text that a second opinion took away is neither.
    #[test]
    fn a_copy_is_empty_when_no_letter_is_shown_and_nothing_is_marked() {
        let mut s = AppState::default();
        assert!(s.copy_is_empty(true));
        s.apply(opened(0));
        type_ab(&mut s, 1.0);
        assert!(!s.copy_is_empty(true) && !s.copy_is_empty(false));
        s.apply(second((1.0, 1.5), "AB", ""));
        assert!(s.copy_is_empty(true), "the text is gone");
        assert!(!s.copy_is_empty(false), "the raw text is shown");
        s.marks.push(2.0);
        assert!(!s.copy_is_empty(true));
        s.marks.clear();
        // a letter after it, and one that a second opinion read
        type_ab(&mut s, 5.0);
        assert!(!s.copy_is_empty(true));
        s.apply(second((5.0, 5.5), "AB", "K"));
        assert!(!s.copy_is_empty(true));
    }

    #[test]
    fn error_is_stored() {
        let mut s = AppState::default();
        s.apply(EngineEvent::Error("no model".into()));
        assert_eq!(s.last_error.as_deref(), Some("no model"));
        s.apply(EngineEvent::DecoderStopped("model".into()));
        assert_eq!(s.decoder_failed.as_deref(), Some("model"));
        s.apply(EngineEvent::Char {
            channel: 0,
            ch: cw_core::decoder::DecodedChar::new(3, 1.0, 0.9),
        });
        assert!(s.decoder_failed.is_none(), "it writes again");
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
            // a space alone has no token of its own in the encoder
            let token = match c {
                ' ' => SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(token, t0 + 0.1 * i as f64),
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

    /// T67.46d: the sidetone at the tone of the DX station: its key is not that of the station, so "call now" does not light when the operator is through.
    #[test]
    fn the_key_of_the_operator_is_not_that_of_the_dx_station() {
        let mut s = AppState::default();
        s.dx.set_dx_call(Some("ZL7DX".into()));
        s.apply(opened(0));
        let key = |s: &mut AppState, from: f64, to: f64| {
            let runs = ((to - from) * 10.0).round() as u32;
            s.apply(EngineEvent::KeyDown {
                channel: 0,
                t: from,
            });
            for i in 0..runs {
                let t_start = from + 0.1 * f64::from(i);
                s.apply(EngineEvent::KeyRun {
                    channel: 0,
                    t_start,
                    t_end: t_start + 0.05,
                });
            }
        };
        say(&mut s, "TU ", 1.0);
        key(&mut s, 0.9, 2.0);
        s.dx.tick(3.0);
        let end = s.dx.view(3.0).free_since.expect("it has finished");
        s.tx.report(cw_lang::txgate::TxSource::Radio, 3.1, true);
        key(&mut s, 3.2, 5.0);
        s.tx.report(cw_lang::txgate::TxSource::Radio, 5.1, false);
        assert_eq!(s.dx.view(4.0).free_since, Some(end));
        assert!(s.dx.view(6.5).free_since.is_none());
        assert!(s.keybar.latest_end(0).is_none(), "only Learn has the bar");
    }

    /// T67.50 nr 3: a callsign that the program cut in the middle gives no alarm, no sender and no colour, and the exchange has no station.
    #[test]
    fn a_word_that_the_program_cut_stays_in_the_text_but_is_no_callsign() {
        let read = |text: &str, cut: bool| {
            let mut s = AppState::default();
            s.alert.configure("SP9XYZ", true, true, None);
            s.apply(opened(0));
            say(&mut s, text, 1.0);
            if cut {
                s.apply(EngineEvent::WordCut {
                    channel: 0,
                    time_s: 2.4,
                    start: false,
                });
            }
            s.apply(EngineEvent::ChannelClosed {
                channel: 0,
                time_s: 2.6,
            });
            assert_eq!(s.channels[0].chars.len(), text.len(), "the text stays");
            assert_eq!(s.channels[0].unfinished(), cut);
            s
        };
        for cut in [false, true] {
            let run = read("CQ TEST DE DL1A", cut).exch.areas(None).run;
            assert_eq!(run.call.is_none(), cut, "{run:?}");
            // a piece of the own callsign (`G` is a cut `Z`) is no similar one; the whole one has its alarm with its last letter, whatever comes after it
            let alarms = |text: &str| read(text, cut).alert.take_pending().len();
            assert_eq!(alarms("QRL NW SP9XYG") == 0, cut);
            assert_eq!(alarms("QRL NW SP9XYZ"), 1);
        }
    }

    /// T67.69: the same for a first word whose beginning the program did not hear, and the word after it counts.
    #[test]
    fn a_first_word_without_its_beginning_stays_in_the_text_but_is_no_callsign() {
        let read = |text: &str, letters: usize| {
            let mut s = AppState::default();
            s.alert.configure("SP9XYZ", true, true, None);
            s.apply(opened(0));
            for (i, c) in text.char_indices() {
                let time_s = 1.0 + 0.1 * i as f64;
                say(&mut s, &c.to_string(), time_s);
                if i < letters {
                    s.apply(EngineEvent::WordCut {
                        channel: 0,
                        time_s,
                        start: true,
                    });
                }
            }
            assert_eq!(s.channels[0].chars.len(), text.len(), "the text stays");
            assert_eq!(s.channels[0].cut_start_s.is_some(), letters > 0);
            s
        };
        for cut in [false, true] {
            let alarms = |text: &str, n: usize| {
                let n = if cut { n } else { 0 };
                read(text, n).alert.take_pending().len()
            };
            // a piece of the own callsign (`I` is a cut `S`) as a similar one, and the whole one after the cut word
            assert_eq!(alarms("IP9XYZ NW ", 6) == 0, cut);
            assert_eq!(alarms("L1ABC SP9XYZ ", 5), 1);
        }
    }

    /// T44.43: a hole in the sound cuts a word in the middle of the text: it is no callsign, the text goes on, and the next word is not an open one.
    #[test]
    fn a_word_that_a_hole_cut_is_no_callsign_and_the_text_goes_on() {
        let read = |told: bool| {
            let mut s = AppState::default();
            s.apply(opened(0));
            for (i, c) in "CQ DE DL1A 1ABC K SP9XYZ ".chars().enumerate() {
                let time_s = 1.0 + 0.1 * i as f64;
                say(&mut s, &c.to_string(), time_s);
                let start = (11..15).contains(&i);
                if told && (i == 9 || start) {
                    s.apply(EngineEvent::WordCut {
                        channel: 0,
                        time_s,
                        start,
                    });
                }
                if i == 9 {
                    assert_eq!(s.channels[0].cut, told);
                }
            }
            s
        };
        let (today, told) = (read(false), read(true));
        assert_eq!(today.channels[0].chars, told.channels[0].chars);
        assert!(!told.channels[0].cut, "a letter came after it");
        assert_eq!(told.channels[0].cuts.len(), 5);
        assert!(told.channels[0].cut_start_s.is_none());
        let of = |s: &AppState| s.exch.areas(None).run.call.clone();
        assert!(of(&told).is_none_or(|c| c != of(&today).unwrap()));
        // the feed of the spots gets it too
        let ev = EngineEvent::WordCut {
            channel: 0,
            time_s: 2.0,
            start: false,
        };
        assert_eq!(
            format!("{:?}", told.shifted_for_feed(&ev)),
            format!("{ev:?}")
        );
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

    /// The stream time is `t`: the cards read again what was judged since the last time.
    fn clock(s: &mut AppState, t: f64) {
        s.apply(EngineEvent::Status {
            stream_time_s: t,
            channels: vec![],
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
    }

    /// The final text of channel 0 (T67.16): `text` one character per 0.1 s from `t0` with a space at its end, judged up to there, and its callsigns. The first
    /// one is empty: the channel has a second opinion. The clock goes on a little.
    fn judge(s: &mut AppState, text: &str, t0: f64, calls: &[(u32, &str)]) {
        let at = |i: usize| t0 + 0.1 * i as f64;
        let tokens = cw_core::token::encode(text).unwrap();
        let end = at(tokens.len());
        let mut chars: Vec<DecodedChar> = (tokens.into_iter().enumerate())
            .map(|(i, token)| ch(token, at(i)))
            .collect();
        if !chars.is_empty() {
            chars.push(ch(SPACE, end));
        }
        let candidate = |(id, call): &(u32, &str)| {
            let first = text.rfind(call).unwrap();
            match candidate_at(*id, call, at(first), at(first + call.len() - 1)) {
                EngineEvent::CallCandidate(c) => c,
                _ => unreachable!(),
            }
        };
        s.apply(EngineEvent::FinalText {
            channel: 0,
            t: end,
            chars,
            calls: calls.iter().map(candidate).collect(),
        });
        clock(s, end + 0.3);
    }

    /// The second decoder read what was sent between these times.
    fn second_reading(s: &mut AppState, raw: &str, ctx: &str, t_start: f64, t_end: f64) {
        s.apply(EngineEvent::Revision {
            channel: 0,
            t_start,
            t_end,
            raw: raw.into(),
            ctx: ctx.into(),
            alternatives: Vec::new(),
            raw_tokens: cw_core::token::encode(raw).unwrap(),
            ctx_tokens: cw_core::token::encode(ctx).unwrap(),
            ctx_times: Vec::new(),
            second: true,
            apart: false,
        });
    }

    fn listed(s: &AppState) -> Vec<&str> {
        s.calls.iter().map(|c| c.text.as_str()).collect()
    }

    /// The callsign of the run station on the card, and what the card says was read first in its place.
    fn run_station(s: &mut AppState) -> (Option<String>, Option<cw_lang::firstwords::First>) {
        let areas = s.exch.areas(None);
        let [marks, _] = s.first_marks(&areas, None);
        (areas.run.call, marks.call)
    }

    /// T67.16: the callsign list and the notes read only the final text of a channel with a second opinion; the card shows the first reading at once, then the
    /// final text in its place, with what was read first.
    #[test]
    fn the_list_and_the_notes_wait_for_the_second_opinion_and_the_card_changes() {
        let (raw, last) = ("CQ CQ DE DL1ABD DL1ABD K", "CQ CQ DE DL1ABC DL1ABC K");
        let end = 2.0 + 0.1 * raw.len() as f64;
        for second in [false, true] {
            let mut s = AppState::default();
            s.apply(opened(0));
            if second {
                judge(&mut s, "", 0.0, &[]);
            }
            say(&mut s, raw, 2.0);
            say(&mut s, " ", end);
            if second {
                // one that is too unknown for the list does not make it wait
                s.apply(candidate_at(7, "D???B", 2.3, 2.5));
            }
            assert!(!s.calls_wait());
            s.apply(candidate_at(0, "DL1ABD", 2.9, 4.2));
            assert_eq!(s.calls_wait(), second);
            assert_eq!(run_station(&mut s), (Some("DL1ABD".into()), None));
            let noted = |s: &AppState| {
                s.notes
                    .view()
                    .text(cw_lang::qsonotes::NoteField::TheirCall)
                    .to_string()
            };
            if !second {
                assert_eq!((listed(&s), noted(&s)), (vec!["DL1ABD"], "DL1ABD".into()));
                continue;
            }
            assert!(listed(&s).is_empty() && s.notes.view().is_empty());
            second_reading(&mut s, raw, last, 2.0, end - 0.1);
            judge(&mut s, last, 2.0, &[(0, "DL1ABC")]);
            assert!(!s.calls_wait());
            assert_eq!((listed(&s), noted(&s)), (vec!["DL1ABC"], "DL1ABC".into()));
            let first = cw_lang::firstwords::First {
                text: "DL1ABD".into(),
                second: true,
            };
            assert_eq!(run_station(&mut s), (Some("DL1ABC".into()), Some(first)));
            // a callsign of the first reading that comes after the final text of its time is late
            s.apply(candidate_at(1, "DL1ABD", 2.9, 4.2));
            assert_eq!(listed(&s), ["DL1ABC"]);
            assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABC"));
        }
    }

    /// T67.16: `DL6` of the second opinion is most often a piece of a callsign: it comes on the list when it was heard again. The card has it at once, and the
    /// list that reads the first reading alone has it as before.
    #[test]
    fn a_piece_of_a_callsign_comes_on_the_list_when_the_second_opinion_reads_it_again() {
        let piece = |seen: u32, t: f64| match candidate_at(0, "DL6", t, t + 0.2) {
            EngineEvent::CallCandidate(c) => CallCandidate { seen, ..c },
            _ => unreachable!(),
        };
        let mut s = AppState::default();
        s.apply(opened(0));
        s.apply(EngineEvent::CallCandidate(piece(1, 2.0)));
        assert_eq!(listed(&s), ["DL6"], "no second opinion");
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "TEST DL6 ", 2.0);
        judge(&mut s, "TEST DL6", 2.0, &[(0, "DL6")]);
        assert!(listed(&s).is_empty());
        assert_eq!(run_station(&mut s).0.as_deref(), Some("DL6"));
        say(&mut s, "TEST DL6 ", 10.0);
        let again = s.channels[0].chars.iter().filter(|c| c.time_s > 9.0);
        s.apply(EngineEvent::FinalText {
            channel: 0,
            t: 11.0,
            chars: again.cloned().collect(),
            calls: vec![piece(2, 10.5)],
        });
        assert_eq!(listed(&s), ["DL6"]);
        // the undo of a Clear brings none either
        say(&mut s, "TEST RA3 ", 20.0);
        let snap = s.snapshot_text();
        s.clear_text();
        judge(&mut s, "TEST RA3", 20.0, &[(1, "RA3")]);
        s.restore_text(snap);
        assert_eq!(listed(&s), ["DL6"]);
    }

    /// T67.16: the final text of what was sent before a Clear belongs to what the Clear took away: it comes back with it.
    #[test]
    fn the_final_text_of_what_was_cleared_comes_back_with_the_undo() {
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "CQ DE DL1ABD DL1ABD K ", 2.0);
        s.apply(candidate_at(0, "DL1ABD", 2.6, 3.8));
        assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABD"));
        assert!(s.calls_wait());
        let snap = s.snapshot_text();
        s.clear_text();
        assert!(!s.calls_wait(), "it is not for the new list");
        judge(&mut s, "CQ DE DL1ABC DL1ABC K", 2.0, &[(0, "DL1ABC")]);
        assert!(listed(&s).is_empty() && s.notes.view().is_empty());
        assert_eq!(run_station(&mut s).0, None);
        // what was sent since then is of the new list
        say(&mut s, "CQ DE OK1ABC OK1ABC K ", 20.0);
        judge(&mut s, "CQ DE OK1ABC OK1ABC K", 20.0, &[(1, "OK1ABC")]);
        assert_eq!(listed(&s), ["OK1ABC"]);
        s.restore_text(snap);
        assert_eq!(listed(&s), ["OK1ABC", "DL1ABC"]);
        let call = cw_lang::qsonotes::NoteField::TheirCall;
        assert_eq!(s.notes.view().text(call), "DL1ABC", "the notes from before");
        clock(&mut s, 24.0);
        assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABC"));
    }

    /// T67.30: the DX card says that it shows the first reading until the second opinion has judged what it shows, and after 90 s no more.
    #[test]
    fn the_dx_card_tells_that_it_shows_the_first_reading() {
        for second in [false, true] {
            let mut s = AppState::default();
            s.apply(opened(0));
            s.dx.set_dx_call(Some("ZL7DX".into()));
            if second {
                judge(&mut s, "", 0.0, &[]);
            }
            let marked = |s: &mut AppState| {
                let view = s.dx.view(s.stream_time_s);
                (view.worked.len(), s.dx_unjudged(&view))
            };
            assert_eq!(marked(&mut s), (0, false));
            say(&mut s, "DL1ABC 5NN TU ZL7DX UP ", 2.0);
            clock(&mut s, 5.0);
            assert_eq!(marked(&mut s), (1, second));
            if second {
                judge(&mut s, "DL1ABC 5NN TU ZL7DX UP", 2.0, &[(1, "DL1ABC")]);
                clock(&mut s, 6.0);
                assert_eq!(marked(&mut s), (1, false), "judged");
                // a text that is never judged (a silenced channel)
                say(&mut s, "DL2ABC 5NN TU ", 20.0);
                clock(&mut s, 22.0);
                assert_eq!(marked(&mut s), (2, true));
                clock(&mut s, 120.0);
                assert_eq!(marked(&mut s), (2, false));
            }
        }
    }

    /// T67.30: what waits for the second opinion is forgotten after 90 s also in the areas without the DX card.
    #[test]
    fn the_letters_that_wait_do_not_pile_up_while_the_dx_card_is_not_shown() {
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        for i in 0..20 {
            say(&mut s, "CQ TEST ", 10.0 + 60.0 * f64::from(i));
        }
        let kept = s.dx_heard.len();
        assert!((1..=3 * "CQ TEST ".len()).contains(&kept), "{kept}");
    }

    /// T67.16: the copy guard and the one against interference silence a channel, and no final text of it comes any more.
    #[test]
    fn the_list_does_not_wait_for_ever_for_a_channel_that_was_silenced() {
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "CQ DE DL1ABD DL1ABD K ", 2.0);
        s.apply(candidate_at(0, "DL1ABD", 2.6, 3.8));
        clock(&mut s, 60.0);
        assert!(s.calls_wait());
        clock(&mut s, 100.0);
        assert!(!s.calls_wait());
    }

    /// T67.16: the closing ends the last word, so its callsign of the first reading comes after it; the final text, which came right before it, has said which
    /// callsigns there were.
    #[test]
    fn a_callsign_of_the_first_reading_that_comes_after_the_closing_is_late() {
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "CQ DE DL1ABC DL1ABD", 2.0);
        judge(&mut s, "CQ DE DL1ABC DL1ABC", 2.0, &[(0, "DL1ABC")]);
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 5.0,
        });
        s.apply(candidate_at(1, "DL1ABD", 3.3, 3.8));
        clock(&mut s, 5.5);
        assert_eq!(listed(&s), ["DL1ABC"]);
        assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABC"));
    }

    /// T67.16: the operator answers at once. The gate of the transmission reaches back into what the card has read already: that stays, with its final text.
    #[test]
    fn an_answer_at_once_takes_nothing_off_the_card() {
        let mut s = AppState::default();
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "CQ DE DL1ABD ", 2.0);
        s.tx.report(cw_lang::txgate::TxSource::Radio, 3.25, true);
        assert!(
            s.tx.covers(3.1),
            "the last letters were sent a moment before"
        );
        // what is read of the own transmission is for nobody
        say(&mut s, "DE SP9XYZ ", 3.3);
        let calls = [(0, "DL1ABC"), (1, "SP9XYZ")];
        judge(&mut s, "CQ DE DL1ABC DE SP9XYZ", 2.0, &calls);
        assert_eq!(listed(&s), ["DL1ABC"]);
        assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABC"));
    }

    /// T67.16: the radio went somewhere else. What was heard before gets its final text and is shown as long as ever (a card keeps its station until there is
    /// another one); what the decoder still held then is for nobody.
    #[test]
    fn the_final_text_of_a_place_that_was_left_is_that_of_what_was_heard_there() {
        for second in [false, true] {
            let mut s = AppState::default();
            s.apply(opened(0));
            if second {
                judge(&mut s, "", 0.0, &[]);
                say(&mut s, "CQ DE DL1ABD DL1ABD K ", 2.0);
            } else {
                say(&mut s, "CQ DE DL1ABC DL1ABC K ", 2.0);
                s.apply(candidate_at(0, "DL1ABC", 2.6, 3.8));
            }
            clock(&mut s, 4.3);
            s.leave();
            // the decoder still held a word
            say(&mut s, "OK1ABC", 4.4);
            if second {
                judge(&mut s, "CQ DE DL1ABC DL1ABC K", 2.0, &[(0, "DL1ABC")]);
                judge(&mut s, "OK1ABC", 4.4, &[(1, "OK1ABC")]);
            }
            s.apply(EngineEvent::ChannelClosed {
                channel: 0,
                time_s: 5.5,
            });
            s.apply(candidate_at(1, "OK1ABC", 4.4, 4.9));
            clock(&mut s, 6.0);
            assert_eq!(run_station(&mut s).0.as_deref(), Some("DL1ABC"));
            assert_eq!(listed(&s), ["DL1ABC"], "{second}");
            let call = cw_lang::qsonotes::NoteField::TheirCall;
            assert_eq!(s.notes.view().text(call), "DL1ABC", "{second}");
        }
    }

    /// T67.33c: a station whose channel closed while another area was shown is a closed row when the operator comes back, not one that is heard.
    #[test]
    fn a_station_that_went_while_another_area_was_shown_is_not_heard_on_the_radar() {
        let mut s = AppState {
            radar_on: true,
            ..Default::default()
        };
        s.apply(opened(0));
        s.radar_on = false;
        s.apply(EngineEvent::ChannelClosed {
            channel: 0,
            time_s: 3.0,
        });
        s.radar_on = true;
        assert_eq!(s.radar.rows(5.0, true)[0].closed_for_s, Some(2.0));
    }

    /// T67.16: the operator looks at another area for a moment, and what a row of the Radar has heard is judged then.
    #[test]
    fn a_look_at_another_area_takes_nothing_off_the_radar() {
        for away in [false, true] {
            let mut s = AppState {
                radar_on: true,
                ..Default::default()
            };
            s.apply(opened(0));
            judge(&mut s, "", 0.0, &[]);
            say(&mut s, "CQ TEST DL1ABD DL1ABD", 2.0);
            s.radar_on = !away;
            let last = "CQ TEST DL1ABC DL1ABC";
            judge(&mut s, last, 2.0, &[(0, "DL1ABC")]);
            s.radar_on = true;
            say(&mut s, "TEST", 7.0);
            judge(&mut s, "TEST", 7.0, &[]);
            let row = s.radar.rows(8.0, true).remove(0);
            assert_eq!(row.tail.trim(), "CQ TEST DL1ABC DL1ABC TEST", "{away}");
            let call = row.call.map(|c| c.text);
            assert_eq!(call.as_deref(), Some("DL1ABC"), "{away}");
        }
    }

    /// T67.16: the alarm of the first reading comes at once and is not repeated; the second opinion has one for an own callsign that the first reading did not
    /// have, at the frequency of the channel. The final text of the own transmission is read by nobody.
    #[test]
    fn the_second_opinion_sounds_the_alarm_that_the_first_reading_missed() {
        let sent = "SP9XYZ DE DL1ABC K";
        for (first, own, alarms) in [
            (sent, false, vec![false]),
            ("SPTTYZ DE DL1ABC K", false, vec![true]),
            ("SPTTYZ DE DL1ABC K", true, vec![]),
        ] {
            let mut s = AppState::default();
            s.alert.configure("SP9XYZ", false, false, None);
            s.apply(opened(0));
            judge(&mut s, "", 0.0, &[]);
            if own {
                s.tx.report(cw_lang::txgate::TxSource::Radio, 1.0, true);
            }
            say(&mut s, first, 2.0);
            say(&mut s, " ", 3.8);
            let mut all = s.alert.take_pending();
            assert_eq!(all.len(), usize::from(first == sent));
            judge(&mut s, sent, 2.0, &[(0, "SP9XYZ")]);
            all.extend(s.alert.take_pending());
            let second: Vec<bool> = all.iter().map(|p| p.second).collect();
            assert_eq!(second, alarms, "{first} {own}");
            assert!(all.iter().all(|p| (p.freq_hz - 600.0).abs() < 1e-9));
            assert_eq!(listed(&s).is_empty(), own);
        }
    }

    /// T67.16: in a later session the final text has the times, the channel and the callsign numbers of this state, also for the spots.
    #[test]
    fn the_final_text_of_a_later_session_is_shifted() {
        let mut s = AppState::default();
        s.apply(opened(0));
        say(&mut s, "E", 3.0);
        s.apply(call(4, "SP9ABC", 1));
        let base = s.begin_session();
        let ev = EngineEvent::FinalText {
            channel: 0,
            t: 2.0,
            chars: vec![ch(5, 1.0)],
            calls: match candidate_at(0, "DL1ABC", 1.0, 1.5) {
                EngineEvent::CallCandidate(c) => vec![c],
                _ => Vec::new(),
            },
        };
        let EngineEvent::FinalText {
            channel,
            t,
            chars,
            calls,
        } = s.shifted_for_feed(&ev)
        else {
            panic!("another event");
        };
        assert!(channel > 0 && calls[0].channel == channel && calls[0].id > 4);
        let times = [t, chars[0].time_s, calls[0].t_first, calls[0].t_last];
        for (got, own) in times.into_iter().zip([2.0, 1.0, 1.0, 1.5]) {
            assert!((got - base - own).abs() < 1e-9, "{got}");
        }
        s.apply(opened(0));
        judge(&mut s, "", 0.0, &[]);
        say(&mut s, "DL1ABD ", 1.0);
        judge(&mut s, "DL1ABC", 1.0, &[(0, "DL1ABC")]);
        assert_eq!(listed(&s), ["DL1ABC"]);
        assert_eq!(s.calls[0].channel, channel);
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
    fn a_revision_is_shifted_with_the_times_of_its_characters() {
        let mut st = AppState::default();
        st.apply(opened(0));
        let at = st.begin_session();
        let mut ev = revision(2.0, 2.5);
        if let EngineEvent::Revision { ctx_times, .. } = &mut ev {
            *ctx_times = vec![1.9, 2.6];
        }
        let EngineEvent::Revision {
            channel,
            t_start,
            t_end,
            ctx_times,
            ..
        } = st.shifted(ev)
        else {
            panic!("another event")
        };
        assert_eq!((channel, ctx_times.len()), (1, 2));
        let got = [t_start, t_end, ctx_times[0], ctx_times[1]];
        for (x, y) in got.iter().zip([2.0, 2.5, 1.9, 2.6]) {
            assert!((x - (at + y)).abs() < 1e-9);
        }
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

    #[test]
    fn the_callers_are_heard_only_while_they_are_wanted_and_never_in_the_own_transmission() {
        let word = |t: f64| {
            EngineEvent::PileupWord(cw_engine::PileupWord {
                word: cw_lang::wordfeed::Word {
                    text: "SP9XYZ".into(),
                    t_start: t - 1.0,
                    t_end: t,
                    min_conf: 0.9,
                    masked: "SP9XYZ".into(),
                    prosign: false,
                },
                offset_hz: 1400.0,
            })
        };
        let place = |st: &mut AppState| {
            let w = cw_lang::dxwatch::DxWorked {
                call: "SP9XYZ".into(),
                t: 10.0,
                t_start: 10.0,
                partial: false,
            };
            st.dx_listen.update(&[w], true, 11.0);
            st.dx_listen.view(11.0).offset_hz
        };
        let mut st = AppState::default();
        st.apply(word(9.0));
        assert_eq!(place(&mut st), None);
        st.set_dx_listen(true);
        st.apply(word(9.0));
        assert_eq!(place(&mut st), Some(1400.0));
        // Clear forgets it and Undo brings it back
        let snap = st.snapshot_text();
        st.clear_text();
        assert_eq!(place(&mut st), None);
        st.restore_text(snap);
        assert_eq!(place(&mut st), Some(1400.0));
        // another tone: the old offsets say nothing
        st.apply(EngineEvent::PileupReset);
        st.dx_listen.update(&[], true, 11.0);
        assert_eq!(place(&mut st), None);
        // switched off: Undo does not bring it back
        st.apply(word(9.0));
        let snap = st.snapshot_text();
        st.set_dx_listen(false);
        st.restore_text(snap);
        assert_eq!(place(&mut st), None);
    }

    /// T67.33c: the undo of a Clear brings back the rows of the Radar and the queue drawn from them, and not those of a tone that was left since.
    #[test]
    fn an_undo_brings_back_the_next_stations() {
        // also with a Clear and an undo while another area is shown
        for (retuned, away) in [(false, false), (true, false), (false, true)] {
            let mut s = AppState {
                radar_on: true,
                ..AppState::default()
            };
            s.apply(opened(0));
            say(&mut s, "CQ TEST DL1ABC TEST ", 1.0);
            clock(&mut s, 5.0);
            let queue = |s: &mut AppState| {
                let rows = s.radar.rows(s.stream_time_s, true);
                let epoch = s.radar.epoch();
                s.sap.update(s.stream_time_s, epoch, &rows).queue
            };
            let before = queue(&mut s);
            assert_eq!(before.slots, [0]);
            s.radar_on = !away;
            let snap = s.snapshot_text();
            s.clear_text();
            clock(&mut s, 5.5);
            assert!(queue(&mut s).slots.is_empty());
            if retuned {
                s.retune();
            }
            s.restore_text(snap);
            s.radar_on = true;
            clock(&mut s, 6.0);
            let after = queue(&mut s);
            if retuned {
                assert!(after.slots.is_empty());
            } else {
                assert_eq!((after.slots, after.epoch), (before.slots, before.epoch));
                assert_eq!(
                    s.radar.rows(6.0, true)[0].call.as_ref().unwrap().text,
                    "DL1ABC"
                );
            }
        }
    }

    /// T67.84: a correction whose raw text reaches over a pause after which a row begins comes in parts (`cw_lang::revised::divide`, as the engine
    /// tells it), and each row of the text has its own; the whole revision stood in the row of its first letter.
    #[test]
    fn a_correction_over_the_beginning_of_a_row_stands_in_two_rows() {
        use cw_lang::wf_letters::Stamp;
        let token = |c: char| match c {
            ' ' => SPACE,
            c => cw_core::token::encode(&c.to_string()).unwrap()[0],
        };
        let heard = [('K', 1.0), (' ', 1.2), ('O', 4.6), ('K', 4.8), ('2', 5.0)];
        // the callsign goes on after the correction
        let later = [('X', 5.4), ('Y', 5.6), ('Z', 5.8)];
        let rows = |divided: bool, after: bool, revised: bool| -> Vec<String> {
            let mut s = AppState {
                letter_stamp: Some(Stamp::AfterEnd),
                ..AppState::default()
            };
            s.apply(opened(0));
            let type_all = |s: &mut AppState, all: &[(char, f64)]| {
                for &(c, t) in all {
                    s.apply(EngineEvent::Char {
                        channel: 0,
                        ch: ch(token(c), t),
                    });
                }
            };
            type_all(&mut s, &heard);
            if !after {
                type_all(&mut s, &later);
            }
            let tokens = |t: &str| -> Vec<u8> { t.chars().map(token).collect() };
            let (raw, ctx) = (tokens("K OK2"), tokens("K 0K2"));
            let tell = |s: &mut AppState, (t_start, t_end): (f64, f64), raw: &[u8], ctx: &[u8]| {
                s.apply(EngineEvent::Revision {
                    channel: 0,
                    t_start,
                    t_end,
                    raw: cw_core::token::decode(raw),
                    ctx: cw_core::token::decode(ctx),
                    alternatives: Vec::new(),
                    raw_tokens: raw.to_vec(),
                    ctx_tokens: ctx.to_vec(),
                    ctx_times: Vec::new(),
                    second: true,
                    apart: false,
                });
            };
            if divided {
                let chars = &s.channels[0].chars;
                let mut tracker = cw_lang::over::RowTracker::new(Some(Stamp::AfterEnd));
                let begins: Vec<bool> = chars.iter().map(|c| tracker.on_char(c)).collect();
                let parts =
                    cw_lang::revised::divide(chars, &begins, (1.0, 5.0), &raw, &ctx, &[]).unwrap();
                for p in parts {
                    let (raw, ctx) = (&raw[p.raw.clone()], &ctx[p.ctx.clone()]);
                    tell(&mut s, (p.t_start, p.t_end), raw, ctx);
                }
            } else {
                tell(&mut s, (1.0, 5.0), &raw, &ctx);
            }
            if after {
                type_all(&mut s, &later);
            }
            let view = &s.channels[0];
            let paras = crate::transcript::paragraphs(&s.channels, None);
            let paras: Vec<_> = paras.iter().collect();
            let turns = cw_lang::turns::FastTurns::default();
            let texts = crate::transcript::paragraph_chars(view, &paras, revised, &[], &turns);
            let text = |row: &Vec<crate::revision::DChar>| -> String {
                let all: String = row.iter().map(|c| c.text.as_str()).collect();
                all.trim().to_string()
            };
            texts.iter().map(text).collect()
        };
        for after in [false, true] {
            assert_eq!(rows(true, after, true), ["K", "0K2XYZ"], "{after}");
            assert_eq!(rows(true, after, false), ["K", "OK2XYZ"], "{after}");
        }
        // told whole, it went into the first row with the beginning of the callsign
        assert_eq!(rows(false, true, true), ["K 0K2", "XYZ"]);
    }

    /// T67.84: a word that goes over the beginning of a row leaves the earlier one without a letter: its part takes the letter away without a sign
    /// (`second` off), and the row is not drawn and has no line in the copy.
    #[test]
    fn a_row_that_a_moved_word_leaves_empty_has_no_sign_and_no_line() {
        let k = |c: char| cw_core::token::encode(&c.to_string()).unwrap()[0];
        let mut s = AppState::default();
        s.apply(opened(0));
        for (c, t) in [('O', 1.0), ('K', 4.6), ('2', 4.8), ('X', 5.0)] {
            s.apply(EngineEvent::Char {
                channel: 0,
                ch: ch(k(c), t),
            });
        }
        let chars = &s.channels[0].chars;
        let mut tracker = cw_lang::over::RowTracker::new(None);
        let begins: Vec<bool> = chars.iter().map(|c| tracker.on_char(c)).collect();
        let raw = [k('O'), SPACE, k('K'), k('2'), k('X')];
        // the network wrote no space: it is gone with the space before the text
        let raw: Vec<u8> = raw.into_iter().filter(|&t| t != SPACE).collect();
        let ctx = [k('O'), k('K'), k('2'), k('X')];
        let parts = cw_lang::revised::divide(chars, &begins, (1.0, 5.0), &raw, &ctx, &[]).unwrap();
        assert_eq!(
            parts.iter().map(|p| p.moved).collect::<Vec<_>>(),
            [true, false]
        );
        for p in parts {
            let (raw, ctx) = (&raw[p.raw.clone()], &ctx[p.ctx.clone()]);
            s.apply(EngineEvent::Revision {
                channel: 0,
                t_start: p.t_start,
                t_end: p.t_end,
                raw: cw_core::token::decode(raw),
                ctx: cw_core::token::decode(ctx),
                alternatives: Vec::new(),
                raw_tokens: raw.to_vec(),
                ctx_tokens: ctx.to_vec(),
                ctx_times: Vec::new(),
                second: !p.moved,
                apart: false,
            });
        }
        let paras = crate::transcript::paragraphs(&s.channels, None);
        let of: Vec<_> = paras.iter().collect();
        let turns = cw_lang::turns::FastTurns::default();
        let texts = crate::transcript::paragraph_chars(&s.channels[0], &of, true, &[], &turns);
        assert!(
            texts[0].is_empty(),
            "no letter and no sign: {:?}",
            texts[0].len()
        );
        let policy = crate::textpanel::Policy::default();
        let copy = crate::transcript::copy_text(&s.channels, None, &policy, true, &[]);
        assert!(
            copy.lines().count() == 1 && copy.ends_with("OK2X\n"),
            "{copy}"
        );
    }
}
