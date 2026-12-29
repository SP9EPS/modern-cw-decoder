//! The Contest Radar (M50, T50.1 and T50.2): the list of the stations of the received slice, CW and RTTY on equal terms, with when each
//! was last read, its pitch, its speed (CW) or its baud rate and shift (RTTY), its level, how doubtful its text is, and the phase of
//! its newest transmission (CQ, exchange, a request to repeat, a probable end) with what the phase is read from.
//!
//! The board only **reads** the events of the engine (`ChannelOpened`, `Char`, `Status`, `CallCandidate`, `ChannelClosed`): it changes
//! nothing of the decoder, the card of the exchange, the AFC, the tuning, the log or the spots. It keeps an automaton of its own for
//! every channel ([`QsoFsm`], with [`TextSource::Cw`] or [`TextSource::Rtty`]), apart from the card the operator reads. Both editions
//! use it: the program directly, the page through `cw-web`.
//!
//! What the Radar says and does not say (thresholds and rules written before the code in `docs/QUESTIONS.md`, entry "T50.1 i T50.2:
//! pomiar bazowy, kontrakty i progi przed kodem"):
//! - a row is one channel: two rows near in Hz stay two rows, and nothing here says who answered whom (the pairing by time or by
//!   distance in Hz has a negative result, `docs/results/pomysly-odrzucone-2026-12-11.md`);
//! - a measure that is not there is `None` (a dash), never zero; RTTY has no speed in WPM and CW has no baud rate;
//! - the freshness of a row follows the age of its newest character: live up to [`LIVE_S`], recent up to [`RECENT_S`], old up to
//!   [`OLD_S`], then the row leaves the list; a row of a channel that closed leaves [`CLOSED_KEEP_S`] after the closing; while the
//!   session is stopped no row is live;
//! - the phase is the phase of the newest transmission of the channel: a fact when the words say it (`CQ`, a request to repeat, an
//!   exchange read by the automaton), a supposition when it is a conclusion (a probable end: a closing word of a station that is known
//!   strongly). Anything weaker gives no phase.

use crate::card::{AreaCall, AreaView, CardState};
use crate::exchange::{is_report, ExchangeFormat};
use crate::exchtracker::ExchangeTracker;
use crate::over::{OverTracker, OVER_GAP_S, PARAGRAPH_GAP_S};
use crate::qso::{AtTone, ToldCall, ToneCall, REOPEN_HZ};
use crate::qsofsm::{QsoFsm, TextSource};
use crate::reread::{Reader, Reread, Step};
use crate::sender::without_portable_suffix;
use crate::turns::FastTurns;
use crate::wordfeed::KEY_SILENCE_S;
use crate::words::{classify, WordKind};
use crate::CallCandidate;
use cw_core::decoder::DecodedChar;
use cw_core::token::{token_str, SPACE};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// A row is live while the age of its newest character is at most this (seconds of stream time). The oldest reading of a station that was
/// still sending was 2,99 s in the measurement of T50.1 (`radar_age`, 14 WPM by hand).
pub const LIVE_S: f64 = 4.0;
/// A row is recent up to this age ([`crate::sender::EXCHANGE_WINDOW_S`]: the window in which the card pairs the transmissions of a station).
pub const RECENT_S: f64 = 30.0;
/// A row is old up to this age ([`crate::sender::CQ_CALL_MEMORY_S`]: how long the card remembers a station); older rows leave the list.
pub const OLD_S: f64 = 120.0;
/// A row of a channel that closed leaves the list this long after the closing ([`crate::qso::CLOSED_KEEP_S`]).
pub const CLOSED_KEEP_S: f64 = 60.0;
/// The list has at most this many rows; the oldest readings go first.
pub const MAX_ROWS: usize = 40;
/// How many readings of callsigns a row remembers for the uncertainty of its leading station.
const KNOWN_CALLS: usize = 8;
/// The tail of the text of a row has at most this many characters.
pub const TAIL_CHARS: usize = 40;
/// So many characters of the end of the text are kept: a tail that began inside a word is then always too long for
/// [`TAIL_CHARS`], also with a space at its end, and [`last_words`] leaves that word out.
const TAIL_KEPT: usize = TAIL_CHARS + 2;
/// The doubt of a row counts the last this many characters.
pub const DOUBT_WINDOW: usize = 60;
/// A row shows its doubt from this many characters.
pub const DOUBT_MIN: usize = 10;
/// A character below this confidence is doubtful (the page's `UNREADABLE_BELOW`).
pub const UNREADABLE_BELOW: f32 = 0.3;
/// The key of a channel counts as still keying while its silence is below this (seconds): the silence of the key mask that closes a
/// word of the word feed ([`KEY_SILENCE_S`]). Between two letters or two words of a hand-keyed CQ the key is up for less (T57.1).
pub const KEY_ACTIVE_S: f64 = KEY_SILENCE_S;
/// The words of the newest transmission kept for the phase.
const MAX_WORDS: usize = 24;
/// An exchange of the automaton belongs to the transmission when it ends this long before it begins (seconds).
const EXCHANGE_SLACK_S: f64 = 0.5;
/// Two markers of a transmission closer than this (seconds) are one moment: the exchange wins.
const TIE_S: f64 = 0.05;

/// What the signal of a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RadarMode {
    /// A CW signal: it has a speed in WPM.
    Cw,
    /// An RTTY signal: it has a baud rate and a shift.
    Rtty,
}

/// The parameters of the RTTY receiver the rows have (RTTY is one fixed receiver in the audio engine).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RttyParams {
    /// The baud rate.
    pub baud: f64,
    /// The distance of the two tones, Hz.
    pub shift_hz: f64,
}

/// How fresh a row is (the age of its newest character against the thresholds [`LIVE_S`], [`RECENT_S`], [`OLD_S`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// Read within [`LIVE_S`].
    Live,
    /// Read within [`RECENT_S`].
    Recent,
    /// Read within [`OLD_S`].
    Old,
    /// The session is stopped: the age does not run on and nothing is live.
    Stopped,
}

/// The phase of the newest transmission of a station.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKind {
    /// It calls CQ (a fact: the word `CQ` is in the transmission).
    Cq,
    /// It sends an exchange (a fact: the automaton read a report in the transmission).
    Exchange,
    /// It asks for a repeat (a fact: `AGN`, `?`, `NR?`, `CALL?`, `QRZ?`, ...).
    Repeat,
    /// A probable end (a supposition: a closing word, `TU`, `73` or `SK`, of a station the automaton knows strongly).
    Closing,
}

impl PhaseKind {
    /// Whether the phase is a conclusion rather than what the words say (shown as "probably").
    pub fn is_supposition(self) -> bool {
        self == PhaseKind::Closing
    }
}

/// What a phase is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseSource {
    /// The words of the transmission.
    Words,
    /// The exchange the automaton read from the words.
    Automaton,
    /// A closing word and the station the automaton knows strongly.
    WordsAndStation,
}

/// The phase of a row with its evidence.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RadarPhase {
    /// What it is.
    pub kind: PhaseKind,
    /// What it is read from.
    pub source: PhaseSource,
    /// Stream time of the last character of the transmission.
    pub t_end: f64,
    /// The transmission is still going on (its last character is not older than [`OVER_GAP_S`], and an RTTY line is not ended).
    pub ongoing: bool,
    /// The words the phase is read from (the tail of the transmission).
    pub quote: String,
}

/// How long an event stays in the log of a row, stream seconds (M66, T66.5).
pub const EVENT_KEEP_S: f64 = 60.0;

/// The most events a row keeps (M66, T66.5).
pub const EVENTS_MAX: usize = 4;

/// One event of the line of a station: the phase that the existing rule of the phase gave for a transmission, noted once when it appeared
/// (M66, T66.5). It is the same word as the phase of the row, never a new reading: no rule of recognition was added for it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RadarEvent {
    /// The phase it was.
    pub kind: PhaseKind,
    /// Stream time of the last character of the transmission when the event was noted.
    pub t: f64,
    /// A supposition (a probable end), not what the words say.
    pub supposition: bool,
    /// The words the phase was read from.
    pub quote: String,
}

/// The most pills of events a details card shows (UX review of M66, 2026-12-21).
pub const PILLS_MAX: usize = 3;

/// One pill of the events of a row: the phase it was, how many transmissions in a row gave it, and the words of the newest of them.
#[derive(Clone, Debug, PartialEq)]
pub struct EventPill {
    /// The phase.
    pub kind: PhaseKind,
    /// A supposition (a probable end).
    pub supposition: bool,
    /// How many events of this phase in a row it stands for (`wymiana ×2`).
    pub count: usize,
    /// The words of the newest of them.
    pub quote: String,
}

/// The pills of the events of a row (UX review of M66, 2026-12-21): the newest first, at most [`PILLS_MAX`], equal phases in a row folded into one with
/// a count, and without the newest event while it is the phase the row shows (the line of the phase says it already). `web/radar.js` `eventPills` is
/// the twin.
pub fn event_pills(events: &[RadarEvent], phase: Option<&RadarPhase>) -> Vec<EventPill> {
    let mut newest_first: Vec<&RadarEvent> = events.iter().rev().collect();
    if let (Some(p), Some(e)) = (phase, newest_first.first()) {
        if e.kind == p.kind {
            newest_first.remove(0);
        }
    }
    let mut out: Vec<EventPill> = Vec::new();
    for e in newest_first {
        match out.last_mut() {
            Some(last) if last.kind == e.kind => last.count += 1,
            _ => {
                if out.len() == PILLS_MAX {
                    break;
                }
                out.push(EventPill {
                    kind: e.kind,
                    supposition: e.supposition,
                    count: 1,
                    quote: e.quote.clone(),
                });
            }
        }
    }
    out
}

/// A callsign of a row and how sure it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RadarCall {
    /// The text, `?` for a character below the confidence limit of the tracker.
    pub text: String,
    /// The reading is not sure: it has a `?`, it was heard once, or other readings oppose it.
    pub uncertain: bool,
    /// The callsign book has it (`CallStatus::Exact`).
    pub in_book: bool,
}

/// How doubtful the text of a row is: the count of doubtful characters among the last [`DOUBT_WINDOW`] (not a grade: it is not calibrated).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Doubt {
    /// Doubtful characters.
    pub unsure: u32,
    /// Characters counted.
    pub of: u32,
}

/// One row of the Radar list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RadarRow {
    /// The channel of the engine (the key of the row within the epoch).
    pub channel: u32,
    /// CW or RTTY.
    pub mode: RadarMode,
    /// The pitch of the channel, Hz.
    pub freq_hz: f64,
    /// The callsign, when the tracker has one.
    pub call: Option<RadarCall>,
    /// Only the first reading has that callsign: the text of the channel gets a second opinion, which has not judged it yet (T67.16).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub first_call: bool,
    /// Stream time of the newest character, `None` before the first.
    pub last_read_s: Option<f64>,
    /// Age of the newest character (stream seconds), `None` before the first.
    pub age_s: Option<f64>,
    /// How fresh the row is.
    pub freshness: Freshness,
    /// Seconds since the channel closed, `None` while it is open.
    pub closed_for_s: Option<f64>,
    /// The speed in WPM (CW only, and only when the engine has a reading).
    pub wpm: Option<f32>,
    /// The last speed the engine had for the channel, for the points of the Smart S&P only: while there is none now, the station keeps its place in
    /// the queue (T67.33f). The list shows [`RadarRow::wpm`].
    #[serde(skip)]
    pub last_wpm: Option<f32>,
    /// The baud rate (RTTY only).
    pub baud: Option<f32>,
    /// The shift in Hz (RTTY only).
    pub shift_hz: Option<f32>,
    /// The peak to floor ratio of the track at its last detection, dB (the engine's `ChannelInfo.snr_db`; a first measure, not an SNR).
    pub snr_db: Option<f32>,
    /// The doubt of the text, `None` before [`DOUBT_MIN`] characters.
    pub doubt: Option<Doubt>,
    /// The end of the text (at most [`TAIL_CHARS`] characters), from a whole word on.
    pub tail: String,
    /// The phase of the newest transmission, `None` when nothing is sure enough.
    pub phase: Option<RadarPhase>,
    /// How many transmissions of the channel in a row were a CQ with no other transmission between them, counting the newest (0 when the
    /// newest is not a CQ). It is what Smart S&P reads as "the CQ was repeated" (M50, T50.3).
    pub cq_count: u32,
    /// The last events of the line of the station (at most [`EVENTS_MAX`], not older than [`EVENT_KEEP_S`]), oldest first (M66, T66.5).
    pub events: Vec<RadarEvent>,
}

/// The newest transmission of a channel: its words (the time is that of the last character of the word) and its span.
#[derive(Clone, Debug, Default)]
struct Over {
    words: VecDeque<(String, f64)>,
    open_word: String,
    t_start: f64,
    t_end: f64,
    /// An RTTY line break ended it.
    ended: bool,
}

impl Over {
    fn close_word(&mut self) {
        if !self.open_word.is_empty() {
            if self.words.len() == MAX_WORDS {
                self.words.pop_front();
            }
            let w = std::mem::take(&mut self.open_word);
            self.words.push_back((w, self.t_end));
        }
    }

    /// Whether its station gave `call` as its own one: after a word that only the station that runs sends (`TEST F6QTH F6QTH`). A station that calls sends
    /// its callsign alone. `TU` may also stand before the next one that is called (`TU DL1AA 5NN 15`): after it only the end of the transmission
    /// (`ended`) or a word like `TEST` says that the callsign is the own one.
    fn signs(&self, call: &str, ended: bool) -> bool {
        let runs = |w: &str| matches!(w, "CQ" | "TEST" | "QRZ" | "WW");
        let words = self.words.iter().map(|(w, _)| w.as_str());
        let words: Vec<&str> = words
            .chain(
                [self.open_word.as_str()]
                    .into_iter()
                    .filter(|w| !w.is_empty()),
            )
            .collect();
        (1..words.len()).any(|i| {
            let next = words[i..].iter().find(|w| **w != call);
            let signed = next.map_or(ended, |w| runs(w) || matches!(*w, "UP" | "DN" | "QSX"));
            words[i] == call && (runs(words[i - 1]) || words[i - 1] == "TU" && signed)
        })
    }
}

/// Whether `text` is a callsign that lacks its start (`1QRZ` of `K1QRZ`, `5QTH`): its only digit comes first, which no callsign has. So read when
/// the reception begins inside it. A doubtful letter inside may be the other digit (`9A?AA`).
pub(crate) fn cut_call(text: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    let doubt = text.trim_end_matches('?').contains(['?', '/']);
    text.starts_with(digit) && !doubt && text.matches(digit).count() == 1
}

/// What the board keeps of one channel. It reads its text again when the second opinion has judged it ([`Reread`], T67.16).
#[derive(Clone, Debug)]
struct Station {
    /// The channel gives RTTY text.
    rtty: bool,
    freq_hz: f64,
    closed_at_s: Option<f64>,
    /// The dial of the radio was turned since it closed.
    turned: bool,
    wpm: Option<f32>,
    /// The last speed there was ([`RadarRow::last_wpm`]).
    last_wpm: Option<f32>,
    snr_db: Option<f32>,
    last_read_s: Option<f64>,
    opened_s: f64,
    tail: VecDeque<char>,
    unsure: VecDeque<bool>,
    call: Option<(u32, RadarCall, f64)>,
    /// The readings of callsigns the tracker offered on the channel, each with the number of its candidate (newest last, at most
    /// [`KNOWN_CALLS`]): what the row says of the uncertainty of the leading station the sender rule names.
    known: VecDeque<(u32, RadarCall)>,
    /// The callsign the row had before the newest transmission, and the time of the first character of that one.
    call_before: Option<String>,
    sends_since: f64,
    /// That transmission was seen to end ([`RadarBoard::over_ended`]).
    paused: bool,
    /// The words of the channel read by the rule of the exchange card (`crate::sender`): the leading station of the row comes from it
    /// (T57.5), the same as on the card.
    exch: ExchangeTracker,
    fsm: QsoFsm,
    /// When the dial was turned fast ([`crate::turns`]).
    turns: FastTurns,
    tracker: OverTracker,
    over: Over,
    phase: Option<RadarPhase>,
    /// The key silence the engine reported at the last status (seconds) and the stream time of that status; `None` for a channel without
    /// a key mask (the classic decoder) or before the first key-down (T57.1).
    key: Option<(f64, f64)>,
    /// The CQ transmissions in a row before the newest one (the newest is added in the row).
    cq_run: u32,
    /// The events noted for the row (oldest first) and the key of the last one: the start of its transmission and its kind.
    events: VecDeque<RadarEvent>,
    last_event: Option<(u64, PhaseKind)>,
    /// The callsign at the tone ([`RadarBoard::tone_calls`]), now or the last one.
    tone_call: Option<ToldCall>,
    /// The number of the row ([`AtTone::SoFar`]).
    row: u64,
    /// The stream time of the last [`Step::Time`].
    now_s: f64,
}

/// What a station is told besides its text.
#[derive(Clone, Debug)]
enum RowTold {
    /// The format of the exchange and the callsign of the operator ([`RadarBoard::configure`]).
    Configure(ExchangeFormat, String),
    /// Its channel opened at this tone, where the station with these callsigns was before.
    Opened(f64, Option<Box<Names>>),
    /// The status of its channel ([`RadarBoard::on_status`]) and the stream time of that.
    Status {
        channel: u32,
        freq_hz: f64,
        wpm: Option<f32>,
        snr_db: Option<f32>,
        silence_s: Option<f64>,
        at_s: f64,
    },
    /// The band moved by so many Hz.
    Moved(f64),
    /// The dial of the radio moved the tones by so many Hz, read at that stream time.
    Turned(f64, f64),
    /// The dial was turned since the channel closed.
    TurnedAway,
    /// The channel closed at that stream time; the board knows of this one.
    Closed(u32, f64, f64),
}

/// The callsigns of a station: they go on with its tone.
#[derive(Clone, Debug)]
struct Names {
    call: Option<(u32, RadarCall, f64)>,
    known: VecDeque<(u32, RadarCall)>,
    exch: ExchangeTracker,
}

impl Reader for Station {
    type Told = RowTold;

    fn take(&mut self, step: &Step<RowTold>) {
        match step {
            Step::Char(channel, ch) => self.read(*channel, ch),
            Step::Call(c) => self.named(c),
            Step::Time(now_s) => {
                self.now_s = *now_s;
                self.tick(*now_s);
            }
            Step::Told(what) => self.told(what),
        }
        let call = RadarBoard::tone_call(self);
        ToldCall::tell(&mut self.tone_call, call, self.now_s);
    }
}

impl Station {
    fn told(&mut self, what: &RowTold) {
        match what {
            RowTold::Configure(format, own) => {
                self.fsm.set_format(format.clone());
                self.fsm.set_own_call(own);
                self.exch.set_format(format.clone());
                self.exch.set_own_call(own);
                self.phase = None;
            }
            RowTold::Opened(freq_hz, names) => {
                self.freq_hz = *freq_hz;
                self.closed_at_s = None;
                if let Some(n) = names.as_deref().cloned() {
                    (self.call, self.known, self.exch) = (n.call, n.known, n.exch);
                }
            }
            RowTold::Status {
                channel,
                freq_hz,
                wpm,
                snr_db,
                silence_s,
                at_s,
            } => {
                self.freq_hz = *freq_hz;
                // an RTTY channel has no speed in WPM whatever the engine reports
                self.wpm = if self.rtty { None } else { *wpm };
                self.last_wpm = self.wpm.or(self.last_wpm);
                self.snr_db = *snr_db;
                self.key = silence_s.map(|x| (x, *at_s));
                self.fsm.set_key_silence(*channel, *silence_s);
                self.exch.set_key_silence(*channel, *silence_s);
            }
            RowTold::Moved(delta_hz) => self.freq_hz += delta_hz,
            RowTold::Turned(delta_hz, at_s) => {
                if self.turns.note(*delta_hz, *at_s) {
                    self.settle_call(RadarBoard::leading_call(self));
                }
                self.exch.note_turn(*delta_hz, *at_s);
                self.fsm.note_turn(*delta_hz, *at_s);
            }
            RowTold::TurnedAway => self.turned = true,
            RowTold::Closed(channel, time_s, now_s) => {
                self.fsm.end_channel(*channel);
                self.exch.end_channel(*channel);
                self.over.close_word();
                self.paused = true;
                self.closed_at_s = Some(*time_s);
                self.phase = RadarBoard::phase_of(self, *now_s);
            }
        }
    }

    /// One decoded character ([`RadarBoard::on_char`]).
    fn read(&mut self, channel: u32, ch: &DecodedChar) {
        let st = self;
        st.fsm.push(channel, ch);
        st.exch.push(channel, ch);
        let is_space = ch.token == SPACE;
        if ch.line_break {
            st.tracker.line_break(ch.time_s);
            // an RTTY line break ends the line: its words are read
            if st.rtty {
                st.over.close_word();
                st.over.ended = true;
            }
            return;
        }
        if is_space {
            st.over.close_word();
            // the words of the tail are told apart by one space (T57.5)
            if st.tail.back().is_some_and(|c| *c != ' ') {
                if st.tail.len() == TAIL_KEPT {
                    st.tail.pop_front();
                }
                st.tail.push_back(' ');
            }
            return;
        }
        if ch.is_word_cut() {
            st.over.open_word.clear();
            return;
        }
        let Some(text) = token_str(ch.token) else {
            return;
        };
        let b = st.tracker.advance(ch.time_s, ch.time_s);
        let fresh = st.over.words.is_empty() && st.over.open_word.is_empty();
        // a transmission ends at a pause over `PARAGRAPH_GAP_S` (not `OVER_GAP_S`): the letters of a slow hand key are further apart than 1,5 s
        // (1,75 s in `qso-gen-v2-draft` at 14 WPM), and a later marker of the same transmission wins over an earlier one
        if b.new_paragraph || st.over.ended || fresh {
            // the transmission that ends here counts for the run of CQs, or breaks it
            if !fresh {
                match RadarBoard::newest_phase(st, st.over.t_end).map(|(p, _)| p.kind) {
                    Some(PhaseKind::Cq) => st.cq_run += 1,
                    Some(_) => st.cq_run = 0,
                    None => {}
                }
            }
            st.over = Over {
                t_start: ch.time_s,
                ..Over::default()
            };
            // the tail shows the current transmission only (T57.5)
            st.tail.clear();
        }
        if st.paused {
            st.call_before = RadarBoard::leading_reading(st).map(|c| c.text);
            st.sends_since = ch.time_s;
            st.paused = false;
        }
        st.over.t_end = ch.time_s;
        st.over.open_word.push_str(text);
        st.last_read_s = Some(ch.time_s);
        for c in text.chars() {
            if st.tail.len() == TAIL_KEPT {
                st.tail.pop_front();
            }
            st.tail.push_back(c);
        }
        if st.unsure.len() == DOUBT_WINDOW {
            st.unsure.pop_front();
        }
        st.unsure
            .push_back(ch.confidence < UNREADABLE_BELOW || text == "?");
        // the phase and the age move together (T57.2): the phase of a new transmission must not wait for the next status while the age
        // of the row is already the age of its new character
        st.phase = RadarBoard::phase_of(st, ch.time_s);
    }

    /// The words that ended are read, and the phase is worked out again ([`RadarBoard::tick`]).
    fn tick(&mut self, now: f64) {
        self.fsm.tick(now);
        self.exch.tick(now);
        self.paused |= RadarBoard::over_ended(self, now);
        // the row reads only the run station of the tracker: the finished exchanges are not kept (memory of a long contest)
        self.exch.keep_history(0);
        self.phase = RadarBoard::phase_of(self, now);
        // the event log (M66, T66.5): the phase of a transmission is noted once, the first time the rule gives it
        if let Some(p) = &self.phase {
            let key = (self.over.t_start.to_bits(), p.kind);
            if self.last_event != Some(key) {
                self.last_event = Some(key);
                self.events.push_back(RadarEvent {
                    kind: p.kind,
                    t: p.t_end,
                    supposition: p.kind.is_supposition(),
                    quote: p.quote.clone(),
                });
                while self.events.len() > EVENTS_MAX {
                    self.events.pop_front();
                }
            }
        }
    }

    /// A callsign candidate of the tracker ([`RadarBoard::on_call`]).
    fn named(&mut self, c: &CallCandidate) {
        let unknown = c.text.chars().filter(|&x| x == '?').count();
        if unknown > 2 || 3 * unknown > c.text.chars().count() {
            return;
        }
        let call = RadarCall {
            text: c.text.clone(),
            uncertain: unknown > 0 || c.seen < 2 || c.agree < c.seen,
            in_book: c.status == crate::calltracker::CallStatus::Exact,
        };
        // read just before the band went by: it can be a callsign that was called
        if self.turns.cuts(c.t_last) {
            let lead = RadarBoard::leading_reading(self);
            if lead.is_some_and(|l| !crate::sender::same_station(&l.text, &call.text)) {
                return;
            }
        }
        if let Some(i) = self.known.iter().position(|(_, k)| k.text == call.text) {
            self.known.remove(i);
        }
        if self.known.len() == KNOWN_CALLS {
            self.known.pop_front();
        }
        self.known.push_back((c.id, call.clone()));
        let newer = self
            .call
            .as_ref()
            .is_none_or(|(id, _, t)| *id == c.id || c.t_last >= *t);
        if newer {
            if c.t_last < self.sends_since && !self.exch.only_called(&call.text) {
                // offered late: it was read before the transmission that goes on
                self.call_before = Some(call.text.clone());
            }
            self.call = Some((c.id, call, c.t_last));
        }
    }

    /// The band goes by, and the report after the callsign that was sent last may not be heard: a callsign that does not name the row now, because
    /// it can be one that was called, does not name it later either.
    fn settle_call(&mut self, lead: Option<RadarCall>) {
        let named = |c: &RadarCall| {
            let lead = lead.as_ref();
            lead.is_some_and(|l| crate::sender::same_station(&l.text, &c.text))
        };
        self.known.retain(|(_, c)| named(c));
        let newest = self.known.back().cloned();
        if self.call.as_ref().is_some_and(|(_, c, _)| !named(c)) {
            let t = self.sends_since;
            self.call = newest.map(|(id, c)| (id, c, t));
        }
    }

    /// The callsigns that may name the row, the best first: the newest candidate, then the others from the newest on, each only as it was read
    /// last. None that the stations of the channel only called ([`ExchangeTracker::only_called`]).
    fn own_calls(&self) -> impl Iterator<Item = &RadarCall> {
        let read_again = |i: usize, id: u32| self.known.iter().skip(i + 1).any(|k| k.0 == id);
        let known = self.known.iter().enumerate().rev();
        let known = known.filter(move |(i, (id, _))| !read_again(*i, *id));
        let newest = self.call.as_ref().map(|(_, call, _)| call);
        newest
            .into_iter()
            .chain(known.map(|(_, (_, call))| call))
            .filter(|call| !self.exch.only_called(&call.text))
    }
}

/// The board of the stations of the received slice.
#[derive(Clone, Debug)]
pub struct RadarBoard {
    format: ExchangeFormat,
    own_call: String,
    rtty: Option<RttyParams>,
    stations: BTreeMap<u32, Reread<Station>>,
    /// How many rows there were ([`AtTone::SoFar`]).
    rows: u64,
    /// The named stations that the dial of the radio took away ([`RadarBoard::next_station`], [`RadarBoard::turn_dial`]): they are in no row, and one
    /// that comes back to its tone gives its callsign to the row there.
    aside: Vec<Reread<Station>>,
    /// When the dial was turned fast ([`crate::turns`]).
    turns: FastTurns,
    now_s: f64,
    epoch: u32,
    /// The newest epoch so far: the one of now is an older one after [`RadarBoard::take_back`].
    last_epoch: u32,
    /// How far the tones have moved, Hz.
    moved_hz: f64,
    /// The forecast of the end of a QSO (T50.5) is worked out (a setting, off by default; never for RTTY).
    forecast_on: bool,
    forecast: crate::forecast::ForecastBoard,
    max_rows: usize,
}

/// What the display says of a standing forecast of the end of a QSO (T50.5): the whole seconds to the early and to the late end of the
/// interval, "a probable end in `from_s`-`to_s` s". It is a supposition drawn from the earlier cycles of the channel, never a fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ForecastView {
    /// The channel it is for.
    pub channel: u32,
    /// Seconds to the early end (rounded down).
    pub from_s: u32,
    /// Seconds to the late end (rounded up, at least 1).
    pub to_s: u32,
    /// The earlier cycles of the channel it is drawn from.
    pub cycles: u32,
}

impl Default for RadarBoard {
    fn default() -> Self {
        RadarBoard::new()
    }
}

/// Whether `w` asks the other station to repeat: `AGN`, `?`, `NR?`, `CALL?`, `QRZ?`, `RPT` and their forms with a question mark.
fn is_repeat_word(w: &str) -> bool {
    matches!(
        w,
        "AGN" | "AGN?" | "?" | "NR?" | "CALL?" | "QRZ?" | "RPT" | "RPT?" | "<AS>?"
    )
}

/// Whether `w` is a word that closes a QSO: `TU`, `73`, `SK`, `<SK>`.
fn is_closing_word(w: &str) -> bool {
    matches!(w, "TU" | "73" | "SK" | "<SK>" | "TU73")
}

/// The last of `words` that have at most `n` characters together, with the spaces between them; of a last word longer than that its last `n`.
fn last_words(words: &[&str], n: usize) -> String {
    let mut out = String::new();
    for w in words.iter().rev() {
        let taken = if out.is_empty() {
            0
        } else {
            out.chars().count() + 1
        };
        let long = w.chars().count();
        if taken == 0 {
            out = w.chars().skip(long.saturating_sub(n)).collect();
        } else if taken + long <= n {
            out = format!("{w} {out}");
        } else {
            break;
        }
    }
    out
}

/// The tail of a row from the characters kept of its text (at most [`TAIL_KEPT`]).
fn tail_text(kept: &VecDeque<char>) -> String {
    let text: String = kept.iter().collect();
    last_words(&text.split_whitespace().collect::<Vec<_>>(), TAIL_CHARS)
}

impl RadarBoard {
    /// An empty board (the format of the exchange is any RST, the callsign of the operator unknown).
    pub fn new() -> Self {
        RadarBoard {
            format: ExchangeFormat::RstAny,
            own_call: String::new(),
            rtty: None,
            stations: BTreeMap::new(),
            rows: 0,
            aside: Vec::new(),
            turns: FastTurns::default(),
            now_s: 0.0,
            epoch: 0,
            last_epoch: 0,
            moved_hz: 0.0,
            forecast_on: false,
            forecast: crate::forecast::ForecastBoard::new(),
            max_rows: MAX_ROWS,
        }
    }

    /// The format of the exchange and the callsign of the operator the automata of the rows read with. A change of the format starts the
    /// automata over; the rows stay.
    pub fn configure(&mut self, format: ExchangeFormat, own_call: &str) {
        let own = own_call.trim().to_uppercase();
        if format != self.format || own != self.own_call {
            self.format = format.clone();
            self.own_call = own.clone();
            let told = RowTold::Configure(format, own);
            self.tell_all(&told);
        }
    }

    /// Tells every station the same, those aside too.
    fn tell_all(&mut self, what: &RowTold) {
        for s in self.stations.values_mut().chain(&mut self.aside) {
            s.take(Step::Told(what.clone()), false);
        }
    }

    /// The RTTY receiver the rows are signals of (`None`: CW). A change starts the board over (the channels of the other receiver are gone).
    pub fn set_rtty(&mut self, rtty: Option<RttyParams>) {
        if rtty != self.rtty {
            self.rtty = rtty;
            self.reset();
        }
    }

    /// The RTTY receiver of the rows, if any.
    pub fn rtty(&self) -> Option<RttyParams> {
        self.rtty
    }

    /// The number of the epoch: it rises at every [`RadarBoard::reset`]; a row of an older epoch is not in the list any more.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// Forgets every row: a clear, a retune, a new session. Nothing of an old row (its text, its callsign) goes to a new one.
    pub fn reset(&mut self) {
        self.stations.clear();
        self.aside.clear();
        self.forecast.reset();
        self.last_epoch = self.last_epoch.wrapping_add(1);
        self.epoch = self.last_epoch;
    }

    /// Takes back the one [`RadarBoard::reset`] since `old` was the board (the undo of a Clear): its rows are there again in its epoch, at their tones of
    /// now, and those of the channels that opened since stay. A row that has read another callsign since then stays as well. `late` is the final text that came
    /// since then for what was sent before. The caller closes the
    /// channels that closed in between ([`RadarBoard::on_closed`]). `false`, and nothing changes, when the board began anew in between for another reason (another tone, another
    /// place, a stop): the rows from before are of stations that are not heard.
    pub fn take_back(
        &mut self,
        old: RadarBoard,
        late: &[crate::reread::FinalText],
        band: std::ops::RangeInclusive<f64>,
    ) -> bool {
        if self.last_epoch != old.last_epoch.wrapping_add(1) || self.rtty != old.rtty {
            return false;
        }
        let since = std::mem::replace(self, old);
        for x in late {
            self.final_text(x.channel, x.t, &x.chars, &x.calls);
        }
        self.last_epoch = since.last_epoch;
        self.configure(since.format, &since.own_call);
        self.set_forecast(since.forecast_on);
        self.max_rows = since.max_rows;
        self.rows = self.rows.max(since.rows);
        self.turns = since.turns;
        self.now_s = self.now_s.max(since.now_s);
        let moved_hz = since.moved_hz - self.moved_hz;
        if moved_hz != 0.0 {
            self.shift_freqs(moved_hz, band);
        }
        for (channel, s) in since.stations {
            let of = |s: &Station| Self::leading_call(s).map(|c| c.text);
            let before = self.stations.get(&channel).map(|b| of(b));
            // another callsign than before is another station; the same one, or none yet, is the row from before
            if before.is_none_or(|b| of(&s).is_some_and(|n| b.as_deref() != Some(n.as_str()))) {
                self.stations.insert(channel, s);
            }
        }
        self.prune();
        true
    }

    /// The dial of the radio brought another station to the one tone that is listened to (T39.36): the list begins anew as after
    /// [`RadarBoard::reset`], but the callsigns go on with their tones, for the dial can come back.
    pub fn next_station(&mut self) {
        let mut aside = std::mem::take(&mut self.aside);
        aside.extend(std::mem::take(&mut self.stations).into_values());
        self.reset();
        self.aside = aside;
        self.prune_aside();
    }

    /// Keeps the named stations that closed not longer than [`CLOSED_KEEP_S`] ago.
    fn prune_aside(&mut self) {
        let now = self.now_s;
        self.aside.retain(|s| {
            let named = s.call.is_some() || s.exch.area_run_call().is_some();
            named && s.closed_at_s.is_some_and(|t| now - t <= CLOSED_KEEP_S)
        });
    }

    /// The most rows kept, [`MAX_ROWS`] unless set: a listener to a whole band that shows no list needs all its channels (FUNC2.6).
    pub fn set_max_rows(&mut self, n: usize) {
        self.max_rows = n.max(1);
    }

    /// Switches the forecast of the end of a QSO (T50.5; off by default). Off, nothing is worked out and the rows are what they were.
    pub fn set_forecast(&mut self, on: bool) {
        if on != self.forecast_on {
            self.forecast_on = on;
            self.forecast.reset();
        }
    }

    /// The forecasts that stand at stream time `now_s` (empty when the setting is off, for RTTY, and for a forecast whose interval has
    /// passed), in the order of the channels.
    pub fn forecast_view(&self, now_s: f64) -> Vec<ForecastView> {
        self.forecast_aged(now_s, &|_, _| 0.0)
    }

    /// [`RadarBoard::forecast_view`] of a receiver that was away (`more` as in [`RadarBoard::rows_aged`]).
    pub fn forecast_aged(&self, now_s: f64, more: &dyn Fn(f64, f64) -> f64) -> Vec<ForecastView> {
        if !self.forecast_on || self.rtty.is_some() {
            return Vec::new();
        }
        let now = now_s.max(self.now_s);
        self.stations
            .keys()
            .filter_map(|&channel| {
                let f = self.forecast.forecast(channel)?;
                let (lo, hi) = f.remaining(now + more(f.issued_s, now));
                (hi > 0.0).then(|| ForecastView {
                    channel,
                    from_s: lo.floor() as u32,
                    to_s: (hi.ceil() as u32).max(1),
                    cycles: f.cycles,
                })
            })
            .collect()
    }

    fn source(&self) -> TextSource {
        if self.rtty.is_some() {
            TextSource::Rtty
        } else {
            TextSource::Cw
        }
    }

    fn station(&mut self, channel: u32, freq_hz: f64) -> &mut Reread<Station> {
        let (format, own, source) = (self.format.clone(), self.own_call.clone(), self.source());
        let (now, turns) = (self.now_s, self.turns.clone());
        let rows = &mut self.rows;
        self.stations.entry(channel).or_insert_with(|| {
            *rows += 1;
            let mut fsm = QsoFsm::new(format.clone(), &own);
            fsm.set_source(source);
            fsm.set_turns(turns.clone());
            Reread::new(Station {
                rtty: source == TextSource::Rtty,
                freq_hz,
                closed_at_s: None,
                turned: false,
                wpm: None,
                last_wpm: None,
                snr_db: None,
                last_read_s: None,
                opened_s: now,
                tail: VecDeque::new(),
                unsure: VecDeque::new(),
                call: None,
                known: VecDeque::new(),
                call_before: None,
                sends_since: 0.0,
                paused: true,
                exch: {
                    let mut x = ExchangeTracker::new(format);
                    x.set_own_call(&own);
                    x.set_turns(turns.clone());
                    x
                },
                fsm,
                turns,
                tracker: OverTracker::new(),
                over: Over::default(),
                phase: None,
                key: None,
                cq_run: 0,
                events: VecDeque::new(),
                last_event: None,
                tone_call: None,
                row: *rows,
                now_s: now,
            })
        })
    }

    /// A channel opened at `time_s` on `freq_hz`. At the tone of a station that the dial took away its row has the callsign of that one.
    pub fn on_opened(&mut self, channel: u32, freq_hz: f64, time_s: f64) {
        self.now_s = self.now_s.max(time_s);
        self.prune_aside();
        let back = self.back_at(freq_hz);
        let names = back.map(|b| {
            Box::new(Names {
                call: b.call.clone(),
                known: b.known.clone(),
                exch: b.exch.clone(),
            })
        });
        let opened = Step::Told(RowTold::Opened(freq_hz, names));
        self.station(channel, freq_hz).take(opened, false);
        self.prune();
    }

    /// Takes the station out of those aside whose tone is nearest to `freq_hz`, within [`REOPEN_HZ`].
    fn back_at(&mut self, freq_hz: f64) -> Option<Reread<Station>> {
        let far = |s: &Station| (s.freq_hz - freq_hz).abs();
        let near = self.aside.iter().enumerate();
        let near = near.filter(|(_, s)| far(s) <= REOPEN_HZ);
        // of two at one tone the one that was heard last
        let last = |s: &Station| s.closed_at_s.unwrap_or(f64::MIN);
        if let Some((i, _)) = near.max_by(|a, b| last(a.1).total_cmp(&last(b.1))) {
            return Some(self.aside.swap_remove(i));
        }
        // or its row is still there, closed when the dial was turned
        let rows = self.stations.iter();
        let rows = rows.filter(|(_, s)| s.turned && s.closed_at_s.is_some() && far(s) <= REOPEN_HZ);
        let id = *rows.max_by(|a, b| last(a.1).total_cmp(&last(b.1)))?.0;
        self.stations.remove(&id)
    }

    /// The whole spectrum moved by `delta_hz` (the radio was tuned): the rows move with it. One of a closed channel whose tone is outside `band` now
    /// goes, for its station cannot be heard; its callsign is known on, for the radio can come back.
    pub fn shift_freqs(&mut self, delta_hz: f64, band: std::ops::RangeInclusive<f64>) {
        if !delta_hz.is_finite() {
            return;
        }
        self.moved_hz += delta_hz;
        self.tell_all(&RowTold::Moved(delta_hz));
        for (channel, s) in std::mem::take(&mut self.stations) {
            if s.closed_at_s.is_none() || band.contains(&s.freq_hz) {
                self.stations.insert(channel, s);
            } else {
                self.aside.push(s);
            }
        }
        self.prune_aside();
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at the stream time `at_s` (the event `DialTurned` of the engine): the rows move as with
    /// [`RadarBoard::shift_freqs`], and what is read of the sound around a fast turn names nobody ([`crate::turns`]).
    pub fn turn_dial(&mut self, delta_hz: f64, at_s: f64, band: std::ops::RangeInclusive<f64>) {
        self.turns.note(delta_hz, at_s);
        self.tell_all(&RowTold::Turned(delta_hz, at_s));
        self.shift_freqs(delta_hz, band);
        // a station that comes back to a closed row opens another channel
        let closed = self.stations.values_mut();
        closed
            .filter(|s| s.closed_at_s.is_some())
            .for_each(|s| s.take(Step::Told(RowTold::TurnedAway), false));
    }

    /// One decoded character of `channel` (not one the operator transmitted himself).
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) {
        self.hear(channel, ch, false);
    }

    /// [`RadarBoard::on_char`] for a character that `waits` for the second opinion: the row shows it until [`RadarBoard::final_text`] brings the judged text.
    pub fn hear(&mut self, channel: u32, ch: &DecodedChar, waits: bool) {
        self.now_s = self.now_s.max(ch.time_s);
        let freq = self.stations.get(&channel).map_or(0.0, |s| s.freq_hz);
        let s = self.station(channel, freq);
        s.take(Step::Char(channel, ch.clone()), waits);
    }

    /// The second opinion has judged the text of `channel` up to `t`: `chars` is its final text since the last time, `calls` the callsigns read from it. The
    /// row says now what it would say had it read that from the beginning.
    pub fn final_text(
        &mut self,
        channel: u32,
        t: f64,
        chars: &[DecodedChar],
        calls: &[CallCandidate],
    ) {
        if let Some(s) = self.stations.get_mut(&channel) {
            s.judged(channel, t, chars, calls);
            // the channel may close right after it, and the cards take the callsign at its tone before that ([`RadarBoard::tone_calls`])
            s.read_again();
        }
    }

    /// The status of the engine (every 0.5 s of stream time): `items` are the open channels with their `(channel, pitch, speed, level,
    /// key silence)`. Words that ended are read and the phases are worked out again.
    pub fn on_status(
        &mut self,
        stream_time_s: f64,
        items: impl IntoIterator<Item = (u32, f64, Option<f32>, Option<f32>, Option<f64>)>,
    ) {
        self.now_s = self.now_s.max(stream_time_s);
        for (channel, freq_hz, wpm, snr_db, silence_s) in items {
            let status = RowTold::Status {
                channel,
                freq_hz,
                wpm,
                snr_db,
                silence_s,
                at_s: stream_time_s,
            };
            let s = self.station(channel, freq_hz);
            s.take(Step::Told(status), false);
        }
        self.tick(stream_time_s);
    }

    /// Stream time advanced to `now_s`: the automata read the words that ended, the phases are worked out again, the list is pruned.
    pub fn tick(&mut self, now_s: f64) {
        self.now_s = self.now_s.max(now_s);
        let now = self.now_s;
        for s in self.stations.values_mut() {
            s.take(Step::Time(now), false);
        }
        // the forecast of the end of a QSO reads the phases that were just worked out (CW only)
        if self.forecast_on && self.rtty.is_none() {
            for (channel, s) in &self.stations {
                self.forecast
                    .observe(*channel, now, Self::forecast_phase(s, now).as_ref(), s.wpm);
            }
        }
        self.prune();
    }

    /// A callsign candidate of the tracker; it goes to the row of its channel. A row with a newer reading of the same callsign number
    /// takes the better one (more words heard).
    pub fn on_call(&mut self, c: &CallCandidate) {
        self.on_candidate(c, false);
    }

    /// [`RadarBoard::on_call`] for a callsign that `waits` for the second opinion.
    pub fn on_candidate(&mut self, c: &CallCandidate, waits: bool) {
        if let Some(s) = self.stations.get_mut(&c.channel) {
            let mut c = c.clone();
            if waits {
                // the candidates of the first reading and those of the final text are numbered each from 0
                c.id = u32::MAX - c.id;
            }
            s.take(Step::Call(Box::new(c)), waits);
        }
    }

    /// A channel closed at `time_s`: its last word is read; its row stays [`CLOSED_KEEP_S`] seconds.
    pub fn on_closed(&mut self, channel: u32, time_s: f64) {
        self.now_s = self.now_s.max(time_s);
        if let Some(s) = self.stations.get_mut(&channel) {
            s.close(channel);
            let closed = RowTold::Closed(channel, time_s, self.now_s);
            s.take(Step::Told(closed), false);
        }
        self.forecast.on_closed(channel, time_s);
        self.prune();
    }

    /// Drops the rows that are too old, then the oldest rows beyond the most kept.
    fn prune(&mut self) {
        let now = self.now_s;
        self.stations.retain(|_, s| {
            let age = now - s.last_read_s.unwrap_or(s.opened_s);
            let closed_out = s.closed_at_s.is_some_and(|t| now - t > CLOSED_KEEP_S);
            age <= OLD_S && !closed_out
        });
        while self.stations.len() > self.max_rows {
            let oldest = self
                .stations
                .iter()
                .min_by(|a, b| {
                    let ka = a.1.last_read_s.unwrap_or(a.1.opened_s);
                    let kb = b.1.last_read_s.unwrap_or(b.1.opened_s);
                    ka.total_cmp(&kb)
                })
                .map(|(c, _)| *c);
            match oldest {
                Some(c) => self.stations.remove(&c),
                None => break,
            };
        }
    }

    /// The phase of the newest transmission of a station at `now_s`, or `None` when nothing is sure enough. A probable end goes out with the first word of the
    /// next contact ([`RadarBoard::next_begins`]): a caller answers within the pause that ends a transmission.
    fn phase_of(s: &Station, now_s: f64) -> Option<RadarPhase> {
        RadarBoard::newest_phase(s, now_s)
            .filter(|(p, at)| {
                p.kind != PhaseKind::Closing || RadarBoard::next_begins(s, *at).is_none()
            })
            .map(|(p, _)| p)
    }

    /// The phase the forecast of the end of a contact reads: that of the row, and a closing cut short by the next contact as one that is over, with the end of its
    /// own last word. (A closing that went because the text was read again is none.)
    fn forecast_phase(s: &Station, now_s: f64) -> Option<RadarPhase> {
        s.phase.clone().or_else(|| {
            let (p, at) = RadarBoard::newest_phase(s, now_s)?;
            let end = RadarBoard::next_begins(s, at).filter(|_| p.kind == PhaseKind::Closing)?;
            Some(RadarPhase {
                t_end: end,
                ongoing: false,
                ..p
            })
        })
    }

    /// The end of the closing in the newest transmission of `s`, when it goes on into another contact after the closing word that ended at `closed_s`: with a report, or with a callsign that
    /// is neither that of the station nor one that was heard in the contact before it. (A `CQ` is a phase of its own.) A callsign counts when it is whole.
    fn next_begins(s: &Station, closed_s: f64) -> Option<f64> {
        let card: CardState = s.fsm.state();
        // the contact that ends here; a caller one letter off a station of an earlier contact is another station
        let ended = std::iter::once(&card.caller)
            .chain(card.previous.iter())
            .filter(|a| a.t_last > 0.0 && a.t_last <= closed_s)
            .max_by(|a, b| a.t_last.total_cmp(&b.t_last));
        let mut known: Vec<&str> = Vec::new();
        for a in std::iter::once(&card.run).chain(ended) {
            if let AreaCall::Known { call, .. } = &a.call {
                known.push(call);
            }
            known.extend(a.to.as_deref());
        }
        let before = s.over.words.iter().filter(|(_, t)| *t <= closed_s);
        let heard: Vec<&str> = before.map(|(w, _)| without_portable_suffix(w)).collect();
        let other = |w: &str| {
            let call = classify(w) == WordKind::Call;
            let same = known.iter().any(|k| crate::sender::is_operator_call(k, w));
            call && !same && !heard.contains(&without_portable_suffix(w))
        };
        let mut end = closed_s;
        for (w, t) in s.over.words.iter().filter(|(_, t)| *t > closed_s) {
            if is_report(w) || other(w) {
                return Some(end);
            }
            end = *t;
        }
        is_report(&s.over.open_word).then_some(end)
    }

    /// What [`RadarBoard::phase_of`] reads: the newest marker of the transmission as a phase, and the time of that marker.
    fn newest_phase(s: &Station, now_s: f64) -> Option<(RadarPhase, f64)> {
        let over = &s.over;
        let mut words: Vec<(String, f64)> = over.words.iter().cloned().collect();
        if !over.open_word.is_empty() {
            words.push((over.open_word.clone(), over.t_end));
        }
        if words.is_empty() {
            return None;
        }
        let card: CardState = s.fsm.state();
        let strong_run =
            matches!(&card.run.call, AreaCall::Known { evidence, .. } if evidence.is_strong());
        // the markers of the transmission, each with the time of its last character
        let mut best: Option<(f64, PhaseKind, PhaseSource)> = None;
        let mut put = |t: f64, kind: PhaseKind, source: PhaseSource| {
            let better = match &best {
                None => true,
                Some((bt, bk, _)) => {
                    t > *bt + TIE_S
                        || ((t - *bt).abs() <= TIE_S
                            && kind == PhaseKind::Exchange
                            && *bk != PhaseKind::Exchange)
                }
            };
            if better {
                best = Some((t, kind, source));
            }
        };
        for (w, t) in &words {
            if w == "CQ" {
                put(*t, PhaseKind::Cq, PhaseSource::Words);
            } else if is_repeat_word(w) {
                put(*t, PhaseKind::Repeat, PhaseSource::Words);
            } else if is_closing_word(w) && strong_run {
                put(*t, PhaseKind::Closing, PhaseSource::WordsAndStation);
            }
        }
        let in_over = |a: &AreaView| {
            a.report.is_some()
                && a.t_last >= over.t_start - EXCHANGE_SLACK_S
                && a.t_start <= over.t_end + EXCHANGE_SLACK_S
        };
        for a in [&card.run, &card.caller]
            .into_iter()
            .chain(card.previous.iter())
        {
            if in_over(a) {
                put(a.t_last, PhaseKind::Exchange, PhaseSource::Automaton);
            }
        }
        let (at, kind, source) = best?;
        let text: Vec<&str> = words.iter().map(|(w, _)| w.as_str()).collect();
        let ongoing = Self::transmitting(s, now_s);
        let phase = RadarPhase {
            kind,
            source,
            t_end: over.t_end,
            ongoing,
            quote: last_words(&text, TAIL_CHARS),
        };
        Some((phase, at))
    }

    /// Whether the newest transmission of `s` is still going on at `now_s`: its last character is not older than [`OVER_GAP_S`], or
    /// the key of the channel is not silent for [`KEY_ACTIVE_S`] yet (the key silence of the last status, run on to `now_s`) and the
    /// last character is not older than [`PARAGRAPH_GAP_S`] (a key mask that stays down in noise must not hold a row open). A long letter
    /// (`1`, `2`, `5`) or the delay of the decoder makes the gap between two characters longer than [`OVER_GAP_S`] while the station
    /// keys (T57.1); the key silence says so. An RTTY line that ended is never going on.
    fn transmitting(s: &Station, now_s: f64) -> bool {
        if s.over.ended {
            return false;
        }
        let gap = now_s - s.over.t_end;
        if gap <= OVER_GAP_S {
            return true;
        }
        let key_active = s
            .key
            .is_some_and(|(sil, at)| sil + (now_s - at).max(0.0) < KEY_ACTIVE_S);
        key_active && gap <= PARAGRAPH_GAP_S
    }

    /// Whether the newest transmission of `s` is over at `now_s`, so that a callsign at its end was not called (no report follows it). Without a key
    /// mask (the classic decoder) only a pause over [`PARAGRAPH_GAP_S`] says so: a letter has the time of its start and arrives after its end, so
    /// between two words of a station slower than 21 WPM there are more than [`OVER_GAP_S`] without a letter.
    fn over_ended(s: &Station, now_s: f64) -> bool {
        let long = s.key.is_some() || s.over.ended || now_s - s.over.t_end > PARAGRAPH_GAP_S;
        long && !Self::transmitting(s, now_s)
    }

    /// The callsigns of the open channels, from the oldest one on, without those that have a `?`. For the cards ([`crate::qso::QsoBank::set_tone_calls`]).
    pub fn tone_calls(&self) -> Vec<(u32, AtTone)> {
        let open = self
            .stations
            .iter()
            .filter(|(_, s)| s.closed_at_s.is_none());
        open.filter_map(|(id, s)| match s.awaits(*id) {
            true => {
                let (row, told) = (Some(s.row), s.tone_call.clone());
                Some((*id, AtTone::SoFar { row, told }))
            }
            false => Self::tone_call(s).map(|call| (*id, AtTone::Now(call))),
        })
        .collect()
    }

    /// The callsign at the tone of `s` as it is now.
    fn tone_call(s: &Station) -> Option<ToneCall> {
        let call = Self::leading_call(s).filter(|c| !c.text.contains('?'))?;
        let named = s.exch.area_run_call().or(s.exch.signed()).is_some();
        Some(ToneCall {
            signed: named || s.over.signs(&call.text, s.paused),
            text: call.text,
            uncertain: call.uncertain,
        })
    }

    /// The leading station of a row (T57.5): the station the rule of the exchange card names as the one that runs (the same text as the
    /// card's run area, `sender.rs`), with the uncertainty of the tracker's reading of it when it has one; a reading nobody confirmed is
    /// uncertain. Before the rule knows it, the station that signed a transmission (`TU SP5QTH TEST`, [`ExchangeTracker::signed`]): in a run with
    /// callers that answer at once there is no pause for a long time.
    /// Where nobody is named so (no CQ heard, S&P) the newest candidate of the tracker stays, but not one that the station of
    /// the row only called: then the newest one before it, or none ([`Station::own_calls`]). The report that shows it was called comes a word
    /// later, so a callsign counts when its transmission has ended ([`RadarBoard::over_ended`]): until then the row keeps what it had before.
    ///
    /// A callsign without its start ([`cut_call`]) is not shown; the newest whole reading of it is, when there is one.
    fn leading_call(s: &Station) -> Option<RadarCall> {
        let lead = Self::leading_reading(s)?;
        if !cut_call(&lead.text) {
            return Some(lead);
        }
        let whole =
            |k: &&RadarCall| !cut_call(&k.text) && crate::sender::same_station(&k.text, &lead.text);
        s.own_calls().find(whole).cloned()
    }

    /// [`RadarBoard::leading_call`] as it was read.
    fn leading_reading(s: &Station) -> Option<RadarCall> {
        use crate::sender::same_station;
        let Some(lead) = s.exch.area_run_call().or_else(|| s.exch.signed()) else {
            let newest = s.own_calls().next()?;
            if !s.paused {
                let before = s.call_before.as_ref()?;
                if !same_station(before, &newest.text) {
                    return s
                        .own_calls()
                        .find(|c| same_station(before, &c.text))
                        .cloned();
                }
            }
            return Some(newest.clone());
        };
        let mut known = s.known.iter().rev().map(|(_, call)| call);
        let known = known
            .clone()
            .find(|k| k.text == lead)
            .or_else(|| known.find(|k| same_station(&k.text, lead)));
        Some(RadarCall {
            text: lead.to_string(),
            uncertain: known.is_none_or(|k| k.uncertain) || lead.contains('?'),
            in_book: known.is_some_and(|k| k.in_book),
        })
    }

    /// The rows of the list at stream time `now_s` (`running`: a session is receiving), ordered by pitch. A row older than [`OLD_S`] or
    /// of a channel closed longer than [`CLOSED_KEEP_S`] ago is not in it.
    pub fn rows(&self, now_s: f64, running: bool) -> Vec<RadarRow> {
        self.rows_aged(now_s, running, &|_, _| 0.0)
    }

    /// [`RadarBoard::rows`] of a receiver that was away: `more(t, now)` is what a moment `t` of the stream is older at `now` than the sound between them is
    /// long (`Ages::more` of `cw_engine::utc`). The ages, the freshness and what is left out follow it.
    pub fn rows_aged(
        &self,
        now_s: f64,
        running: bool,
        more: &dyn Fn(f64, f64) -> f64,
    ) -> Vec<RadarRow> {
        let now = now_s.max(self.now_s);
        let age_of = |t: f64| (now - t).max(0.0) + more(t, now);
        let mut out: Vec<RadarRow> = self
            .stations
            .iter()
            .filter_map(|(channel, s)| {
                let age = s.last_read_s.map(age_of);
                let basis = age.unwrap_or_else(|| age_of(s.opened_s));
                let closed_for = s.closed_at_s.map(age_of);
                if basis > OLD_S || closed_for.is_some_and(|c| c > CLOSED_KEEP_S) {
                    return None;
                }
                let freshness = if !running {
                    Freshness::Stopped
                } else if basis <= LIVE_S && closed_for.is_none() {
                    Freshness::Live
                } else if basis <= RECENT_S {
                    Freshness::Recent
                } else {
                    Freshness::Old
                };
                let rtty = self.rtty;
                let n = s.unsure.len();
                let call = Self::leading_call(s);
                let judged = |c: &RadarCall| {
                    let settled = Self::leading_call(s.settled());
                    !s.awaits(*channel) || settled.is_some_and(|x| x.text == c.text)
                };
                Some(RadarRow {
                    channel: *channel,
                    mode: if rtty.is_some() {
                        RadarMode::Rtty
                    } else {
                        RadarMode::Cw
                    },
                    freq_hz: s.freq_hz,
                    first_call: call.as_ref().is_some_and(|c| !judged(c)),
                    call,
                    last_read_s: s.last_read_s,
                    age_s: age,
                    freshness,
                    closed_for_s: closed_for,
                    wpm: if rtty.is_some() { None } else { s.wpm },
                    last_wpm: if rtty.is_some() { None } else { s.last_wpm },
                    baud: rtty.map(|p| p.baud as f32),
                    shift_hz: rtty.map(|p| p.shift_hz as f32),
                    snr_db: if rtty.is_some() { None } else { s.snr_db },
                    doubt: (n >= DOUBT_MIN).then(|| Doubt {
                        unsure: s.unsure.iter().filter(|u| **u).count() as u32,
                        of: n as u32,
                    }),
                    tail: tail_text(&s.tail),
                    phase: s.phase.clone().map(|mut p| {
                        p.ongoing = Self::transmitting(s, now + more(s.over.t_end, now));
                        p
                    }),
                    cq_count: match s.phase.as_ref().map(|p| p.kind) {
                        Some(PhaseKind::Cq) => s.cq_run + 1,
                        _ => 0,
                    },
                    events: s
                        .events
                        .iter()
                        .filter(|e| now - e.t + more(e.t, now) <= EVENT_KEEP_S)
                        .cloned()
                        .collect(),
                })
            })
            .collect();
        out.sort_by(|a, b| {
            a.freq_hz
                .total_cmp(&b.freq_hz)
                .then(a.channel.cmp(&b.channel))
        });
        out
    }

    /// The phase of the row of `channel` as the last [`RadarBoard::tick`] worked it out (for the measurement of the phases).
    pub fn phase(&self, channel: u32) -> Option<&RadarPhase> {
        self.stations.get(&channel).and_then(|s| s.phase.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn ev(kind: PhaseKind, t: f64) -> RadarEvent {
        RadarEvent {
            kind,
            t,
            supposition: kind.is_supposition(),
            quote: format!("w{t}"),
        }
    }

    #[test]
    fn a_callsign_without_its_start_is_known_by_its_only_digit() {
        for cut in ["1QRZ", "3QRP", "5QTH", "1QR?"] {
            assert!(cut_call(cut), "{cut}");
        }
        for whole in [
            "K1QRZ", "3Z9ABC", "9A1A", "4O3A", "2E0ABC", "1A0KM", "9A/K1QRZ", "?1QRZ", "9A?AA",
            "3Z?ABC",
        ] {
            assert!(!cut_call(whole), "{whole}");
        }
    }

    #[test]
    fn the_pills_are_newest_first_folded_and_skip_the_shown_phase() {
        use PhaseKind::*;
        let events = [
            ev(Cq, 1.0),
            ev(Exchange, 2.0),
            ev(Exchange, 3.0),
            ev(Closing, 4.0),
        ];
        let phase = RadarPhase {
            kind: Closing,
            source: PhaseSource::WordsAndStation,
            t_end: 4.0,
            ongoing: false,
            quote: "TU".into(),
        };
        let p = event_pills(&events, Some(&phase));
        let got: Vec<(PhaseKind, usize, &str)> = p
            .iter()
            .map(|x| (x.kind, x.count, x.quote.as_str()))
            .collect();
        assert_eq!(got, vec![(Exchange, 2, "w3"), (Cq, 1, "w1")]);
        // without a phase the newest stays; at most three pills
        let events = [
            ev(Repeat, 1.0),
            ev(Cq, 2.0),
            ev(Exchange, 3.0),
            ev(Closing, 4.0),
        ];
        let p = event_pills(&events, None);
        let kinds: Vec<PhaseKind> = p.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, vec![Closing, Exchange, Cq]);
        assert!(p[0].supposition);
        assert!(event_pills(&[], None).is_empty());
    }

    /// Feeds `text` as characters of `channel` from `t0`, `step` seconds apart, a space token for each space; returns the time after it.
    fn say(b: &mut RadarBoard, channel: u32, text: &str, t0: f64, step: f64) -> f64 {
        let mut t = t0;
        for c in text.chars() {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            b.on_char(channel, &DecodedChar::new(tok, t, 0.9));
            t += step;
        }
        b.on_char(channel, &DecodedChar::new(SPACE, t, 1.0));
        t
    }

    fn status(b: &mut RadarBoard, t: f64, items: &[(u32, f64, Option<f32>, Option<f32>)]) {
        b.on_status(t, items.iter().map(|&(c, f, w, s)| (c, f, w, s, None)));
    }

    #[test]
    fn the_rows_move_with_the_band() {
        let mut b = RadarBoard::new();
        for (channel, hz) in [(1, 500.0), (2, 700.0), (3, 3000.0)] {
            b.on_opened(channel, hz, 0.0);
            say(&mut b, channel, "CQ TEST DL5QSL TEST", 1.0, 0.1);
        }
        b.on_closed(1, 4.0);
        let tones = |b: &RadarBoard| -> Vec<(u32, f64)> {
            let rows = b.stations.iter();
            rows.map(|(c, s)| (*c, s.freq_hz)).collect()
        };
        b.shift_freqs(f64::NAN, 200.0..=3500.0);
        assert_eq!(tones(&b), [(1, 500.0), (2, 700.0), (3, 3000.0)]);
        b.shift_freqs(-100.0, 200.0..=3500.0);
        assert_eq!(tones(&b), [(1, 400.0), (2, 600.0), (3, 2900.0)]);
        // a closed one that cannot be heard any more goes; the engine closes the others itself
        b.shift_freqs(-450.0, 200.0..=3500.0);
        assert_eq!(tones(&b), [(2, 150.0), (3, 2450.0)]);
    }

    #[test]
    fn the_age_decides_between_live_recent_old_and_gone() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let end = say(&mut b, 1, "CQ TEST SP9XYZ", 1.0, 0.3);
        status(&mut b, end + 0.5, &[(1, 700.0, Some(22.0), Some(15.0))]);
        let fresh = |b: &RadarBoard, now: f64| b.rows(now, true).first().map(|r| r.freshness);
        let last = end - 0.3;
        assert_eq!(fresh(&b, last + LIVE_S), Some(Freshness::Live));
        assert_eq!(fresh(&b, last + LIVE_S + 0.1), Some(Freshness::Recent));
        assert_eq!(fresh(&b, last + RECENT_S), Some(Freshness::Recent));
        assert_eq!(fresh(&b, last + RECENT_S + 0.1), Some(Freshness::Old));
        assert_eq!(fresh(&b, last + OLD_S), Some(Freshness::Old));
        assert_eq!(
            fresh(&b, last + OLD_S + 0.1),
            None,
            "the row leaves the list"
        );
        // a stopped session: nothing is live, whatever the age
        assert_eq!(b.rows(last + 1.0, false)[0].freshness, Freshness::Stopped);
    }

    #[test]
    fn t4441_the_rows_of_a_receiver_that_was_away_are_as_old_as_the_clock_says() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let end = say(&mut b, 1, "CQ TEST SP9XYZ", 1.0, 0.3);
        let row = |away: f64| {
            let more = |t: f64, _now: f64| if t <= end { away } else { 0.0 };
            b.rows_aged(end + 2.0, true, &more).pop()
        };
        let as_ever = row(0.0).unwrap();
        assert_eq!(as_ever, b.rows(end + 2.0, true)[0]);
        assert_eq!(as_ever.freshness, Freshness::Live);
        let after = row(40.0).unwrap();
        let (was, is) = (as_ever.age_s.unwrap(), after.age_s.unwrap());
        assert!((is - was - 40.0).abs() < 1e-9, "{was} {is}");
        assert_ne!(after.freshness, Freshness::Live);
        assert!(after.phase.is_none_or(|p| !p.ongoing));
        assert!(row(OLD_S).is_none(), "the row leaves the list");
    }

    #[test]
    fn a_closed_channel_is_marked_and_leaves_after_sixty_seconds() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let end = say(&mut b, 1, "CQ TEST SP9XYZ", 1.0, 0.3);
        b.on_closed(1, end + 1.0);
        let r = &b.rows(end + 2.0, true)[0];
        assert!(r.closed_for_s.is_some());
        assert_eq!(r.freshness, Freshness::Recent, "a closed row is never live");
        assert!(b.rows(end + 1.0 + CLOSED_KEEP_S + 0.1, true).is_empty());
    }

    #[test]
    fn rtty_has_no_wpm_and_cw_has_no_baud_and_a_missing_reading_is_none() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        say(&mut b, 1, "CQ", 1.0, 0.3);
        let r = &b.rows(3.0, true)[0];
        assert_eq!(
            (r.wpm, r.baud, r.shift_hz, r.snr_db),
            (None, None, None, None)
        );
        status(&mut b, 3.0, &[(1, 700.0, Some(25.0), Some(12.0))]);
        let r = &b.rows(3.0, true)[0];
        assert_eq!(
            (r.mode, r.wpm, r.baud, r.snr_db),
            (RadarMode::Cw, Some(25.0), None, Some(12.0))
        );
        // the speed is lost: the list says so, the points keep the last one (T67.33f)
        status(&mut b, 3.0, &[(1, 700.0, None, Some(12.0))]);
        let r = &b.rows(3.0, true)[0];
        assert_eq!((r.wpm, r.last_wpm), (None, Some(25.0)));
        b.set_rtty(Some(RttyParams {
            baud: 45.45,
            shift_hz: 170.0,
        }));
        assert!(
            b.rows(3.0, true).is_empty(),
            "a change of the receiver starts over"
        );
        b.on_opened(1, 2210.0, 4.0);
        say(&mut b, 1, "CQ", 5.0, 0.05);
        status(&mut b, 6.0, &[(1, 2210.0, Some(25.0), Some(12.0))]);
        let r = &b.rows(6.0, true)[0];
        assert_eq!(r.mode, RadarMode::Rtty);
        assert_eq!(
            (r.wpm, r.last_wpm, r.snr_db),
            (None, None, None),
            "the speed of the engine is not an RTTY speed"
        );
        assert_eq!((r.baud, r.shift_hz), (Some(45.45), Some(170.0)));
    }

    #[test]
    fn two_channels_a_few_hertz_apart_stay_two_rows_and_a_reset_forgets_everything() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        b.on_opened(2, 704.0, 0.0);
        say(&mut b, 1, "CQ TEST DL1ABC", 1.0, 0.3);
        say(&mut b, 2, "SP9XYZ", 1.0, 0.3);
        let rows = b.rows(6.0, true);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].tail.contains("DL1ABC") && rows[1].tail == "SP9XYZ");
        let epoch = b.epoch();
        b.reset();
        assert_eq!(b.epoch(), epoch.wrapping_add(1));
        b.on_opened(1, 700.0, 10.0);
        let rows = b.rows(10.0, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].tail.as_str(),
                rows[0].last_read_s,
                rows[0].call.is_none()
            ),
            ("", None, true)
        );
    }

    #[test]
    fn a_quote_begins_with_a_whole_word() {
        let of = |text: &str| last_words(&text.split(' ').collect::<Vec<_>>(), TAIL_CHARS);
        assert_eq!(of("CQ TEST DL1ABC"), "CQ TEST DL1ABC");
        // the 40 characters before the end begin inside `TU`
        assert_eq!(
            of("5NN 15 TU DL1ABC TEST CQ TEST DL1ABC DL1ABC TEST"),
            "DL1ABC TEST CQ TEST DL1ABC DL1ABC TEST"
        );
        // exactly 40 characters, and one more
        let word = "A".repeat(19);
        assert_eq!(of(&format!("{word} {word}Q")), format!("{word} {word}Q"));
        assert_eq!(of(&format!("{word}Q {word}Q")), format!("{word}Q"));
        // one word longer than that: its end
        assert_eq!(of(&"AB".repeat(30)), "AB".repeat(20));
        assert_eq!(last_words(&[], TAIL_CHARS), "");
    }

    #[test]
    fn the_tail_of_a_row_without_a_phase_begins_with_a_whole_word() {
        let words = [
            "THE", "WX", "HERE", "IS", "FINE", "AND", "THE", "ANTENNA", "IS", "A", "LONG", "WIRE",
            "UP", "TEN", "METERS", "HI", "HI",
        ];
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        for (i, w) in words.iter().enumerate() {
            // the row is looked at after every letter, so also in the middle of a word, and after the space
            for k in 1..=w.len() {
                b.on_char(
                    1,
                    &DecodedChar::new(encode(&w[k - 1..k]).unwrap()[0], t, 0.9),
                );
                let heard: Vec<&str> = words[..i].iter().copied().chain([&w[..k]]).collect();
                let row = &b.rows(t, true)[0];
                assert_eq!(row.tail, last_words(&heard, TAIL_CHARS));
                assert_eq!(row.phase, None);
                t += 0.05;
            }
            b.on_char(1, &DecodedChar::new(SPACE, t, 1.0));
            assert_eq!(
                b.rows(t, true)[0].tail,
                last_words(&words[..=i], TAIL_CHARS)
            );
        }
        assert_eq!(
            b.rows(t, true)[0].tail,
            "IS A LONG WIRE UP TEN METERS HI HI"
        );
    }

    #[test]
    fn the_table_is_bounded_in_rows_and_in_text() {
        let mut b = RadarBoard::new();
        let mut t = 0.0;
        for i in 0..3000u32 {
            let ch = i % 500;
            b.on_opened(ch, 300.0 + f64::from(ch), t);
            say(
                &mut b,
                ch,
                "CQ TEST DL1ABC DL1ABC DL1ABC DL1ABC DL1ABC DL1ABC",
                t,
                0.05,
            );
            if i % 3 == 0 {
                b.on_closed(ch, t + 3.0);
            }
            t += 1.2;
            b.tick(t);
        }
        let rows = b.rows(t, true);
        assert!(rows.len() <= MAX_ROWS, "{} rows", rows.len());
        assert!(rows.iter().all(|r| r.tail.chars().count() <= TAIL_CHARS));
    }

    #[test]
    fn the_most_rows_can_be_set_for_a_listener_to_a_whole_band() {
        let mut b = RadarBoard::new();
        b.set_max_rows(100);
        let open = |b: &mut RadarBoard, n: u32| {
            b.on_status(1.0, (0..n).map(|c| (c, f64::from(c), None, None, None)));
            b.rows(1.0, true).len()
        };
        assert_eq!(open(&mut b, 60), 60);
        assert_eq!(open(&mut b, 150), 100);
        assert_eq!(open(&mut RadarBoard::new(), 60), MAX_ROWS);
    }

    #[test]
    fn doubt_counts_the_characters_below_the_confidence_and_waits_for_ten() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        for i in 0..12 {
            let conf = if i < 3 { 0.1 } else { 0.9 };
            b.on_char(1, &DecodedChar::new(encode("E").unwrap()[0], t, conf));
            t += 0.2;
            if i == 8 {
                assert_eq!(b.rows(t, true)[0].doubt, None, "fewer than ten characters");
            }
        }
        assert_eq!(b.rows(t, true)[0].doubt, Some(Doubt { unsure: 3, of: 12 }));
    }

    /// A callsign the tracker offers on channel 3.
    fn cand(id: u32, text: &str, seen: u32, agree: u32) -> crate::calltracker::CallCandidate {
        crate::calltracker::CallCandidate {
            id,
            text: text.to_string(),
            min_conf: 0.9,
            mean_conf: 0.9,
            seen,
            agree,
            pos_conf: vec![0.9; text.len()],
            t_first: 1.0,
            t_last: 2.0,
            status: crate::calltracker::CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 700.0,
            freq_max_hz: 700.0,
            channel: 3,
        }
    }

    /// The same on another channel.
    fn on(channel: u32, c: crate::calltracker::CallCandidate) -> crate::calltracker::CallCandidate {
        crate::calltracker::CallCandidate { channel, ..c }
    }

    /// The status of channel 3 at `t` with the neural decoder, which says how long the key is up.
    fn key_up(b: &mut RadarBoard, t: f64, silence_s: f64) {
        b.on_status(t, [(3, 700.0, None, None, Some(silence_s))]);
    }

    #[test]
    fn a_station_that_was_only_called_is_not_the_station_of_the_row() {
        // the UX review of T39.36: a run station heard from the middle of a QSO had the callsign of the station it worked, in the row and on the
        // waterfall
        let names = |overs: &[&str]| {
            let mut b = RadarBoard::new();
            b.configure(ExchangeFormat::RstZone, "");
            b.on_opened(3, 700.0, 0.0);
            let mut t = 1.0;
            let mut id = 0;
            let mut row = |text: &&str| {
                t = say(&mut b, 3, text, t, 0.1);
                for w in text
                    .split(' ')
                    .filter(|w| w.len() > 4 && crate::profile::valid_call(w))
                {
                    id += 1;
                    b.on_call(&cand(id, w, 3, 3));
                }
                t += 4.0;
                b.tick(t);
                let call = b.rows(t, true)[0].call.clone();
                call.map_or("-".to_string(), |c| c.text)
            };
            overs.iter().map(&mut row).collect::<Vec<_>>().join(" ")
        };
        for (overs, want) in [
            (vec!["DL5QSL 5NN 14", "OK1QRV 5NN 14"], "- -"),
            (vec!["DL5QSL 5NN 14", "CQ TEST SP5QTH"], "- SP5QTH"),
            // a callsign that was not called stays while the station works others
            (vec!["SP5QTH", "DL5QSL 5NN 14"], "SP5QTH SP5QTH"),
            (vec!["CQ TEST SP5QTH", "DL5QSL 5NN 14"], "SP5QTH SP5QTH"),
            // a caller sends its callsign alone and the report later
            (vec!["DL5QSL", "DL5QSL", "5NN 14"], "DL5QSL DL5QSL DL5QSL"),
            // also when it was called on this tone before, as its label
            (vec!["DL5QSL 5NN 14", "DL5QSL", "5NN 15"], "- - DL5QSL"),
            // a caller and the station that answers it on the same tone 0.3 s later read as a callsign sent twice
            (vec!["DL5QSL DL5QSL 5NN 14"], "-"),
            (vec!["SP5QTH", "DL5QSL DL5QSL 5NN 14"], "SP5QTH SP5QTH"),
        ] {
            assert_eq!(names(&overs), want, "{overs:?}");
        }
        // only some of the called stations are kept: a long contest does not grow the row
        let many: Vec<String> = (0..30).map(|i| format!("DL{}ABC 5NN 14", i % 10)).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(names(&many), vec!["-"; 30].join(" "));
    }

    #[test]
    fn the_row_keeps_its_callsign_until_the_transmission_says_who_was_called() {
        // the report comes a word after the callsign (`DL5QSL 5NN`): for 2 s in every QSO the row had the callsign of the station it worked
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        // the text of a transmission from `t0` on; the tracker offers its callsign; then 2 s of silence
        let mut id = 0;
        let mut now = 0.0;
        let mut over = |t0: f64, call: &str, rest: &str| -> Vec<String> {
            let row = |b: &RadarBoard, t: f64| {
                let call = b.rows(t, true)[0].call.clone();
                call.map_or("-".to_string(), |c| c.text)
            };
            while now < t0 {
                b.tick(now);
                now += 0.5;
            }
            let mut out = Vec::new();
            let t = say(&mut b, 3, call, t0, 0.1);
            id += 1;
            let c = cand(id, call, 1, 1);
            b.on_call(&crate::calltracker::CallCandidate { t_last: t, ..c });
            key_up(&mut b, t, 0.1);
            out.push(row(&b, t));
            let t = say(&mut b, 3, rest, t, 0.1);
            key_up(&mut b, t, 0.1);
            out.push(row(&b, t));
            key_up(&mut b, t + 2.0, 2.0);
            out.push(row(&b, t + 2.0));
            out
        };
        // a station that is called is never shown, whether the row has a callsign or not
        assert_eq!(over(1.0, "DL5QSL", "5NN 14"), ["-"; 3]);
        // a callsign sent alone is that of the row when its transmission has ended; a repeated or a better reading of it does not wait
        assert_eq!(over(5.0, "SP5QTH", ""), ["-", "-", "SP5QTH"]);
        assert_eq!(over(10.0, "F6QTH", "5NN 14"), ["SP5QTH"; 3]);
        assert_eq!(over(15.0, "OK1QRV", ""), ["SP5QTH", "SP5QTH", "OK1QRV"]);
        assert_eq!(over(20.0, "OK1QRV", ""), ["OK1QRV"; 3]);
        assert_eq!(over(25.0, "OK1QRX", ""), ["OK1QRX"; 3]);
    }

    #[test]
    fn a_station_worked_by_a_known_run_station_does_not_name_the_row_later() {
        // the review of T39.36: two minutes after the run station last gave its callsign the row had that of the station it worked last
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        for (id, (t0, text)) in [
            (1.0, "CQ TEST SP5QTH"),
            (60.0, "DL5QSL 5NN 14"),
            (110.0, "OK1QRV 5NN 14"),
            (125.0, "TU"),
            (135.0, "F6QTH 5NN 14"),
        ]
        .into_iter()
        .enumerate()
        {
            let t = say(&mut b, 3, text, t0, 0.1);
            let words = text.split(' ').filter(|w| w.len() > 4);
            for w in words.filter(|w| crate::profile::valid_call(w)) {
                let c = cand(id as u32, w, 3, 3);
                b.on_call(&crate::calltracker::CallCandidate { t_last: t, ..c });
            }
            b.tick(t + 4.0);
            let call = b.rows(t + 4.0, true)[0].call.clone().map(|c| c.text);
            assert_eq!(call.as_deref(), Some("SP5QTH"), "{t0} s");
        }
    }

    #[test]
    fn a_run_without_a_pause_is_named_by_the_callsign_it_signs_with() {
        // callers on the tone of the run station that answer at once: all of it is one transmission
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        let mut t = 1.0;
        for (id, (text, want)) in [
            ("DL5QSL DL5QSL 5NN 14", None),
            ("5NN 15 TU SP5QTH", None),
            ("TEST", Some("SP5QTH")),
            ("OK1QRV OK1QRV 5NN 14", Some("SP5QTH")),
            ("R 5NN 15 TU SP5QTH TEST", Some("SP5QTH")),
            ("F6QTH", Some("SP5QTH")),
        ]
        .into_iter()
        .enumerate()
        {
            t = say(&mut b, 3, text, t + 0.5, 0.1);
            for w in text.split(' ').filter(|w| w.len() > 4) {
                let c = cand(id as u32, w, 1, 1);
                b.on_call(&crate::calltracker::CallCandidate { t_last: t, ..c });
            }
            key_up(&mut b, t, 0.1);
            let call = b.rows(t, true)[0].call.clone().map(|c| c.text);
            assert_eq!(call.as_deref(), want, "{text}");
        }
        // a caller that sent its callsign alone is not the station of the row, also after a pause
        key_up(&mut b, t + 2.0, 2.0);
        let call = b.rows(t + 2.0, true)[0].call.clone().map(|c| c.text);
        assert_eq!(call.as_deref(), Some("SP5QTH"));
    }

    #[test]
    fn a_slow_station_is_not_named_by_the_callsign_it_called() {
        // 12 WPM: from the stamp of `L` to that of `5` are 1.6 s, in one transmission
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        say(&mut b, 3, "DL5QSL", 1.0, 0.1);
        b.on_call(&cand(1, "DL5QSL", 3, 3));
        say(&mut b, 3, "5NN 14", 3.1, 0.1);
        b.tick(8.0);
        assert!(b.rows(8.0, true)[0].call.is_none());
    }

    #[test]
    fn the_called_station_is_not_shown_before_the_report_without_a_key_mask() {
        // the classic decoder at 15 WPM (a dit is 0.08 s): a letter has the time of its start and comes 2 dits after its end
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        let call = |b: &RadarBoard, t: f64| b.rows(t, true)[0].call.clone().map(|c| c.text);
        let offer = |b: &mut RadarBoard, id: u32, text: &str, t_last: f64| {
            let c = cand(id, text, 1, 1);
            b.on_call(&crate::calltracker::CallCandidate { t_last, ..c });
        };
        let t = say(&mut b, 3, "SP5QTH", 1.0, 0.1);
        offer(&mut b, 1, "SP5QTH", t);
        b.tick(8.0);
        say(&mut b, 3, "DL5QSL", 10.0, 0.1); // `L` has 10.5 s
        offer(&mut b, 2, "DL5QSL", 10.5);
        for t in [10.9, 11.4, 11.9, 12.4] {
            b.tick(t);
            assert_eq!(call(&b, t).as_deref(), Some("SP5QTH"), "{t} s");
        }
        say(&mut b, 3, "5NN 14", 11.78, 0.1); // 16 dits after `L`, handed out at 12.66 s
        b.tick(13.0);
        assert_eq!(call(&b, 13.0).as_deref(), Some("SP5QTH"));
        // a callsign sent alone counts when the pause is longer than one between two words
        say(&mut b, 3, "OK1QRV", 20.0, 0.1);
        offer(&mut b, 3, "OK1QRV", 20.5);
        b.tick(24.0);
        assert_eq!(call(&b, 24.0).as_deref(), Some("OK1QRV"));
    }

    #[test]
    fn a_called_station_read_with_doubtful_letters_does_not_name_the_row() {
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(3, 700.0, 0.0);
        let t = say(&mut b, 3, "DL5QSL 5NN 14", 1.0, 0.1);
        // read wrong at first: a reading that was corrected does not come back
        b.on_call(&cand(7, "DL4QZL", 1, 1));
        for (text, seen) in [("DL5??L", 1), ("DL5?L", 1), ("DL5QSL", 2)] {
            b.on_call(&cand(7, text, seen, seen));
            b.tick(t + 4.0);
            let call = b.rows(t + 4.0, true)[0].call.clone().map(|c| c.text);
            assert_eq!(call, None, "{text}");
        }
        // another station with doubtful letters does
        b.on_call(&cand(8, "OK1?RV", 1, 1));
        let call = b.rows(t + 4.0, true)[0].call.clone().map(|c| c.text);
        assert_eq!(call.as_deref(), Some("OK1?RV"));
    }

    #[test]
    fn a_callsign_offered_late_and_the_end_of_a_channel_do_not_wait() {
        let call = |b: &RadarBoard, t: f64| b.rows(t, true)[0].call.clone().map(|c| c.text);
        let offer = |b: &mut RadarBoard, id: u32, text: &str, t_last: f64| {
            let c = cand(id, text, 1, 1);
            b.on_call(&crate::calltracker::CallCandidate { t_last, ..c });
        };
        // the tracker offers the callsign when the next transmission has begun: it was read before that
        let mut b = RadarBoard::new();
        b.on_opened(3, 700.0, 0.0);
        let t = say(&mut b, 3, "SP5QTH", 1.0, 0.1);
        key_up(&mut b, t + 2.0, 2.0);
        let t2 = say(&mut b, 3, "DL5QSL", t + 2.2, 0.1);
        offer(&mut b, 1, "SP5QTH", t);
        offer(&mut b, 2, "DL5QSL", t2);
        assert_eq!(call(&b, t2).as_deref(), Some("SP5QTH"));
        // the channel closes (the end of a file): no transmission goes on, and the last word is read
        let mut closed = b.clone();
        closed.on_closed(3, t2 + 0.1);
        assert_eq!(call(&closed, t2 + 0.1).as_deref(), Some("DL5QSL"));
        let t3 = say(&mut b, 3, "5NN", t2 + 0.2, 0.1);
        let mut closed = b.clone();
        closed.on_closed(3, t3);
        assert_eq!(call(&closed, t3).as_deref(), Some("SP5QTH"));
        // offered late, but the station of the row only called it; and an older callsign offered again
        key_up(&mut b, t3 + 2.0, 2.0);
        let t4 = say(&mut b, 3, "TU", t3 + 2.2, 0.1);
        offer(&mut b, 2, "DL5QSL", t2);
        assert_eq!(call(&b, t4).as_deref(), Some("SP5QTH"));
        offer(&mut b, 3, "OK1QRV", t4);
        key_up(&mut b, t4 + 2.0, 2.0);
        assert_eq!(call(&b, t4 + 2.0).as_deref(), Some("OK1QRV"));
        let t5 = say(&mut b, 3, "TEST", t4 + 2.2, 0.1);
        offer(&mut b, 1, "SP5QTH", t);
        assert_eq!(call(&b, t5).as_deref(), Some("OK1QRV"));
    }

    #[test]
    fn a_callsign_candidate_goes_to_its_channel_with_its_uncertainty() {
        let mut b = RadarBoard::new();
        b.on_opened(3, 700.0, 0.0);
        b.on_call(&cand(1, "SP9XYZ", 1, 1));
        assert!(
            b.rows(3.0, true)[0].call.as_ref().unwrap().uncertain,
            "heard once"
        );
        b.on_call(&cand(1, "SP9XYZ", 3, 3));
        assert!(!b.rows(3.0, true)[0].call.as_ref().unwrap().uncertain);
        b.on_call(&cand(2, "?P9XY?", 3, 3));
        let c = b.rows(3.0, true)[0].call.clone().unwrap();
        assert_eq!(
            (c.text.as_str(), c.uncertain),
            ("?P9XY?", true),
            "the newest callsign of the channel, marked uncertain"
        );
        b.on_call(&cand(3, "??9X??", 3, 3));
        assert_eq!(
            b.rows(3.0, true)[0].call.as_ref().unwrap().text,
            "?P9XY?",
            "three unknown characters in six are not shown"
        );
    }

    fn phase_after(texts: &[&str], rtty: bool) -> Option<(PhaseKind, PhaseSource)> {
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        if rtty {
            b.set_rtty(Some(RttyParams {
                baud: 45.45,
                shift_hz: 170.0,
            }));
        }
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        for text in texts {
            t = say(&mut b, 1, text, t, 0.25);
            if rtty {
                b.on_char(1, &DecodedChar::line_break(t, 1.0));
            }
            t += 2.5;
            b.tick(t);
        }
        b.rows(t, true)[0]
            .phase
            .as_ref()
            .map(|p| (p.kind, p.source))
    }

    #[test]
    fn the_phases_follow_the_words_of_the_newest_transmission() {
        assert_eq!(
            phase_after(&["CQ TEST DL1ABC DL1ABC TEST"], false),
            Some((PhaseKind::Cq, PhaseSource::Words))
        );
        assert_eq!(
            phase_after(&["CQ TEST DL1ABC DL1ABC TEST", "AGN"], false),
            Some((PhaseKind::Repeat, PhaseSource::Words)),
            "a request to repeat wins over the CQ of an earlier transmission"
        );
        assert_eq!(
            phase_after(&["SP9XYZ"], false),
            None,
            "a callsign alone says nothing about the phase"
        );
        assert_eq!(
            phase_after(&["TU"], false),
            None,
            "a TU of a station that is not known is no conclusion"
        );
        assert_eq!(
            phase_after(&["CQ TEST DL1ABC DL1ABC TEST", "TU DL1ABC"], false),
            Some((PhaseKind::Closing, PhaseSource::WordsAndStation))
        );
        assert_eq!(
            phase_after(
                &["CQ TEST DL1ABC DL1ABC TEST", "TU DL1ABC", "CQ TEST DL1ABC"],
                false
            )
            .map(|p| p.0),
            Some(PhaseKind::Cq),
            "a new CQ takes the conclusion back"
        );
    }

    /// T67.50 b2: the texts come within the pause that ends a transmission (3 s), as in a contest.
    #[test]
    fn a_probable_end_goes_out_with_the_first_word_of_the_next_contact() {
        let first = [
            "CQ TEST DL1ABC DL1ABC TEST",
            "SP9XYZ",
            "SP9XYZ 5NN 14",
            "5NN 15",
        ];
        let kind = |after: &[&str]| {
            let mut b = RadarBoard::new();
            b.configure(ExchangeFormat::RstZone, "");
            b.on_opened(1, 700.0, 0.0);
            let mut t = 1.0;
            for text in first.iter().chain(after) {
                t = say(&mut b, 1, text, t, 0.1) + 1.2;
                b.tick(t);
            }
            b.rows(t, true)[0].phase.as_ref().map(|p| p.kind)
        };
        for closing in ["TU", "TU DL1ABC", "TU DL1ABC TEST", "TU SP9XYZ 73"] {
            assert_eq!(kind(&[closing]), Some(PhaseKind::Closing), "{closing}");
            // the same station again, and the one that was worked, begin nothing
            for word in ["DL1ABC", "SP9XYZ", "TEST"] {
                assert_eq!(kind(&[closing, word]), Some(PhaseKind::Closing), "{word}");
            }
            for next in ["CQ", "OK1QRV", "OK1QRV 5NN", "5NN"] {
                let now = kind(&[closing, next]);
                assert_ne!(now, Some(PhaseKind::Closing), "{closing}, {next}");
            }
        }
        // a station that signs with its suffix once and without it the other time is the same one
        for after in [["TU", "DL1ABC/P"], ["TU DL1ABC/P", "SP9XYZ/P"]] {
            assert_eq!(kind(&after), Some(PhaseKind::Closing), "{after:?}");
        }
        // a new caller one letter off a station of an earlier contact is a new one
        let near = kind(&[
            "TU DL1ABC",
            "OK1QRV",
            "OK1QRV 5NN 14",
            "5NN 15",
            "TU DL1ABC",
            "SP9XYW",
        ]);
        assert_ne!(near, Some(PhaseKind::Closing));
        // in one transmission too, and the next end is one again
        assert_ne!(kind(&["TU OK1QRV 5NN 15"]), Some(PhaseKind::Closing));
        let again = kind(&["TU DL1ABC", "OK1QRV", "OK1QRV 5NN 14", "5NN 15", "TU"]);
        assert_eq!(again, Some(PhaseKind::Closing));
    }

    /// The forecast counts a closing that the next contact cut short, up to the closing's own last word, and not one that was only withdrawn.
    #[test]
    fn the_forecast_reads_a_closing_cut_short_as_one_that_is_over() {
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        let mut ends = Vec::new();
        for text in [
            "CQ TEST DL1ABC DL1ABC TEST",
            "SP9XYZ",
            "SP9XYZ 5NN 14",
            "5NN 15",
            "TU DL1ABC",
            "OK1QRV",
        ] {
            let end = say(&mut b, 1, text, t, 0.1);
            ends.push(end);
            t = end + 1.2;
            b.tick(t);
        }
        let s = &b.stations[&1];
        assert_eq!(s.phase, None);
        let p = RadarBoard::forecast_phase(s, t).expect("the closing that is over");
        assert_eq!((p.kind, p.ongoing), (PhaseKind::Closing, false));
        assert!((p.t_end - ends[4]).abs() < 0.2, "{} {ends:?}", p.t_end);
        // the second reading takes the closing word away: nothing ended
        let mut s = Station::clone(s);
        s.over.words.retain(|(w, _)| w != "TU");
        s.phase = None;
        let kind = RadarBoard::forecast_phase(&s, t).map(|p| p.kind);
        assert_ne!(kind, Some(PhaseKind::Closing));
    }

    /// The events of a row, oldest first, after the texts of `phase_after`.
    fn events_after(texts: &[&str]) -> (Vec<PhaseKind>, Option<PhaseKind>) {
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        for text in texts {
            t = say(&mut b, 1, text, t, 0.25);
            t += 2.5;
            b.tick(t);
        }
        let row = b.rows(t, true).remove(0);
        (
            row.events.iter().map(|e| e.kind).collect(),
            row.phase.map(|p| p.kind),
        )
    }

    #[test]
    fn the_events_are_the_phases_of_the_transmissions_noted_once_and_the_newest_is_the_phase_of_the_row(
    ) {
        let (ev, phase) = events_after(&["CQ TEST DL1ABC DL1ABC TEST", "AGN", "TU DL1ABC"]);
        assert_eq!(
            ev,
            vec![PhaseKind::Cq, PhaseKind::Repeat, PhaseKind::Closing]
        );
        assert_eq!(
            ev.last().copied(),
            phase,
            "the newest event is the phase of the row"
        );
        // a tick that changes nothing does not note the same phase again
        let (ev, phase) = events_after(&["CQ TEST DL1ABC DL1ABC TEST"]);
        assert_eq!(ev, vec![PhaseKind::Cq]);
        assert_eq!(ev.last().copied(), phase);
        // no phase, no event: a callsign alone says nothing
        assert!(events_after(&["SP9XYZ"]).0.is_empty());
    }

    #[test]
    fn the_log_is_bounded_in_number_and_in_age_and_a_closing_is_a_supposition() {
        let mut b = RadarBoard::new();
        b.configure(ExchangeFormat::RstZone, "");
        b.on_opened(1, 700.0, 0.0);
        let mut t = 1.0;
        for _ in 0..8 {
            t = say(&mut b, 1, "CQ TEST DL1ABC", t, 0.25);
            t += 4.0;
            b.tick(t);
            t = say(&mut b, 1, "AGN", t, 0.25);
            t += 4.0;
            b.tick(t);
        }
        let row = b.rows(t, true).remove(0);
        assert!(row.events.len() <= EVENTS_MAX, "{}", row.events.len());
        // a long silence takes the old events out of the row
        let later = b.rows(t + EVENT_KEEP_S + 5.0, true);
        assert!(later.is_empty() || later[0].events.is_empty());
        let (ev, _) = events_after(&["CQ TEST DL1ABC DL1ABC TEST", "TU DL1ABC"]);
        assert_eq!(ev.last(), Some(&PhaseKind::Closing));
        assert!(PhaseKind::Closing.is_supposition());
    }

    #[test]
    fn rtty_lines_end_the_transmission_and_the_closing_is_read_at_the_end_of_the_line() {
        let cq = phase_after(&["CQ TEST DL1ABC DL1ABC TEST"], true);
        assert_eq!(cq.map(|p| p.0), Some(PhaseKind::Cq));
        let end = phase_after(&["CQ TEST DL1ABC DL1ABC TEST", "TU DL1ABC 73"], true);
        assert_eq!(end.map(|p| p.0), Some(PhaseKind::Closing));
        assert_eq!(phase_after(&["RYRYRYRYRYRY"], true), None);
    }

    #[test]
    fn repeating_the_same_event_does_not_make_a_second_cq() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let t = say(&mut b, 1, "CQ TEST DL1ABC", 1.0, 0.25);
        b.tick(t + 2.0);
        let once = b.rows(t + 2.0, true);
        b.tick(t + 2.0);
        b.tick(t + 2.0);
        assert_eq!(b.rows(t + 2.0, true), once);
        assert_eq!(once.len(), 1);
    }

    #[test]
    fn the_forecast_is_off_by_default_and_never_for_rtty() {
        let mut b = RadarBoard::new();
        assert!(b.forecast_view(10.0).is_empty());
        b.set_forecast(true);
        assert!(b.forecast_view(10.0).is_empty(), "no channel, no forecast");
        b.set_rtty(Some(RttyParams {
            baud: 45.45,
            shift_hz: 170.0,
        }));
        assert!(b.forecast_view(10.0).is_empty(), "RTTY has no forecast");
        // switching it off and on again forgets the history
        b.set_forecast(false);
        b.set_forecast(true);
        assert!(b.forecast_view(10.0).is_empty());
    }

    #[test]
    fn a_long_run_keeps_no_finished_exchanges_in_the_row_and_still_names_the_run_station() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let mut t = say(&mut b, 1, "CQ TEST DL1ABC TEST", 1.0, 0.1);
        for (i, call) in ["OK1ABC", "S52AB", "G3XYZ", "F5ABC", "I2ABC"]
            .iter()
            .enumerate()
        {
            status(&mut b, t + 0.5, &[(1, 700.0, Some(22.0), Some(15.0))]);
            t = say(&mut b, 1, &format!("{call} 5NN {}", i + 10), t + 3.0, 0.1);
            status(&mut b, t + 0.5, &[(1, 700.0, Some(22.0), Some(15.0))]);
            t = say(&mut b, 1, "TU DL1ABC TEST", t + 3.0, 0.1);
        }
        status(&mut b, t + 0.5, &[(1, 700.0, Some(22.0), Some(15.0))]);
        let st = b.stations.get(&1).expect("the row");
        assert!(st.exch.history().is_empty(), "{:?}", st.exch.history());
        assert_eq!(
            b.rows(t + 0.5, true)[0]
                .call
                .as_ref()
                .map(|c| c.text.as_str()),
            Some("DL1ABC")
        );
    }

    #[test]
    fn one_char_of_a_new_transmission_after_a_closed_window_does_not_give_an_8_s_window() {
        use crate::sap::{score_row, Group, Profile};
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let end = say(&mut b, 1, "CQ TEST SP9XYZ", 1.0, 0.3);
        status(&mut b, end + 2.0, &[(1, 700.0, Some(22.0), Some(15.0))]);
        let p = Profile::default();
        let at = |b: &RadarBoard, now: f64| score_row(&b.rows(now, true)[0], &p);
        assert_eq!(at(&b, end + 2.0).group, Group::Window);
        assert_eq!(at(&b, end + 5.0).window_left_s, Some(3));
        // one character of a new transmission, the next status not yet there
        b.on_char(
            1,
            &DecodedChar::new(encode("C").unwrap()[0], end + 6.0, 0.9),
        );
        let s = at(&b, end + 6.1);
        assert_ne!(s.group, Group::Window);
        assert_eq!(s.window_left_s, None);
        // the phase of the row is the phase of the new transmission, not a leftover of the old one
        assert!(b.rows(end + 6.1, true)[0]
            .phase
            .as_ref()
            .is_none_or(|p| p.t_end >= end + 6.0));
    }

    #[test]
    fn the_key_holds_the_transmission_open_up_to_the_paragraph_gap_and_no_longer() {
        let mut b = RadarBoard::new();
        b.on_opened(1, 700.0, 0.0);
        let end = say(&mut b, 1, "CQ TEST OK1ABC", 1.0, 0.3);
        let last = end - 0.3;
        let ongoing =
            |b: &RadarBoard, now: f64| b.rows(now, true)[0].phase.as_ref().map(|p| p.ongoing);
        // a status with a silent key: the transmission ends 1.5 s after its last character, as before
        b.on_status(last + 0.5, [(1, 700.0, None, None, Some(0.8))]);
        assert_eq!(ongoing(&b, last + 1.4), Some(true));
        // the key is still down at the status (a long letter is on its way): the row stays ongoing past 1.5 s ...
        b.on_status(last + 2.0, [(1, 700.0, None, None, Some(0.0))]);
        assert_eq!(ongoing(&b, last + 2.0), Some(true));
        // ... until the key has been silent for KEY_ACTIVE_S (the silence runs on between statuses) ...
        assert_eq!(ongoing(&b, last + 2.0 + KEY_ACTIVE_S + 0.01), Some(false));
        // ... and never beyond the paragraph gap, whatever a key mask in noise says
        b.on_status(last + 3.5, [(1, 700.0, None, None, Some(0.0))]);
        assert_eq!(ongoing(&b, last + 3.5), Some(false));
        // a channel without a key mask keeps the rule of the characters
        b.on_status(last + 2.0, [(1, 700.0, None, None, None)]);
        assert_eq!(ongoing(&b, last + 2.0), Some(false));
    }

    #[test]
    fn a_station_that_the_dial_took_away_has_its_callsign_when_it_comes_back() {
        let call = |b: &RadarBoard, ch: u32| {
            let rows = b.rows(b.now_s, true);
            let row = rows.iter().find(|r| r.channel == ch);
            row.and_then(|r| r.call.as_ref()).map(|c| c.text.clone())
        };
        let band = || 200.0..=3500.0;
        // the one tone (the list begins anew), a tone that leaves the sound, and one whose channel closed on the way
        for (single, hz, there) in [
            (true, 640.0, -360.0),
            (false, 460.0, -360.0),
            (false, 900.0, -360.0),
        ] {
            let mut b = RadarBoard::new();
            b.on_opened(0, hz, 0.0);
            b.on_call(&on(0, cand(1, "OH2QTH", 2, 2)));
            assert_eq!(call(&b, 0).as_deref(), Some("OH2QTH"));
            b.on_closed(0, 10.0);
            b.turn_dial(there, 10.0, band());
            if single {
                b.next_station();
                assert!(b.rows(10.0, true).is_empty());
                b.on_opened(1, 640.0, 11.0);
                assert_eq!(call(&b, 1), None, "another station");
            }
            b.turn_dial(-there, 20.0, band());
            b.on_opened(2, hz + 15.0, 21.0);
            assert_eq!(call(&b, 2).as_deref(), Some("OH2QTH"), "{hz}");
            // the sound of the turn that brought it back names nobody
            say(&mut b, 2, "CQ TEST LZ3G LZ3G", 20.0, 0.01);
            b.on_status(20.5, [(2, hz + 15.0, None, None, Some(5.0))]);
            assert_eq!(call(&b, 2).as_deref(), Some("OH2QTH"), "{hz}");
            b.on_opened(3, hz, 21.0);
            assert_eq!(call(&b, 3), None, "one station is one row");
            // Clear, another band and a minute take it away
            b.on_closed(2, 22.0);
            b.turn_dial(there, 22.0, band());
            let mut late = b.clone();
            b.reset();
            b.turn_dial(-there, 23.0, band());
            b.on_opened(4, hz + 15.0, 24.0);
            assert_eq!(call(&b, 4), None);
            late.turn_dial(-there, 23.0, band());
            late.tick(90.0);
            late.on_opened(4, hz + 15.0, 90.0);
            assert_eq!(call(&late, 4), None);
        }
        // without a turn a channel at the tone of a closed one is a new station
        let mut b = RadarBoard::new();
        b.on_opened(0, 640.0, 0.0);
        b.on_call(&on(0, cand(1, "OH2QTH", 2, 2)));
        b.on_closed(0, 10.0);
        b.on_opened(1, 640.0, 11.0);
        assert_eq!(call(&b, 1), None);
    }

    #[test]
    fn a_station_gives_its_own_callsign_after_a_word_of_the_run_station() {
        let over = |text: &str| {
            let mut o = Over::default();
            for w in text.split(' ') {
                o.open_word = w.into();
                o.close_word();
            }
            o
        };
        for own in [
            "TU OH2QTH",
            "15 TU OH2QTH",
            "TEST OH2QTH OH2QTH",
            "CQ WW OH2QTH",
        ] {
            assert!(over(own).signs("OH2QTH", true), "{own}");
        }
        for caller in [
            "OH2QTH",
            "OH2QTH OH2QTH",
            "TU K1QRZ OH2QTH",
            "5NN 15 TU",
            "TU OH2QTH 5NN",
        ] {
            assert!(!over(caller).signs("OH2QTH", true), "{caller}");
        }
        // a report may still follow
        assert!(!over("TU OH2QTH").signs("OH2QTH", false));
        assert!(over("TU OH2QTH OH2QTH TEST").signs("OH2QTH", false));
    }

    #[test]
    fn the_callsign_of_the_open_channel_is_the_one_at_the_tone() {
        let mut b = RadarBoard::new();
        assert!(b.tone_calls().is_empty());
        b.on_opened(0, 640.0, 0.0);
        assert!(b.tone_calls().is_empty());
        // the program was switched on in the middle of a CQ
        let t = say(&mut b, 0, "Q OH2QTH", 1.0, 0.1);
        b.on_call(&on(0, cand(1, "OH2QT?", 1, 1)));
        assert!(b.tone_calls().is_empty(), "in doubt");
        b.on_call(&on(0, cand(1, "OH2QTH", 2, 2)));
        b.on_status(t + 2.0, [(0, 640.0, None, None, Some(2.0))]);
        let (channel, AtTone::Now(call)) = b.tone_calls().remove(0) else {
            panic!("it is there now")
        };
        assert_eq!(
            (channel, call.text.as_str(), call.signed),
            (0, "OH2QTH", false)
        );
        b.on_closed(0, t + 1.0);
        assert!(b.tone_calls().is_empty());
    }

    #[test]
    fn a_row_that_begins_anew_has_another_number() {
        let mut b = RadarBoard::new();
        b.on_opened(0, 640.0, 0.0);
        let hear = |b: &mut RadarBoard, t: f64| b.hear(0, &DecodedChar::new(5, t, 0.9), true);
        let row = |b: &RadarBoard| match b.tone_calls().remove(0) {
            (0, AtTone::SoFar { row, told }) => (row.unwrap(), told.is_some()),
            other => panic!("{other:?}"),
        };
        hear(&mut b, 1.0);
        let first = row(&b);
        hear(&mut b, 2.0);
        assert_eq!(row(&b), first);
        b.reset();
        assert!(b.tone_calls().is_empty());
        hear(&mut b, 3.0);
        assert!(row(&b).0 > first.0);
    }

    #[test]
    fn a_row_says_that_only_the_first_reading_has_its_callsign() {
        let mut b = RadarBoard::new();
        let row = |b: &RadarBoard| {
            let row = b.rows(30.0, true).remove(0);
            (row.call.map(|c| c.text).unwrap_or_default(), row.first_call)
        };
        let text = |text: &str| -> Vec<DecodedChar> {
            let tokens = cw_core::token::encode(text).unwrap().into_iter();
            let of = |(i, x)| DecodedChar::new(x, 1.0 + 0.1 * i as f64, 0.9);
            tokens.enumerate().map(of).collect()
        };
        for waits in [true, false] {
            b.reset();
            b.on_opened(0, 640.0, 0.0);
            let first = text("CQ TEST DL1ABK DL1ABK TEST ");
            first.iter().for_each(|ch| b.hear(0, ch, waits));
            assert_eq!(row(&b), ("DL1ABK".into(), waits));
        }
        // the final text names the station; what comes after that is a first reading again, but not the callsign
        b.reset();
        b.on_opened(0, 640.0, 0.0);
        let first = text("CQ TEST DL1ABK DL1ABK TEST ");
        first.iter().for_each(|ch| b.hear(0, ch, true));
        b.final_text(0, 5.0, &text("CQ TEST DL1ABC DL1ABC TEST "), &[]);
        assert_eq!(row(&b), ("DL1ABC".into(), false));
        b.hear(0, &DecodedChar::new(5, 6.0, 0.9), true);
        assert_eq!(row(&b), ("DL1ABC".into(), false));
        let json = serde_json::to_value(&b.rows(30.0, true)[0]).unwrap();
        assert!(json.get("first_call").is_none(), "said only when it is so");
    }

    #[test]
    fn a_callsign_that_was_called_just_before_a_fast_turn_does_not_name_the_row() {
        // `YO5QTR 5NN 20`: the report that shows it was called is lost in the turn
        for (hz, named) in [(-50.0, "LZ3QRP"), (-20.0, "YO5QTR")] {
            let mut b = RadarBoard::new();
            b.on_opened(0, 1130.0, 0.0);
            b.on_call(&on(0, cand(1, "LZ3QRP", 2, 2)));
            b.turn_dial(hz, 12.0, 200.0..=3500.0);
            let mut c = on(0, cand(2, "YO5QTR", 1, 1));
            c.t_last = 10.0;
            b.on_call(&c);
            let rows = b.rows(14.0, true);
            assert_eq!(rows[0].call.as_ref().unwrap().text, named);
        }
    }

    /// The undo of a Clear: the rows are the ones from before, where they are now, unless the board began anew for another reason since.
    #[test]
    fn an_undo_of_a_clear_brings_the_rows_back() {
        let band = || 200.0..=3500.0;
        let mut b = RadarBoard::new();
        for (channel, hz) in [(1, 500.0), (2, 700.0), (3, 900.0)] {
            b.on_opened(channel, hz, 0.0);
            let call = ["DL1ABC", "S52AB", "OK1QRV"][channel as usize - 1];
            say(&mut b, channel, &format!("CQ TEST {call} TEST"), 1.0, 0.1);
        }
        status(&mut b, 4.0, &[]);
        let calls = |b: &RadarBoard| -> Vec<(u32, f64, String, bool)> {
            let rows = b.rows(9.0, true).into_iter();
            let call = |r: &RadarRow| r.call.as_ref().map(|c| c.text.clone());
            rows.map(|r| {
                let call = call(&r).unwrap_or_default();
                (r.channel, r.freq_hz, call, r.closed_for_s.is_some())
            })
            .collect()
        };
        let (before, epoch) = (b.clone(), b.epoch());
        b.reset();
        assert!(calls(&b).is_empty() && b.epoch() != epoch);
        // since then the band moved a little, one station went, one calls with another callsign, and a new one came
        b.shift_freqs(-10.0, band());
        status(
            &mut b,
            5.0,
            &[
                (1, 490.0, None, None),
                (2, 690.0, None, None),
                (3, 890.0, None, None),
            ],
        );
        b.on_closed(2, 6.0);
        say(&mut b, 3, "CQ TEST OK2XYZ TEST", 6.0, 0.1);
        b.on_opened(4, 1100.0, 7.0);
        status(&mut b, 9.0, &[]);
        let mut c = b.clone();
        assert!(b.take_back(before.clone(), &[], band()));
        b.on_closed(2, 9.0);
        assert_eq!(
            b.epoch(),
            epoch,
            "a key of the rows from before is good again"
        );
        let row = |ch, hz, call: &str, closed| (ch, hz, call.to_string(), closed);
        assert_eq!(
            calls(&b),
            [
                row(1, 490.0, "DL1ABC", false),
                row(2, 690.0, "S52AB", true),
                row(3, 890.0, "OK2XYZ", false),
                row(4, 1100.0, "", false),
            ]
        );
        // the next clear has a new number, not the one that was used already
        let used = c.epoch();
        b.reset();
        assert!(b.epoch() != used && b.epoch() != epoch);
        // another tone was chosen in between: the rows from before are of stations that are not heard
        c.reset();
        let now = c.epoch();
        assert!(!c.take_back(before, &[], band()));
        assert!(calls(&c).is_empty() && c.epoch() == now);
    }
}
