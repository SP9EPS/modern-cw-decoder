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
use crate::exchange::ExchangeFormat;
use crate::exchtracker::ExchangeTracker;
use crate::over::{OverTracker, OVER_GAP_S, PARAGRAPH_GAP_S};
use crate::qsofsm::{QsoFsm, TextSource};
use crate::wordfeed::KEY_SILENCE_S;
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
    /// The baud rate (RTTY only).
    pub baud: Option<f32>,
    /// The shift in Hz (RTTY only).
    pub shift_hz: Option<f32>,
    /// The peak to floor ratio of the track at its last detection, dB (the engine's `ChannelInfo.snr_db`; a first measure, not an SNR).
    pub snr_db: Option<f32>,
    /// The doubt of the text, `None` before [`DOUBT_MIN`] characters.
    pub doubt: Option<Doubt>,
    /// The end of the text (at most [`TAIL_CHARS`] characters).
    pub tail: String,
    /// The phase of the newest transmission, `None` when nothing is sure enough.
    pub phase: Option<RadarPhase>,
    /// How many transmissions of the channel in a row were a CQ with no other transmission between them, counting the newest (0 when the
    /// newest is not a CQ). It is what Smart S&P reads as "the CQ was repeated" (M50, T50.3).
    pub cq_count: u32,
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
}

/// What the board keeps of one channel.
#[derive(Clone, Debug)]
struct Station {
    freq_hz: f64,
    closed_at_s: Option<f64>,
    wpm: Option<f32>,
    snr_db: Option<f32>,
    last_read_s: Option<f64>,
    opened_s: f64,
    tail: VecDeque<char>,
    unsure: VecDeque<bool>,
    call: Option<(u32, RadarCall, f64)>,
    /// The readings of callsigns the tracker offered on the channel (newest last, at most [`KNOWN_CALLS`]): what the row says of the
    /// uncertainty of the leading station the sender rule names.
    known: VecDeque<RadarCall>,
    /// The words of the channel read by the rule of the exchange card (`crate::sender`): the leading station of the row comes from it
    /// (T57.5), the same as on the card.
    exch: ExchangeTracker,
    fsm: QsoFsm,
    tracker: OverTracker,
    over: Over,
    phase: Option<RadarPhase>,
    /// The key silence the engine reported at the last status (seconds) and the stream time of that status; `None` for a channel without
    /// a key mask (the classic decoder) or before the first key-down (T57.1).
    key: Option<(f64, f64)>,
    /// The CQ transmissions in a row before the newest one (the newest is added in the row).
    cq_run: u32,
}

/// The board of the stations of the received slice.
#[derive(Clone, Debug)]
pub struct RadarBoard {
    format: ExchangeFormat,
    own_call: String,
    rtty: Option<RttyParams>,
    stations: BTreeMap<u32, Station>,
    now_s: f64,
    epoch: u32,
    /// The forecast of the end of a QSO (T50.5) is worked out (a setting, off by default; never for RTTY).
    forecast_on: bool,
    forecast: crate::forecast::ForecastBoard,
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

/// The last `n` characters of `s` (whole characters).
fn last_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

impl RadarBoard {
    /// An empty board (the format of the exchange is any RST, the callsign of the operator unknown).
    pub fn new() -> Self {
        RadarBoard {
            format: ExchangeFormat::RstAny,
            own_call: String::new(),
            rtty: None,
            stations: BTreeMap::new(),
            now_s: 0.0,
            epoch: 0,
            forecast_on: false,
            forecast: crate::forecast::ForecastBoard::new(),
        }
    }

    /// The format of the exchange and the callsign of the operator the automata of the rows read with. A change of the format starts the
    /// automata over; the rows stay.
    pub fn configure(&mut self, format: ExchangeFormat, own_call: &str) {
        let own = own_call.trim().to_uppercase();
        if format != self.format || own != self.own_call {
            self.format = format.clone();
            self.own_call = own.clone();
            for s in self.stations.values_mut() {
                s.fsm.set_format(format.clone());
                s.fsm.set_own_call(&own);
                s.exch.set_format(format.clone());
                s.exch.set_own_call(&own);
                s.phase = None;
            }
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
        self.forecast.reset();
        self.epoch = self.epoch.wrapping_add(1);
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
        if !self.forecast_on || self.rtty.is_some() {
            return Vec::new();
        }
        let now = now_s.max(self.now_s);
        self.stations
            .keys()
            .filter_map(|&channel| {
                let f = self.forecast.forecast(channel)?;
                let (lo, hi) = f.remaining(now);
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

    fn station(&mut self, channel: u32, freq_hz: f64) -> &mut Station {
        let (format, own, source) = (self.format.clone(), self.own_call.clone(), self.source());
        let now = self.now_s;
        self.stations.entry(channel).or_insert_with(|| {
            let mut fsm = QsoFsm::new(format.clone(), &own);
            fsm.set_source(source);
            Station {
                freq_hz,
                closed_at_s: None,
                wpm: None,
                snr_db: None,
                last_read_s: None,
                opened_s: now,
                tail: VecDeque::new(),
                unsure: VecDeque::new(),
                call: None,
                known: VecDeque::new(),
                exch: {
                    let mut x = ExchangeTracker::new(format);
                    x.set_own_call(&own);
                    x
                },
                fsm,
                tracker: OverTracker::new(),
                over: Over::default(),
                phase: None,
                key: None,
                cq_run: 0,
            }
        })
    }

    /// A channel opened at `time_s` on `freq_hz`.
    pub fn on_opened(&mut self, channel: u32, freq_hz: f64, time_s: f64) {
        self.now_s = self.now_s.max(time_s);
        let s = self.station(channel, freq_hz);
        s.freq_hz = freq_hz;
        s.closed_at_s = None;
        self.prune();
    }

    /// One decoded character of `channel` (not one the operator transmitted himself).
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) {
        self.now_s = self.now_s.max(ch.time_s);
        let rtty = self.rtty.is_some();
        let freq = self.stations.get(&channel).map_or(0.0, |s| s.freq_hz);
        let st = self.station(channel, freq);
        st.fsm.push(channel, ch);
        st.exch.push(channel, ch);
        let is_space = ch.token == SPACE;
        if ch.line_break {
            st.tracker.line_break(ch.time_s);
            // an RTTY line break ends the line: its words are read
            if rtty {
                st.over.close_word();
                st.over.ended = true;
            }
            return;
        }
        if is_space {
            st.over.close_word();
            // the words of the tail are told apart by one space (T57.5)
            if st.tail.back().is_some_and(|c| *c != ' ') {
                if st.tail.len() == TAIL_CHARS {
                    st.tail.pop_front();
                }
                st.tail.push_back(' ');
            }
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
                match Self::phase_of(st, st.over.t_end).map(|p| p.kind) {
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
        st.over.t_end = ch.time_s;
        st.over.open_word.push_str(text);
        st.last_read_s = Some(ch.time_s);
        for c in text.chars() {
            if st.tail.len() == TAIL_CHARS {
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
        st.phase = Self::phase_of(st, ch.time_s);
    }

    /// The status of the engine (every 0.5 s of stream time): `items` are the open channels with their `(channel, pitch, speed, level,
    /// key silence)`. Words that ended are read and the phases are worked out again.
    pub fn on_status(
        &mut self,
        stream_time_s: f64,
        items: impl IntoIterator<Item = (u32, f64, Option<f32>, Option<f32>, Option<f64>)>,
    ) {
        self.now_s = self.now_s.max(stream_time_s);
        let rtty = self.rtty.is_some();
        for (channel, freq, wpm, snr, silence) in items {
            let s = self.station(channel, freq);
            s.freq_hz = freq;
            // an RTTY channel has no speed in WPM whatever the engine reports
            s.wpm = if rtty { None } else { wpm };
            s.snr_db = snr;
            s.key = silence.map(|x| (x, stream_time_s));
            s.fsm.set_key_silence(channel, silence);
            s.exch.set_key_silence(channel, silence);
        }
        self.tick(stream_time_s);
    }

    /// Stream time advanced to `now_s`: the automata read the words that ended, the phases are worked out again, the list is pruned.
    pub fn tick(&mut self, now_s: f64) {
        self.now_s = self.now_s.max(now_s);
        let now = self.now_s;
        for s in self.stations.values_mut() {
            s.fsm.tick(now);
            s.exch.tick(now);
            // the row reads only the run station of the tracker: the finished exchanges are not kept (memory of a long contest)
            s.exch.keep_history(0);
            s.phase = Self::phase_of(s, now);
        }
        // the forecast of the end of a QSO reads the phases that were just worked out (CW only)
        if self.forecast_on && self.rtty.is_none() {
            for (channel, s) in &self.stations {
                self.forecast
                    .observe(*channel, now, s.phase.as_ref(), s.wpm);
            }
        }
        self.prune();
    }

    /// A callsign candidate of the tracker; it goes to the row of its channel. A row with a newer reading of the same callsign number
    /// takes the better one (more words heard).
    pub fn on_call(&mut self, c: &crate::calltracker::CallCandidate) {
        let Some(s) = self.stations.get_mut(&c.channel) else {
            return;
        };
        let unknown = c.text.chars().filter(|&x| x == '?').count();
        if unknown > 2 || 3 * unknown > c.text.chars().count() {
            return;
        }
        let call = RadarCall {
            text: c.text.clone(),
            uncertain: unknown > 0 || c.seen < 2 || c.agree < c.seen,
            in_book: c.status == crate::calltracker::CallStatus::Exact,
        };
        if let Some(i) = s.known.iter().position(|k| k.text == call.text) {
            s.known.remove(i);
        }
        if s.known.len() == KNOWN_CALLS {
            s.known.pop_front();
        }
        s.known.push_back(call.clone());
        let newer = s
            .call
            .as_ref()
            .is_none_or(|(id, _, t)| *id == c.id || c.t_last >= *t);
        if newer {
            s.call = Some((c.id, call, c.t_last));
        }
    }

    /// A channel closed at `time_s`: its last word is read; its row stays [`CLOSED_KEEP_S`] seconds.
    pub fn on_closed(&mut self, channel: u32, time_s: f64) {
        self.now_s = self.now_s.max(time_s);
        if let Some(s) = self.stations.get_mut(&channel) {
            s.fsm.end_channel(channel);
            s.exch.end_channel(channel);
            s.over.close_word();
            s.closed_at_s = Some(time_s);
            s.phase = Self::phase_of(s, self.now_s);
        }
        self.forecast.on_closed(channel, time_s);
        self.prune();
    }

    /// Drops the rows that are too old, then the oldest rows beyond [`MAX_ROWS`].
    fn prune(&mut self) {
        let now = self.now_s;
        self.stations.retain(|_, s| {
            let age = now - s.last_read_s.unwrap_or(s.opened_s);
            let closed_out = s.closed_at_s.is_some_and(|t| now - t > CLOSED_KEEP_S);
            age <= OLD_S && !closed_out
        });
        while self.stations.len() > MAX_ROWS {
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

    /// The phase of the newest transmission of a station at `now_s`, or `None` when nothing is sure enough.
    fn phase_of(s: &Station, now_s: f64) -> Option<RadarPhase> {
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
        let (_, kind, source) = best?;
        let text: Vec<&str> = words.iter().map(|(w, _)| w.as_str()).collect();
        let ongoing = Self::transmitting(s, now_s);
        Some(RadarPhase {
            kind,
            source,
            t_end: over.t_end,
            ongoing,
            quote: last_chars(&text.join(" "), TAIL_CHARS),
        })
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

    /// The leading station of a row (T57.5): the station the rule of the exchange card names as the one that runs (the same text as the
    /// card's run area, `sender.rs`), with the uncertainty of the tracker's reading of it when it has one; a reading nobody confirmed is
    /// uncertain. Where the rule names nobody (no CQ heard, S&P) the newest candidate of the tracker stays, as before.
    fn leading_call(s: &Station) -> Option<RadarCall> {
        let Some(lead) = s.exch.area_run_call() else {
            return s.call.as_ref().map(|(_, c, _)| c.clone());
        };
        let known = s.known.iter().rev().find(|k| k.text == lead).or_else(|| {
            s.known
                .iter()
                .rev()
                .find(|k| crate::sender::same_station(&k.text, lead))
        });
        Some(RadarCall {
            text: lead.to_string(),
            uncertain: known.is_none_or(|k| k.uncertain) || lead.contains('?'),
            in_book: known.is_some_and(|k| k.in_book),
        })
    }

    /// The rows of the list at stream time `now_s` (`running`: a session is receiving), ordered by pitch. A row older than [`OLD_S`] or
    /// of a channel closed longer than [`CLOSED_KEEP_S`] ago is not in it.
    pub fn rows(&self, now_s: f64, running: bool) -> Vec<RadarRow> {
        let now = now_s.max(self.now_s);
        let mut out: Vec<RadarRow> = self
            .stations
            .iter()
            .filter_map(|(channel, s)| {
                let age = s.last_read_s.map(|t| (now - t).max(0.0));
                let basis = age.unwrap_or_else(|| (now - s.opened_s).max(0.0));
                let closed_for = s.closed_at_s.map(|t| (now - t).max(0.0));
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
                Some(RadarRow {
                    channel: *channel,
                    mode: if rtty.is_some() {
                        RadarMode::Rtty
                    } else {
                        RadarMode::Cw
                    },
                    freq_hz: s.freq_hz,
                    call: Self::leading_call(s),
                    last_read_s: s.last_read_s,
                    age_s: age,
                    freshness,
                    closed_for_s: closed_for,
                    wpm: if rtty.is_some() { None } else { s.wpm },
                    baud: rtty.map(|p| p.baud as f32),
                    shift_hz: rtty.map(|p| p.shift_hz as f32),
                    snr_db: if rtty.is_some() { None } else { s.snr_db },
                    doubt: (n >= DOUBT_MIN).then(|| Doubt {
                        unsure: s.unsure.iter().filter(|u| **u).count() as u32,
                        of: n as u32,
                    }),
                    tail: s.tail.iter().collect::<String>().trim().to_string(),
                    phase: s.phase.clone().map(|mut p| {
                        p.ongoing = Self::transmitting(s, now);
                        p
                    }),
                    cq_count: match s.phase.as_ref().map(|p| p.kind) {
                        Some(PhaseKind::Cq) => s.cq_run + 1,
                        _ => 0,
                    },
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
            (r.wpm, r.snr_db),
            (None, None),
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

    #[test]
    fn a_callsign_candidate_goes_to_its_channel_with_its_uncertainty() {
        let mut b = RadarBoard::new();
        b.on_opened(3, 700.0, 0.0);
        let cand = |id, text: &str, seen, agree| crate::calltracker::CallCandidate {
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
        };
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
}
