//! The second reading in a channel that runs (SPEC §35, "W silniku"): what is kept of its sound and of the rows of the network, and
//! the reading of a transmission, or of a part of one, that is over.

use super::code::dots;
use super::copies::{self, Seen};
use super::desk::{Answer, Asked, Order};
use super::fist::MACHINE;
use super::pace::Pace;
use super::signal::FB;
use super::slow::{self, has_letter, Border, Open, LONGEST_GAP_S};
use super::tongue::is_same_talk;
use super::{
    breaks, is_sure, speed, starts, Chances, Desk, HeardCalls, Reading, SecondChar, SecondReader,
    Station, MARGIN_S, MIN_CLIP_S,
};
use crate::context::END_BLANK_FRAMES;
use crate::greedy::GreedyCtc;
use crate::jobs::{Call, Step};
use cw_core::consts::{BB_DECIM, FS, VOCAB};
use cw_core::decoder::DecodedChar;
use cw_core::timing::out_time;
use cw_core::token::{decode, BLANK, SPACE};
use cw_lang::ctc_log_prob;
use cw_lang::over::PARAGRAPH_GAP_S;
use cw_lang::revised::match_map;
use cw_lang::tongue::Tongue;
use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Samples of the sound from one row of the network to the next.
const ROW_SAMPLES: u64 = 128;
/// The silence that ends a transmission (s).
const SILENCE_S: f64 = (END_BLANK_FRAMES * ROW_SAMPLES) as f64 / FS as f64;
/// The network writes the first character when it is over: the clip begins that much earlier, as if it were sent at this speed (WPM).
const SLOW_WPM: f64 = 15.0;
/// Sound before the first character that the network has written (s): [`MARGIN_S`], and half a second more, because a weak station
/// may have sent something before it. The clips on which the reader was measured have the same.
const BACK_S: f64 = MARGIN_S + 0.5;
/// Rows (and their sound) kept before a transmission: [`BACK_S`] and the longest character at [`SLOW_WPM`].
const BEFORE_ROWS: usize = 224;
/// The same, when transmissions are cut into segments or parts ([`Sound::in_segments`]).
const PARTS_BEFORE_ROWS: usize = 500;
/// How long before a segment or a part of a transmission its clip begins (s).
const SEGMENTS_BEFORE_S: f64 = 6.0;
/// The same for one that is read with two seconds after it ([`super::SecondConfig::later_sound`]).
const LATER_BEFORE_S: f64 = 4.5;
/// A reading with fewer characters does not tell the station.
const STATION_CHARS: usize = 3;
/// Sound after the time of the last row (s); the network has heard a little more.
const AFTER_S: f64 = 0.24;
/// The network writes a character about this many dots after its end.
const WRITTEN_DOTS: f64 = 3.0;
/// The last character of a word comes up to this many dots later: at a high speed the network waits until the word is over.
const LATE_DOTS: f64 = 4.0;
/// From the time at which it writes a character until it writes the next one of the word: at most so many dots, for a zero.
const LONGEST_DOTS: f64 = 22.0;
/// A longer gap (dots) between two characters lies between two words.
const WORD_GAP_DOTS: f64 = 5.0;
/// How a station spaces its letters ([`Spacing`]): from so many of the last distances between two of them, and with fewer than so many
/// nobody knows.
const STEPS: usize = 12;
const FEW_STEPS: usize = 3;
/// Letters that come so much later than the one before (s) have a silence before them that ends a transmission.
const SILENT_S: f64 = SILENCE_S + 0.5 * ROW_SAMPLES as f64 / FS as f64;
/// A silence lies between two words when the letter after it comes at least so many times later than usual.
const APART_STEPS: f64 = 2.0;
/// Beside a word that is known (a callsign of the list, a report) it needs only so many times the longest distance inside that word.
const KNOWN_STEPS: f64 = 1.5;
/// The gap between a report and its number is at least so many times longer than those inside the report.
const NUMBER_GAPS: f64 = 4.0;
/// A longer word (tokens) without a space is no callsign with its neighbours: nobody keeps it.
const LONGEST_WORD: usize = 64;
/// The callsigns of a conversation that are remembered (T67.60); of those of no list at most so many count, too.
pub(super) const GIVEN_CALLS: usize = 6;
/// So many readings make a callsign of no list one that was given (T67.65); one does when the network has written the same word and no callsign that is on the
/// air these weeks is one dot or dash of one sign off.
const OWN_READS: u32 = 2;
/// So many words that may be callsigns of no list are noted, the newest ones (T67.65).
const OWN_WORDS: usize = 12;
/// Two characters of a word that lie closer than this (dots) are parts of one.
const PARTS_GAP_DOTS: f64 = 2.0;
/// Behind the CW filter of a receiver a text by hand stays from this mean confidence of the network on when that of the reading is less
/// likely by so much ([`Job::is_likely`]; nats).
const NEARLY_SURE: f64 = 0.95;
const LEAST_LIKELY: f64 = -3.0;

/// The strongest tone lies so far (Hz) from the one that the channel was tuned to when it may be that of another station.
const DRAWN_HZ: f64 = 6.0;
/// So much of the sound before a part is read with it once another station was taken out of both (rows).
const APART_BEFORE: usize = 125;

/// How many readings may run at the same time.
pub(super) struct Turns {
    free: Mutex<usize>,
    freed: Condvar,
    wait: Duration,
}

/// How long a reading waits for its turn at least where the channel is one of many (T67.32). Its part is up to 7.4 s old when it is over, and a
/// revision may come 12 s after the start of its part ([`crate::context::ROLLING_HORIZON_S`]): 4.6 s are left, and the longest reading takes 1.6 s.
pub const MANY_WAIT: Duration = Duration::from_secs(3);

/// The turn of one reading; it ends with the value.
pub(super) struct Turn<'a>(&'a Turns);

impl Turns {
    pub fn new(at_once: usize, wait: Duration) -> Turns {
        Turns {
            free: Mutex::new(at_once),
            freed: Condvar::new(),
            wait,
        }
    }

    /// The turn of a reading, or `None` when none has come free within the time to wait, which is at least `least`.
    pub fn take(&self, least: Duration) -> Option<Turn<'_>> {
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut free, _) = self
            .freed
            .wait_timeout_while(free, self.wait.max(least), |n| *n == 0)
            .unwrap_or_else(PoisonError::into_inner);
        *free = free.checked_sub(1)?;
        Some(Turn(self))
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

/// How a stretch of rows ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// With a silence: the transmission is over.
    Silence,
    /// Inside a transmission, in a gap: what comes later belongs to the next stretch. When it is known, the row after the gap and
    /// the token that the network writes there.
    Inside(Option<(u64, u8)>),
    /// With the end of the stream: nothing comes later.
    Stream,
}

/// Where a text ends: the next one begins after it.
#[derive(Clone, Debug, PartialEq)]
struct Tail {
    /// When the network writes its last character (s, the time of the channel); minus infinity without one.
    written_s: f64,
    /// Whether a space follows that character.
    space: bool,
    /// The dot of that character (s), 0 when no reading has told it.
    dot_s: f64,
    /// Its last word, as far as it stands in the text; empty after a space.
    word: Vec<u8>,
    /// The same word from its start on, which may lie in the texts before; `None` = nobody knows where it starts.
    full_word: Option<Vec<u8>>,
    /// When each token of that one was written (s), by the reading where there is one; empty when nobody knows.
    times: Vec<f64>,
    /// The second reading has heard a gap between two words after it, and the next stretch has the space.
    owes_space: bool,
    /// What the parts of the transmission have told about the station so far.
    station: Option<Station>,
    /// The tones of ours and of another station beside it in the last part (Hz).
    apart_hz: Option<[f64; 2]>,
    /// What the texts of the station have told about the language of the conversation.
    tongue: Tongue,
    /// The last callsigns of the conversation that were read with evidence (their nodes in the list), the newest one at the end.
    given: Vec<u32>,
    /// The callsigns of no list that the conversation has read with evidence (T67.65), the newest one at the end.
    own: Vec<Own>,
    /// The last word of the network's text, from its start on; `None` = nobody knows where it starts. Only for [`Tail::own`].
    net_word: Option<Vec<u8>>,
    /// The least evidence of a letter of `full_word` (nats).
    least: f64,
    /// The words of the conversation that may be callsigns of other stations (T67.73).
    seen: Seen,
    /// Its last word when a space follows it that the text has left out (T67.74): `space`, `word`, `full_word` and `times` are those with that space.
    open: Option<Open>,
    /// The tone of the station at its end (Hz), when it is known.
    end_hz: Option<f64>,
    /// Whether the word before its last one tells that a callsign comes ([`Job::is_call_likely`]).
    is_call_likely: bool,
    /// The word after it that the end of the stretch has cut: the next stretch reads it again (T67.79).
    carried: Option<Carried>,
}

/// A word that waits for the next stretch (T67.79).
#[derive(Clone, Debug, PartialEq)]
struct Carried {
    /// As the reading of its stretch has it, and when each of them was written (s).
    tokens: Vec<u8>,
    times: Vec<f64>,
    /// The letters of the network with its context in its place, and the raw ones, which no revision has yet, each with its time (s).
    net: Vec<(u8, f64)>,
    raw: Vec<(u8, f64)>,
    /// Where the text of its stretch would end with it.
    full: Box<Tail>,
    /// When it began (s).
    start_s: f64,
}

/// The raw characters of a revision and its time, where they are not those of the stretch (T67.79).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Span {
    pub start_s: f64,
    pub end_s: f64,
    pub raw_tokens: Vec<u8>,
    /// The text of the network with its context in the place of the revision: its first alternative.
    pub network: Vec<u8>,
}

impl Carried {
    /// Its first letter and when that one was written (s).
    fn first_letter(&self) -> Option<(u8, f64)> {
        let mut all = self.tokens.iter().copied().zip(self.times.iter().copied());
        all.find(|c| c.0 != SPACE)
    }
}

/// Whether the border of a stretch cuts a word: the network has written no space beside it (T67.79).
fn cuts_a_word(end: End, is_spaced: bool) -> bool {
    !is_spaced && matches!(end, End::Inside(Some((_, t))) if t != SPACE)
}

/// The raw characters that stay with a stretch whose last word begins after `cut_s`, and those of the word: from its first letter on.
fn split_at_word(raw: &[(u8, f64)], cut_s: f64) -> [&[(u8, f64)]; 2] {
    let first = raw.iter().position(|(t, s)| *t != SPACE && *s > cut_s);
    let (stay, word) = raw.split_at(first.unwrap_or(raw.len()));
    [stay, word]
}

/// A callsign that is on no list, as a conversation has read it (T67.65).
#[derive(Clone, Debug, PartialEq)]
struct Own {
    word: Vec<u8>,
    /// How often it was read with evidence; a reading that already expected it counts only when the network has written it too.
    reads: u32,
    /// Whether the network has written the same whole word in a stretch in which it was read.
    net: bool,
}

impl Tail {
    /// The last word, from its start on where that is known; empty after a space.
    fn last_word(&self) -> &[u8] {
        match &self.full_word {
            Some(word) if !self.word.is_empty() => word,
            _ => &self.word,
        }
    }

    /// Whether a character of a reading belongs to the text: the middle of its sound lies before the text ends. The clip begins with the
    /// row `first`.
    fn has(&self, c: &SecondChar, first: u64) -> bool {
        clip_time(first) + (c.start_s + c.end_s) / 2.0 < self.written_s - 1.5 * dot_s(c)
    }

    fn of(chars: &[DecodedChar]) -> Tail {
        let last = chars.iter().rfind(|c| c.token != SPACE);
        let tokens: Vec<u8> = chars.iter().map(|c| c.token).collect();
        let from = tokens.len() - last_word(&tokens).len();
        Tail {
            written_s: last.map_or(f64::NEG_INFINITY, |c| c.time_s),
            space: chars.last().is_some_and(|c| c.token == SPACE),
            dot_s: 0.0,
            word: last_word(&tokens).to_vec(),
            full_word: (last.is_none() || tokens.contains(&SPACE))
                .then(|| last_word(&tokens).to_vec()),
            times: chars[from..].iter().map(|c| c.time_s).collect(),
            owes_space: false,
            station: None,
            apart_hz: None,
            tongue: Tongue::default(),
            given: Vec::new(),
            own: Vec::new(),
            net_word: (last.is_none() || tokens.contains(&SPACE))
                .then(|| last_word(&tokens).to_vec()),
            least: 0.0,
            seen: Seen::default(),
            open: None,
            end_hz: None,
            is_call_likely: false,
            carried: None,
        }
    }
}

/// The last word of a text, empty when it ends with a space.
fn last_word(text: &[u8]) -> &[u8] {
    text.rsplit(|t| *t == SPACE).next().unwrap_or_default()
}

/// A text without the spaces at its ends.
fn trimmed(text: &[u8]) -> &[u8] {
    let is_letter = |t: &u8| *t != SPACE;
    let from = text.iter().position(is_letter).unwrap_or(text.len());
    let to = text.iter().rposition(is_letter).map_or(from, |i| i + 1);
    &text[from..to]
}

/// How a station spaces its letters: medians of the distances between two of them, those over a space, too.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spacing {
    /// From one letter to the next one (s).
    step_s: f64,
    /// The same for each dot of the second one and of the gap between them (s).
    dot_s: f64,
}

impl Spacing {
    /// `steps` = distances (s), each with the second letter; `None` without any.
    fn of(steps: &[(f64, u8)]) -> Option<Spacing> {
        let median = |length: fn(u8) -> f64| {
            let mut all: Vec<f64> = steps.iter().map(|(s, t)| s / length(*t)).collect();
            all.sort_by(f64::total_cmp);
            all.get(all.len() / 2).copied()
        };
        let (step_s, dot_s) = (median(|_| 1.0)?, median(sign_dots)?);
        Some(Spacing { step_s, dot_s })
    }

    /// Whether the letter `first`, written `pause_s` after the one before it, comes so late that it begins another word. The network writes
    /// a letter when it is over, and a long one of a slow station alone takes more than the silence that ends a transmission.
    fn is_long(&self, pause_s: f64, first: u8) -> bool {
        pause_s >= APART_STEPS * self.step_s.max(self.dot_s * sign_dots(first))
    }
}

/// The length of a letter and of the gap beside it (dots).
fn sign_dots(token: u8) -> f64 {
    dots(token) + WRITTEN_DOTS
}

/// How sure the network is of the text of the rows since the last cut, while they come.
pub(crate) struct Trust {
    greedy: GreedyCtc,
    chars: Vec<DecodedChar>,
}

impl Trust {
    /// `temperature` = that of the confidence of the network.
    pub fn new(temperature: f32) -> Trust {
        Trust {
            greedy: GreedyCtc::with_temperature(temperature),
            chars: Vec::new(),
        }
    }

    /// The next row and its number.
    pub fn push(&mut self, index: u64, row: &[f32]) {
        self.greedy.push(index, row, &mut self.chars);
    }

    /// A cut was made: only these rows remain, the first with the number `start`.
    pub fn restart(&mut self, start: u64, rows: &[f32]) {
        *self = Trust::new(self.greedy.temperature());
        for (index, row) in (start..).zip(rows.as_chunks::<VOCAB>().0) {
            self.push(index, row);
        }
    }

    /// The mean confidence of the characters that are over and begin before the row `end`, as [`Sound::stretch`] has it; 0 without any.
    pub fn until(&self, end: u64) -> f64 {
        let n = self.chars.partition_point(|c| c.time_s < out_time(end));
        mean(&self.chars[..n])
    }
}

/// What a channel keeps for the second readings of its transmissions.
pub(crate) struct Sound {
    reader: Arc<SecondReader>,
    heard: HeardCalls,
    /// The last word of the stretch before, when the network was sure of it and it may go on.
    open: Option<Vec<u8>>,
    /// The last distances between two letters (s) of this line without a silence between them, each with the second letter: at most
    /// [`STEPS`].
    steps: VecDeque<(f64, u8)>,
    /// How many of them come after the last silence.
    fresh: usize,
    temperature: f32,
    samples: VecDeque<f32>,
    /// Number of samples of the channel before the first one in `samples`.
    gone: u64,
    /// The tones that the channel has listened at (Hz), each with the number of the first sample of the channel for which it did.
    tones: VecDeque<(u64, f64)>,
    /// The sound has not been cut since this sample.
    whole: u64,
    /// Rows of the network before the stretch that is going on (at most so many), and the number of the one after them.
    before: VecDeque<f32>,
    most: usize,
    /// Whether transmissions are cut into short parts.
    parts: bool,
    /// Whether the channel is one of many ([`Sound::one_of_many`]).
    many: bool,
    /// Whether the stretch that ends next is only a part of a segment ([`Sound::is_early`]).
    early: bool,
    /// Whether the channel listens to one station ([`Sound::one_station`]).
    one_station: bool,
    /// The tone to which the channel was tuned (Hz), before it followed the station.
    tuned_hz: Option<f64>,
    /// The sound was cut since the last stretch was over: another station may have come.
    was_cut: bool,
    next: u64,
    /// Last row of the stretch before, and where its text ends: its job tells it.
    done: Option<u64>,
    told: Option<Receiver<Tail>>,
    /// The time of its readings, and until how long after the start of a stretch its text may come (s; [`Sound::in_time`]).
    pace: Option<(Arc<Pace>, f64)>,
    /// How many readings were made with the knowledge of foreign conversations.
    foreign: Arc<AtomicU64>,
    /// Whether the next stretch is a part after which the transmission's segment goes on (T67.79).
    part: bool,
}

impl Sound {
    /// `heard` = the callsigns that this channel remembers, `temperature` = that of the confidence of the network
    /// (`conf_temperature`).
    pub fn new(reader: Arc<SecondReader>, heard: HeardCalls, temperature: f32) -> Sound {
        Sound {
            reader,
            heard,
            open: None,
            steps: VecDeque::new(),
            fresh: 0,
            temperature,
            samples: VecDeque::new(),
            gone: 0,
            tones: VecDeque::new(),
            whole: 0,
            before: VecDeque::new(),
            most: BEFORE_ROWS,
            parts: false,
            many: false,
            early: false,
            one_station: false,
            tuned_hz: None,
            was_cut: false,
            next: 0,
            done: None,
            told: None,
            pace: None,
            foreign: Arc::default(),
            part: false,
        }
    }

    /// On the air a text is of use only until `limit_s` after the start of its stretch: a reading that would come later is left out (SPEC §35,
    /// "Spóźniony odczyt"). `None`: every stretch is read. Without effect on a reader for files and measurements.
    pub fn in_time(&mut self, limit_s: Option<f64>) {
        let live = self.reader.is_live();
        self.pace = live.and_then(|threads| Some((Arc::new(Pace::new(threads)), limit_s?)));
    }

    /// Whether a reading may be left out because it comes too late ([`Sound::in_time`]).
    pub fn is_in_time(&self) -> bool {
        self.pace.is_some()
    }

    /// How many readings of the channel were made with the knowledge of foreign conversations ([`SecondReader::learn_foreign`]).
    pub fn foreign_readings(&self) -> u64 {
        self.foreign.load(Ordering::Relaxed)
    }

    /// Transmissions are cut into short parts: what one has told about the station helps to read the next one.
    pub fn in_parts(&mut self, on: bool) {
        self.parts = on;
    }

    /// The channel listens to one station: another one that sends at the same time close to it is taken out of the sound, and where that cannot be
    /// done the text of the network stays (SPEC §35, "Obca stacja obok" and "Odjęcie obcej stacji").
    pub fn one_station(&mut self, on: bool) {
        self.one_station = on;
    }

    /// The channel is one of many: a reading waits longer for its turn ([`MANY_WAIT`]), and one that has not come in time is left out.
    pub fn one_of_many(&mut self, on: bool) {
        self.many = on;
    }

    /// Whether the stretch that ends next is only a part of a segment: an early part of it was cut off before or ends now. A whole one
    /// by hand is read as without parts.
    pub fn is_early(&mut self, on: bool) {
        self.early = on;
    }

    /// How sure the network is of the rows that come; only for texts that may be keyed by hand ([`super::SecondConfig::by_hand`]).
    pub fn trust(&self) -> Option<Trust> {
        (self.reader.cfg.by_hand).then(|| Trust::new(self.temperature))
    }

    /// Whether this is a conversation with one station that is read in parts, without [`super::SecondConfig::later_sound`]: only there do the rules of
    /// T67.79 hold.
    fn talks_in_parts(&self) -> bool {
        self.parts && !self.many && self.reader.talk.is_some() && !self.reader.cfg.later_sound
    }

    /// Where a word that the border of two stretches cuts may wait for the next one ([`super::SecondConfig::carry_s`]): the most rows that a segment
    /// counts of a word that it takes over.
    pub fn carries(&self) -> Option<usize> {
        let carry_s = self.reader.cfg.carry_s;
        let rows = carry_s / (out_time(1) - out_time(0));
        (self.talks_in_parts() && carry_s > 0.0).then_some(rows as usize)
    }

    /// Whether a transmission goes on while the key is heard ([`super::SecondConfig::keyed`]).
    pub fn is_keyed(&self) -> bool {
        self.talks_in_parts() && self.reader.cfg.keyed
    }

    /// Whether the next stretch is a part that was cut off early: its segment goes on.
    pub fn part_ends(&mut self, part: bool) {
        self.part = part;
    }

    /// Whether a segment or a part is read with more of what comes after it ([`super::SecondConfig::later_sound`]); not in one of many channels, where
    /// a slow computer would leave out more readings.
    pub fn hears_later(&self) -> bool {
        self.reader.cfg.by_hand && self.reader.cfg.later_sound && !self.many
    }

    /// A long transmission is cut into segments or parts: one is read together with more of what comes before it.
    pub fn in_segments(&mut self, on: bool) {
        self.most = if on { PARTS_BEFORE_ROWS } else { BEFORE_ROWS };
    }

    /// Number of samples that the channel has got so far.
    fn end(&self) -> u64 {
        self.gone + self.samples.len() as u64
    }

    /// How much sound the channel has got so far (s).
    pub fn end_s(&self) -> f64 {
        self.end() as f64 / f64::from(FS)
    }

    /// The next samples (8 kHz) and the tone the channel listens at (Hz). The sound is kept since a little before `start`, the first
    /// row of the stretch that is going on, or before the next row when there is none.
    pub fn push(&mut self, audio: &[f32], tone_hz: f64, start: Option<u64>) {
        if (self.tones.back()).is_none_or(|t| (t.1 - tone_hz).abs() > 1e-6) {
            self.tones.push_back((self.end(), tone_hz));
        }
        self.tuned_hz.get_or_insert(tone_hz);
        self.samples.extend(audio);
        if let Some((pace, _)) = &self.pace {
            pace.sound(self.end_s());
        }
        let from = start.unwrap_or(self.next).saturating_sub(self.most as u64) * ROW_SAMPLES;
        let n = from
            .saturating_sub(self.gone)
            .min(self.samples.len() as u64);
        self.samples.drain(..n as usize);
        self.gone += n;
        while self.tones.get(1).is_some_and(|t| t.0 <= self.gone) {
            self.tones.pop_front();
        }
        // the room of a long transmission is given back
        if self.samples.capacity() > 4 * self.samples.len().max(FS as usize) {
            self.samples.shrink_to(2 * self.samples.len());
        }
    }

    /// The sound is cut here (another tone, missing samples): a stretch with sound from before and after is not read a second time,
    /// and it may be another station that comes now.
    pub fn cut(&mut self) {
        self.whole = self.end();
        self.tuned_hz = None;
        self.heard = self.heard.channel();
        self.open = None;
        self.steps.clear();
        self.fresh = 0;
        self.was_cut = true;
    }

    /// A row of the network (log-probabilities) outside a transmission, or the rows of a stretch that is over; `last` = the number
    /// of the last one.
    pub fn keep(&mut self, rows: &[f32], last: u64) {
        self.next = last + 1;
        let most = self.most * VOCAB;
        self.before.extend(&rows[rows.len().saturating_sub(most)..]);
        self.before
            .drain(..self.before.len().saturating_sub(most) / VOCAB * VOCAB);
    }

    /// The stretch of the rows `start..=last` is over: what the second reader needs for it. `later` = the rows after it that are there
    /// already: it hears them, too.
    pub fn stretch(&mut self, rows: &[f32], start: u64, last: u64, end: End, later: &[f32]) -> Job {
        let kept = (self.before.len() / VOCAB) as u64;
        let before = &*self.before.make_contiguous();
        let earlier = written(before, start.saturating_sub(kept), 1.0);
        let tail = Tail::of(&earlier);
        let blank = before
            .rchunks(VOCAB)
            .take_while(|r| token(r) == BLANK)
            .count() as u64;
        let goes_on = blank < kept && blank < END_BLANK_FRAMES;

        let chars = written(rows, start, self.temperature);
        let own = Tail::of(&chars);
        let opens = chars.first().is_some_and(|c| c.token == SPACE);
        // after a longer silence a new line of the text begins, perhaps that of another station
        let same_line =
            (chars.first()).is_some_and(|c| c.time_s - tail.written_s < PARAGRAPH_GAP_S);
        let steps = steps_of(&chars, tail.written_s);
        let pause = (chars.first())
            .filter(|_| self.reader.cfg.silence_space)
            .filter(|c| same_line && !goes_on && c.token != SPACE)
            .map(|c| self.pause(c, &steps));
        // the start of a transmission that goes on over a cut may be of the station before it
        if !self.was_cut {
            self.learn_steps(&steps);
        }
        // a word of a slow station may go on after a silence
        let [earlier, signs] =
            [&earlier, &chars].map(|c| c.iter().map(|c| (c.token, c.time_s)).collect::<Vec<_>>());
        let joined = starts::goes_on(&earlier, &signs);
        let slow = starts::dot(&earlier, &signs) * LONGEST_DOTS >= SILENCE_S;
        let whole = [
            tail.space || opens || !goes_on && !joined,
            !matches!(end, End::Inside(next) if next.is_none_or(|n| n.1 != SPACE)) || own.space,
        ];
        let confidence = mean(&chars);
        let sure = is_sure(confidence);
        // a text by hand that nobody has to hurry with is read as a segment
        let short = self.parts && (!self.reader.cfg.by_hand || self.early && !sure);
        let hears_later = self.parts && self.hears_later();
        let later = match short || !self.parts || hears_later {
            true => later,
            false => &[],
        };
        // when the network began to write what belongs to the stretch
        let first_s = if goes_on && tail.written_s.is_finite() {
            tail.written_s
        } else {
            out_time(start) - rows.get(..VOCAB).map_or(0.0, length_s)
        };
        let tones = match sure && !self.reader.cfg.by_hand {
            true => None,
            false => self.tones(&chars),
        };
        // the next character is heard as a whole when the network has written it
        let next = match end {
            End::Inside(Some((row, _))) => row,
            _ => last,
        };
        let heard = next.max(last + (later.len() / VOCAB) as u64);
        let clip = tones.and_then(|tones| self.clip([start, heard], first_s, goes_on, tones));
        // the rows begin with the sound, or before it
        let from = match &clip {
            Some(c) if !sure => start - c.first,
            _ => kept.min(start),
        } as usize;
        let mut net = Vec::new();
        // a part that goes on may have a letter that the text before it has taken ([`Job::twice`])
        if clip.is_some() || sure || self.parts && goes_on {
            net.extend(self.before.range(self.before.len() - from * VOCAB..));
            net.extend_from_slice(rows);
            net.extend_from_slice(later);
        }
        let unread = match &clip {
            None if !chars.is_empty() => self.around(start, last),
            _ => None,
        };
        let sound = clip.as_ref().map(|c| (&c.audio, c.tone_hz));
        let sound = sound.or(unread.as_ref().map(|(audio, hz)| (audio, *hz)));
        let behind = sound.is_some_and(|(x, hz)| SecondReader::is_behind_filter(x, hz));
        let over = whole[1] && (own.space || !slow || end != End::Silence);
        let (tell, told) = channel();
        let time = self.pace.as_ref().map(|(pace, limit_s)| {
            let due_s = pace.stretch(out_time(start) + limit_s - self.end_s());
            (Arc::clone(pace), due_s)
        });
        let job = Job {
            time,
            heard_calls: self.reader.expect(&self.heard),
            chances: OnceCell::new(),
            reader: Arc::clone(&self.reader),
            net,
            from,
            rows: [start, last],
            end,
            sure,
            confidence,
            behind,
            clip,
            unread: unread.filter(|_| behind),
            goes_on,
            heard: None,
            parts: self.parts,
            part: std::mem::take(&mut self.part),
            many: self.many,
            short,
            one_station: self.one_station,
            keeps_tongue: self.parts && !self.was_cut && is_same_talk(self.done, start),
            is_foreign: Cell::new(false),
            foreign: Arc::clone(&self.foreign),
            was_cut: std::mem::take(&mut self.was_cut),
            whole,
            over,
            opens,
            same_line,
            pause,
            letters: signs,
            own,
            before: tail,
            done_s: self.done.map_or(f64::NEG_INFINITY, out_time),
            told: self.told.replace(told),
            known: OnceCell::new(),
            real: OnceCell::new(),
            tell,
        };
        self.remember(&chars, sure, [whole[0], over], last);
        self.keep(rows, last);
        // what was sent under a stretch without a character, which nobody reads, belongs to the next one
        if job.own.written_s.is_finite() {
            self.done = Some(last);
        }
        job
    }

    /// What is known of the silence before the letter `first` of a stretch with the distances `own`. Another station may have come: the letters
    /// on either side count by themselves, too. One that is alone on its side tells nothing, and two of them may be of a learner, who lets
    /// every letter stand alone: then nobody knows how the letters are spaced.
    fn pause(&mut self, first: &DecodedChar, own: &[(f64, u8)]) -> Pause {
        let steps = &*self.steps.make_contiguous();
        let before = &steps[steps.len().saturating_sub(self.fresh)..];
        let after = own.get(1..).unwrap_or_default();
        let n = after.iter().take_while(|s| s.0 < SILENT_S).count();
        let is_few = steps.len() < FEW_STEPS || before.is_empty() && n == 0;
        Pause {
            first: (first.token, first.time_s),
            paces: (!is_few).then(|| [steps, before, &after[..n]].map(Spacing::of)),
        }
    }

    /// The distances of a stretch ([`steps_of`]). A silence is none, also when the network has written a space in it, and a new line forgets
    /// those before it.
    fn learn_steps(&mut self, own: &[(f64, u8)]) {
        for &(s, token) in own {
            if s < SILENT_S {
                self.steps.push_back((s, token));
                self.fresh += 1;
                continue;
            }
            self.fresh = 0;
            if s >= PARAGRAPH_GAP_S {
                self.steps.clear();
            }
        }
        self.steps.drain(..self.steps.len().saturating_sub(STEPS));
        self.fresh = self.fresh.min(self.steps.len());
    }

    /// The sound of the rows `start..=last` and [`MARGIN_S`] before them, and the tone of the channel (Hz).
    fn around(&self, start: u64, last: u64) -> Option<(Vec<f32>, f64)> {
        let tone_hz = self.tones.back()?.1;
        let at = |s: f64| ((s * f64::from(FS)) as u64).clamp(self.gone, self.end());
        let part = [out_time(start) - MARGIN_S, out_time(last)].map(at);
        let [from, to] = part.map(|n| (n - self.gone) as usize);
        Some((self.samples.range(from..to).copied().collect(), tone_hz))
    }

    /// The callsigns of a stretch of which the network is sure are likely to come again. Only whole words count: one that may go on in
    /// the next stretch counts when it is over, if the network is sure of that one, too.
    fn remember(
        &mut self,
        chars: &[DecodedChar],
        sure: bool,
        [begins, ends]: [bool; 2],
        last: u64,
    ) {
        let open = self.open.take();
        // whether the start of the first word is known
        let known = begins || open.is_some();
        let mut text = open.unwrap_or_default();
        if begins {
            text.push(SPACE);
        }
        if sure {
            let tokens = chars.iter().map(|c| c.token);
            text.extend(tokens.skip_while(|t| !known && *t != SPACE));
            let word = text.iter().rposition(|t| *t == SPACE);
            if !ends && (known || word.is_some()) {
                self.open = Some(text.split_off(word.map_or(0, |i| i + 1)));
            }
        } else if !begins {
            // nobody knows how the word goes on
            return;
        }
        self.reader.hear(&mut self.heard, &text, out_time(last));
    }

    /// The tones at which the station that sent these characters may be (Hz): that of the channel when the network wrote the last one, and
    /// that at the first one when it is another. A channel that comes from another station finds ours while the letters come, and a
    /// stronger station nearby draws it away from ours (in the tracks of a band by no more than their AFC range, T70.6); the text tells which of the two it was ([`Job::hear`]). `None` without a
    /// character, and when neither is within the range of the reader for half of them: they are of several stations.
    fn tones(&self, chars: &[DecodedChar]) -> Option<(f64, Option<f64>)> {
        let cfg = &self.reader.cfg;
        let at = |c: &DecodedChar| {
            let sample = (c.time_s * f64::from(FS)) as u64;
            let n = self.tones.partition_point(|t| t.0 <= sample);
            self.tones.get(n.saturating_sub(1)).map(|t| t.1)
        };
        let tones: Vec<f64> = chars
            .iter()
            .filter(|c| c.token != SPACE)
            .filter_map(at)
            .collect();
        let (first, last) = (*tones.first()?, *tones.last()?);
        let of_half = |hz: &f64| {
            let far = tones.iter().filter(|t| (**t - hz).abs() > cfg.tone_half);
            2 * far.count() <= tones.len()
        };
        let mut found = [last, first].into_iter().filter(of_half);
        let hz = found.next()?;
        let other = found.find(|o| (o - hz).abs() > cfg.tone_search_hz / 2.0);
        Some((hz, other))
    }

    /// The sound of a stretch at one of these tones ([`Sound::tones`]), from a little before the row `start` to the row `heard`; `None` when a part
    /// of it is missing: `first_s` = when the network wrote the character before the first one, or when it would have written it.
    fn clip(
        &self,
        [start, heard]: [u64; 2],
        first_s: f64,
        goes_on: bool,
        (tone_hz, other_hz): (f64, Option<f64>),
    ) -> Option<Clip> {
        let whole_s = self.whole as f64 / f64::from(FS);
        if self.whole > 0 && whole_s > first_s - WRITTEN_DOTS * 1.2 / SLOW_WPM {
            return None;
        }
        let back_s = if goes_on && self.parts && self.hears_later() {
            LATER_BEFORE_S
        } else if goes_on {
            SEGMENTS_BEFORE_S
        } else {
            BACK_S + out_time(start) - first_s
        };
        let first = ((out_time(start) - back_s) * f64::from(FS) / ROW_SAMPLES as f64).max(0.0);
        // no further back than the rows and the sound go
        let first = (first as u64)
            .max(start.saturating_sub((self.before.len() / VOCAB) as u64))
            .max(self.gone.max(self.whole).div_ceil(ROW_SAMPLES))
            .min(start);
        let from = first * ROW_SAMPLES;
        let to = ((out_time(heard) + AFTER_S) * f64::from(FS)) as u64;
        let to = to.min(self.end());
        if from < self.gone || (to.saturating_sub(from) as f64) < MIN_CLIP_S * f64::from(FS) {
            return None;
        }
        let audio = self
            .samples
            .range((from - self.gone) as usize..(to - self.gone) as usize)
            .copied()
            .collect();
        Some(Clip {
            first,
            audio,
            tuned_hz: self.tuned_hz.unwrap_or(tone_hz),
            tone_hz,
            other_hz,
        })
    }

    /// Bytes reserved for the sound and the rows.
    pub fn bytes(&self) -> usize {
        (self.samples.capacity() + self.before.capacity()) * std::mem::size_of::<f32>()
    }
}

/// A stretch that is over, for the second reader.
pub(crate) struct Job {
    /// Whether its stretch is a part that was cut off early (T67.79).
    part: bool,
    reader: Arc<SecondReader>,
    /// The chances of the callsigns, after all that the network was sure of before it, and with those that the conversation has given ([`Job::chances`]).
    heard_calls: Option<Chances>,
    chances: OnceCell<Option<Chances>>,
    /// The rows of the network, from a little before the stretch on, and the row with which it begins. None when there is nothing
    /// to be read, nothing to be put right and no letter that may be there twice.
    net: Vec<f32>,
    from: usize,
    /// Number of its first and of its last row in the channel.
    rows: [u64; 2],
    end: End,
    /// Whether the network is sure of it, and the mean confidence of its characters.
    sure: bool,
    confidence: f64,
    /// Whether its sound comes through the CW filter of a receiver; `false` when nobody reads it and the network is not sure.
    behind: bool,
    /// Its sound; none when the network has not written a character, when the sound is not whole, when its characters are of several
    /// stations, and when the network is sure of it, unless such a stretch is read as well ([`super::SecondConfig::by_hand`]).
    clip: Option<Clip>,
    /// Its sound and its tone (Hz) when there is no clip of it and it comes through the filter of a receiver.
    unread: Option<(Vec<f32>, f64)>,
    /// Less than a silence lies between the text before it and its own: they are parts of one transmission.
    goes_on: bool,
    /// The text of the network with its context for more rows than those of the stretch, and whether there are some before and after it.
    heard: Option<(Vec<u8>, [bool; 2])>,
    /// Whether transmissions are cut into short parts, and whether it is read as one.
    parts: bool,
    short: bool,
    /// See [`Sound::one_station`].
    one_station: bool,
    /// Whether its channel is one of many ([`Sound::one_of_many`]).
    many: bool,
    /// Whether the sound was cut in it, or between it and the stretch before: they may be of two stations.
    was_cut: bool,
    /// Whether the language of the conversation is still the one that the stretch before has told.
    keeps_tongue: bool,
    /// Whether it is read with the knowledge of foreign conversations, and how many readings of the channel were.
    is_foreign: Cell<bool>,
    foreign: Arc<AtomicU64>,
    /// Whether its first word begins in it, and whether its last one ends in it.
    whole: [bool; 2],
    /// The same for its last one, but that of a slow station may go on after the silence that has ended the stretch.
    over: bool,
    /// Whether the network begins it with a space; where its text ends, and where the one before it ends, as the network has them.
    opens: bool,
    /// Whether it goes on in the line of the text before it.
    same_line: bool,
    /// The silence before it; `None` when it goes on or begins with a space, or a new line.
    pause: Option<Pause>,
    /// The letters that the network has written in it, and when (s).
    letters: Vec<(u8, f64)>,
    own: Tail,
    before: Tail,
    /// Time of the last row of the stretch before (s).
    done_s: f64,
    /// Where the text before it really ends, from the job of that stretch, once it is known, and the same for the next one.
    told: Option<Receiver<Tail>>,
    known: OnceCell<Tail>,
    /// The same without the space that it has left out ([`Job::text_before`]).
    real: OnceCell<Tail>,
    tell: Sender<Tail>,
    /// Until when its text is of use, on the clock of the channel ([`Sound::in_time`]).
    time: Option<(Arc<Pace>, f64)>,
}

/// A silence that has ended the text before a stretch.
struct Pause {
    /// The first letter after it, and when the network has written it (s).
    first: (u8, f64),
    /// How the letters before it are spaced, those of the text that ends with it, and those after it; `None` without two of them. `None` for
    /// all when nobody knows how the station spaces its letters.
    paces: Option<[Option<Spacing>; 3]>,
}

impl Pause {
    /// Whether the letter `first`, written `pause_s` after the one before it, comes late for all of them ([`Spacing::is_long`]).
    fn is_long(&self, pause_s: f64, first: u8) -> bool {
        let is_long = |p: &Spacing| p.is_long(pause_s, first);
        (self.paces.iter()).any(|paces| paces.iter().flatten().all(is_long))
    }

    /// Whether the `digit` at the start of the number of a report, written `pause_s` after that report, comes late for the station
    /// ([`Spacing::is_long`]), or nobody knows how it spaces its letters. The two distances of a report tell little about a hand.
    fn is_late_for(&self, digit: u8, pause_s: f64) -> bool {
        let usual = self.paces.as_ref().and_then(|p| p[0]);
        usual.is_none_or(|u| u.is_long(pause_s, digit))
    }
}

/// Letters of one word with the times at which they were written (s).
type Timed<'a> = (&'a [u8], &'a [f64]);

/// Whether a silence of `pause_s` beside the known word is clearly longer than any distance inside it. So the word came in one go, and is over
/// whatever its station does. With `digit`, the start of the number of a report, the gaps alone count, too ([`NUMBER_GAPS`]): a long sign
/// takes as long as a silence. The dot is not known; it is taken as long as the word allows, which makes the silence short.
fn is_word_over((word, times): Timed, pause_s: f64, digit: Option<u8>) -> bool {
    let steps = || {
        times
            .windows(2)
            .zip(word.iter().skip(1))
            .map(|(t, c)| (t[1] - t[0], *c))
    };
    let longest = |all: &mut dyn Iterator<Item = f64>| all.fold(0.0, f64::max);
    let longest_s = longest(&mut steps().map(|s| s.0));
    if times.len() != word.len() || longest_s <= 0.0 || pause_s < KNOWN_STEPS * longest_s {
        return false;
    }
    digit.is_none_or(|digit| {
        let dot_s = steps()
            .map(|(s, c)| s / sign_dots(c))
            .fold(f64::INFINITY, f64::min);
        let gaps = &mut steps().map(|(s, c)| s - dots(c) * dot_s);
        pause_s - dots(digit) * dot_s >= NUMBER_GAPS * longest(gaps)
    })
}

/// The sound of a stretch that is read again.
struct Clip {
    /// Number of the row with which it begins.
    first: u64,
    audio: Vec<f32>,
    /// See [`Order::tuned_hz`].
    tuned_hz: f64,
    /// Tone of the station, or one near it (Hz), and the other one at which it may be.
    tone_hz: f64,
    other_hz: Option<f64>,
}

/// The text of a stretch after the second opinion.
#[derive(Default)]
pub(crate) struct Text {
    pub tokens: Vec<u8>,
    /// When the network would have written each of them (s, the time of the channel); empty when nobody knows.
    pub times: Vec<f64>,
    /// It is certain: the second reading, or the text of a network that is sure, put right. Otherwise it is the text of a network
    /// that nobody confirms, with a space between words that were written without one.
    pub second: bool,
    /// Its first token is a space only because of a long silence before it ([`Job::is_paused`]).
    pub apart: bool,
}

/// What a stretch gives.
#[derive(Default)]
pub(crate) struct Told {
    /// Its text in place of that of the network; `None` = that one stays.
    pub text: Option<Text>,
    /// What it tells about the words at its ends.
    pub border: Border,
    /// What its revision has in place of the raw characters and the times of the stretch (T67.79); `None` = those.
    pub span: Option<Span>,
}

/// The last word of a text that may be the first piece of a callsign ([`Job::opened`]).
struct Opened {
    /// The text ends with a space, which it leaves to the next one.
    spaced: bool,
    /// Until when the next letter may come (s).
    until_s: f64,
}

impl Text {
    fn push(&mut self, token: u8, written_s: f64) {
        self.tokens.push(token);
        self.times.push(written_s);
    }

    /// Puts a space before the text, with the time of its first token.
    fn begin_apart(&mut self) {
        self.tokens.insert(0, SPACE);
        if let Some(first) = self.times.first().copied() {
            self.times.insert(0, first);
        }
    }
}

impl Job {
    /// Tells the text of the network with its context for all rows that it has heard, when there are more before or after the stretch.
    pub fn set_heard(&mut self, text: Vec<u8>, more: [bool; 2]) {
        self.heard = more.contains(&true).then_some((text, more));
    }

    /// The text of the second opinion, in place of `text`, that of the network with its context (tokens). `None` when `text` stays as
    /// it is: the network is sure of it, the sound cannot be read, or not now ([`SecondReader::in_turns`], [`Sound::in_time`]), or the reading does
    /// not take its place, and nothing in it is to be put right. Called once.
    fn read_now(&self, text: &[u8]) -> Told {
        self.choose_tongue();
        self.go_on(text, self.reading(text))
    }

    /// The text of [`Job::read_now`] alone.
    #[cfg(test)]
    pub fn read(&self, text: &[u8]) -> Option<Text> {
        self.read_now(text).text
    }

    /// The reading of its sound, now, unless it is or comes too late.
    fn reading(&self, text: &[u8]) -> Option<Reading> {
        let sound = self.clip.as_ref()?;
        // it may wait for the stretch before, which needs a turn
        let order = self.order(sound, text);
        // the turn is over with it: the job of the stretch before may need it
        self.in_time(|| {
            let _turn = match &self.reader.turns {
                Some(turns) => Some(turns.take(match self.many {
                    true => MANY_WAIT,
                    false => Duration::ZERO,
                })?),
                None => None,
            };
            self.count();
            self.knows().make(&order)
        })
    }

    /// The reading that `make` gives, unless it is or comes too late.
    fn in_time(&self, make: impl FnOnce() -> Option<Reading>) -> Option<Reading> {
        let Some((pace, due_s)) = &self.time else {
            return make();
        };
        // the revision begins with the word that has waited: its text may come only as long after that word
        let by_s = due_s - self.taken_s();
        if !pace.is_worth_by(*due_s, by_s) {
            return None;
        }
        let from_s = pace.now_s();
        let reading = make();
        let is_late = pace.is_over(by_s);
        // one that got no turn tells nothing about the time
        if is_late || reading.is_some() {
            pace.took(from_s, is_late);
        }
        reading.filter(|_| !is_late)
    }

    /// How long before the stretch the word that has waited for it began (s): from its first raw letter; 0 without one. It waits for the job of the text before.
    fn taken_s(&self) -> f64 {
        let first =
            (self.carried_before()).and_then(|c| c.raw.iter().find(|x| x.0 != SPACE).map(|x| x.1));
        first.map_or(0.0, |s| (out_time(self.rows[0]) - s).max(0.0))
    }

    /// The text once the sound was read (`None` = it was not): read once more when the first reading has told that the language is another one.
    fn go_on(&self, text: &[u8], reading: Option<Reading>) -> Told {
        let first = self.outcome(text, reading);
        if !self.turns_to(&first.1.tongue) {
            return self.tell(first);
        }
        match self.reading(text) {
            Some(reading) => self.tell_again(text, reading, first.1.tongue),
            None => self.tell(first),
        }
    }

    /// The same as [`Job::read_now`]; the readings are made elsewhere when there is a place for them ([`Desk`]).
    pub fn start(self, text: Vec<u8>) -> Step<Told> {
        self.choose_tongue();
        let Some(mut asked) = self.ask(&text) else {
            return Step::Done(self.read_now(&text));
        };
        let now_s = |job: &Job| job.time.as_ref().map(|(pace, _)| pace.now_s());
        let mut from_s = now_s(&self);
        // what the first reading has told, while the second one in another language is made
        let mut first: Option<(Told, Tail)> = None;
        Step::Waits(Box::new(move |call| {
            let answer = asked.answer();
            let over = |(pace, due_s): &(Arc<Pace>, f64)| pace.is_over(*due_s);
            let is_late = self.time.as_ref().is_some_and(over);
            let left = match (&answer, call) {
                (Answer::Open, Call::Look) if !is_late => return None,
                (Answer::Made(_), _) => false,
                _ => is_late || call == Call::Without,
            };
            if left && matches!(answer, Answer::Open) {
                asked.left_out();
            }
            if let (Some((pace, _)), Some(from_s)) = (&self.time, from_s) {
                pace.took(from_s, left);
            }
            let reading = match answer {
                Answer::Made(reading) => reading,
                _ if left => None,
                _ => self.reading(&text),
            };
            if let Some(first) = first.take() {
                return Some(match reading {
                    Some(reading) => self.tell_again(&text, reading, first.1.tongue),
                    None => self.tell(first),
                });
            }
            let now = self.outcome(&text, reading);
            if !self.turns_to(&now.1.tongue) || left || call == Call::Without {
                return Some(self.tell(now));
            }
            // whoever needs the text now gets it now
            let again = (call == Call::Look).then(|| self.ask(&text)).flatten();
            match again {
                Some(again) => {
                    (asked, first, from_s) = (again, Some(now), now_s(&self));
                    None
                }
                None => Some(match self.reading(&text) {
                    Some(reading) => self.tell_again(&text, reading, now.1.tongue),
                    None => self.tell(now),
                }),
            }
        }))
    }

    /// The text of [`Job::start`] alone.
    #[cfg(test)]
    pub fn begin(self, text: Vec<u8>) -> Step<Option<Text>> {
        self.start(text).map(|told| told.text)
    }

    /// Orders the reading of its sound at the desk; `None` when there is none that is open, no sound, or it would come too late.
    fn ask(&self, text: &[u8]) -> Option<Asked> {
        let (sound, desk) = (self.clip.as_ref()?, self.reader.desk.as_ref()?);
        if let Some((pace, due_s)) = &self.time {
            pace.is_worth(*due_s).then_some(())?;
        }
        let asked = Desk::ask(desk, self.knows(), &self.order(sound, text))?;
        self.count();
        Some(asked)
    }

    /// The reader with what it knows about conversations in the language of this one.
    fn knows(&self) -> &SecondReader {
        self.reader.speaking(self.is_foreign.get())
    }

    /// What its conversation knows about the spaces of a callsign ([`SecondReader::call_spaces`]).
    fn call_spaces(&self) -> Option<super::glued::Talk<'_>> {
        self.reader.call_spaces(self.is_foreign.get())
    }

    /// Another reading is made.
    fn count(&self) {
        if self.is_foreign.get() {
            self.foreign.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether the station speaks a conversation whose language counts: only where one station is heard.
    fn has_tongue(&self) -> bool {
        self.parts && !self.many && self.reader.talk.is_some()
    }

    /// The language that the texts before have told; English when nothing is known. It waits for the job of the text before.
    fn tongue_before(&self) -> Tongue {
        match self.has_tongue() && self.keeps_tongue {
            true => self.tail_before().tongue.clone(),
            false => Tongue::default(),
        }
    }

    /// The first reading is made in the language of the texts before.
    fn choose_tongue(&self) {
        let is_foreign = self.tongue_before().is_foreign();
        self.is_foreign
            .set(is_foreign && self.reader.knows_foreign());
    }

    /// Whether the sound is to be read again, in the other language, because `tongue`, with the words of this text, is another one than that
    /// of the reading; the next one is made in it.
    fn turns_to(&self, tongue: &Tongue) -> bool {
        let is_foreign = tongue.is_foreign();
        if is_foreign && !self.reader.knows_foreign() {
            self.reader.wish_foreign();
            return false;
        }
        self.clip.is_some() && self.is_foreign.replace(is_foreign) != is_foreign
    }

    /// The text and where it ends after the reading in the other language. What the words tell is that of the first one, or the two could
    /// change the language in turns.
    fn tell_again(&self, text: &[u8], reading: Reading, tongue: Tongue) -> Told {
        let (found, tail) = self.outcome(text, Some(reading));
        self.tell((found, Tail { tongue, ..tail }))
    }

    /// Tells the next stretch where the text ends; without a next one nobody listens.
    fn tell(&self, (found, tail): (Told, Tail)) -> Told {
        let _ = self.tell.send(tail);
        found
    }

    /// The text of the second opinion once the sound was read (`None` = it was not), and where it ends.
    fn outcome(&self, text: &[u8], reading: Option<Reading>) -> (Told, Tail) {
        let told = reading.as_ref().and_then(station_of);
        let apart_hz = reading.as_ref().and_then(|r| r.apart_hz);
        let evidence = self.evidence(reading.as_ref());
        let carried = self.carried_before();
        let joined = carried.as_ref().map(|c| self.joined(c, text));
        let joined = joined.as_deref().unwrap_or(text);
        let again = reading.and_then(|reading| self.again(joined, &reading));
        let was_read = again.is_some();
        let (found, mut tail) = match again {
            Some((found, tail)) => (Some(found), tail),
            None => {
                let right = self.right(text).filter(|_| self.may_change());
                let full = carried.as_ref().map(|c| &*c.full);
                let twice = self.twice(right.as_ref().map_or(text, |t| &t.tokens), full);
                match twice > 0 {
                    true => {
                        let left = self.without(right, text, twice);
                        let tail = self.tail(&left.tokens);
                        (Some(left), tail)
                    }
                    false => (right, self.tail(text)),
                }
            }
        };
        let found = match was_read {
            true => found,
            false => self.with_call_spaces(found, text),
        };
        tail.carried = None;
        // nobody has read the word again: it comes as it was read
        let mut found = match &carried {
            Some(c) if !was_read => Some(self.as_it_was_read(c, found, text, &mut tail)),
            _ => found,
        };
        let span = self.leave_last_word(
            found.as_mut().filter(|_| was_read),
            &mut tail,
            carried.as_ref(),
            text,
        );
        tail.station = self.station(told.filter(|_| was_read));
        tail.apart_hz = apart_hz;
        let [begin_hz, end_hz] = self.station_hz(apart_hz);
        (tail.open, tail.end_hz) = (None, end_hz);
        // when nothing is left of a text, it stands between the words before it and after it
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        tail.word = last_word(now).to_vec();
        let is_owed = !was_read && self.is_owed(now);
        let times = found.as_ref().map_or(&[][..], |f| &f.times);
        let found = if is_owed || self.is_apart(now) {
            Some(self.apart(found, text))
        } else if self.is_paused(now, times, was_read) {
            // a silence tells nothing about the letters: those that nobody has judged stay as sure as the network is of them
            let found = found.unwrap_or_else(|| Text {
                tokens: text.to_vec(),
                ..Text::default()
            });
            let apart = self.apart(Some(found), text);
            Some(Text {
                apart: true,
                ..apart
            })
        } else {
            found
        };
        let found = self.with_breaks(found, text);
        let found = self.with_known_start(found, text);
        let found = self.with_whole_calls(found, text, was_read, &tail);
        let evidence = evidence.as_deref().filter(|_| was_read);
        // the words tell about the language what they told without the rule for the callsigns of a slow hand
        let mut as_heard = None;
        let (mut found, mut border) = (found, Border::default());
        if self.reader.slow_calls().is_some() && self.has_tongue() {
            let was = found.as_ref().map_or(text, |f| &f.tokens).to_vec();
            let was_times = match &found {
                Some(f) if was_read => f.times.clone(),
                _ => self.letter_times(&was),
            };
            (found, border.joined) =
                self.with_slow_calls(found, text, was_read, evidence, &tail, begin_hz);
            as_heard = Some((was, was_times));
        }
        let times_of = |found: &Option<Text>| match found {
            Some(f) if was_read => f.times.clone(),
            Some(f) => self.letter_times(&f.tokens),
            None => self.letter_times(text),
        };
        let opened = self.opened(
            found.as_ref().map_or(text, |f| &f.tokens),
            &times_of(&found),
            evidence,
            tail.written_s,
            tail.carried.as_ref().and_then(Carried::first_letter),
        );
        if opened.as_ref().is_some_and(|o| o.spaced) {
            let mut left = found.unwrap_or_else(|| self.with_spaces(text));
            left.tokens.pop();
            left.times.truncate(left.tokens.len());
            found = Some(left);
        }
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        if self.call_spaces().is_some() || as_heard.is_some() {
            tail.word = last_word(now).to_vec();
        }
        let times = times_of(&found);
        if self.gives_calls() {
            let (was, was_times) = (as_heard.as_ref()).map_or((now, &times), |(t, s)| (t, s));
            (tail.given, tail.least) = self.given(was, was_times, evidence, self.whole[1]);
            // the last word is longer than without the joins: it is not given when it ends
            let length = |before: &Tail, text: &[u8]| {
                (self.word_after(before, text, &[])).map_or(0, |(word, _)| word.len())
            };
            if length(self.text_before(), now) > length(self.tail_before(), was) {
                tail.least = 0.0;
            }
            if self.notes_calls() {
                let (net, net_word) = self.net_words(text);
                tail.net_word = net_word;
                tail.own = self.own_calls(was, was_times, evidence, self.whole[1], &net);
            }
        }
        // after that: a callsign that was put right is no new evidence
        let heard = as_heard.as_ref().map(|(was, times)| (&was[..], &times[..]));
        let heard = heard.unwrap_or((now, &times));
        let right = self.with_right_copies(&found, text, heard, evidence, &opened, &mut tail);
        let (found, times) = match right {
            Some(right) if was_read => {
                let times = right.times.clone();
                (Some(right), times)
            }
            Some(right) => {
                let times = self.letter_times(&right.tokens);
                (Some(right), times)
            }
            None => (found, times),
        };
        let (mut found, mut times) = (found, times);
        // a word that was put right is no piece of a callsign any more
        let was_put_right = !tail.seen.as_read.is_empty();
        if let Some(f) = (found.as_mut()).filter(|_| was_put_right) {
            if opened.as_ref().is_some_and(|o| o.spaced) {
                f.tokens.push(SPACE);
                f.times.extend(f.times.last().copied());
                times.extend(times.last().copied());
                tail.word = Vec::new();
            }
        }
        let opened = opened.filter(|_| !was_put_right);
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let (word, times) = self.full_word(now, &times).unzip();
        (tail.full_word, tail.times) = (word, times.unwrap_or_default());
        if let Some(calls) = self.reader.slow_calls().filter(|_| !now.is_empty()) {
            tail.is_call_likely = self.is_call_likely(calls, now);
        }
        let silence = opened.as_ref().filter(|_| self.end == End::Silence);
        border.open_s = silence.map(|o| o.until_s);
        // an empty text inside a transmission hands on what it was left itself
        let handed = (self.tail_before().open.clone()).filter(|_| self.hands_on(now));
        let own = opened.filter(|o| o.spaced).map(|_| Open {
            word: tail.full_word.take().unwrap_or_default(),
            times: std::mem::take(&mut tail.times),
        });
        tail.open = own.or(handed);
        if tail.open.is_some() {
            tail.word = Vec::new();
            (tail.full_word, tail.times) = (Some(Vec::new()), Vec::new());
            tail.least = f64::INFINITY;
        }
        if self.has_tongue() {
            tail.tongue = self.tongue_before();
            let now = found.as_ref().map_or(text, |f| &f.tokens);
            let now = match &as_heard {
                Some((was, _)) if was.len() != now.len() => was,
                _ => now,
            };
            // a word that began before a silence goes on only when the text does not
            tail.tongue.hear(now, !matches!(self.end, End::Inside(_)));
        }
        // the next text begins with the word, so with a new one, unless the space before it waits with it
        let is_spaced = |c: &Carried| c.tokens.first() != Some(&SPACE);
        if tail.carried.as_ref().is_some_and(is_spaced) && tail.open.is_none() {
            tail.space = true;
            tail.word = Vec::new();
            (tail.full_word, tail.times) = (Some(Vec::new()), Vec::new());
            tail.least = f64::INFINITY;
        }
        border.left_s = (span.as_ref())
            .map(|s| s.end_s)
            .filter(|s| *s < out_time(self.rows[1]));
        let told = Told {
            text: found,
            border,
            span,
        };
        (told, tail)
    }

    /// The word that has waited for this stretch (T67.79). It waits for the job of the text before.
    fn carried_before(&self) -> Option<Carried> {
        let on = self.has_tongue() && self.reader.cfg.carry_s > 0.0 && !self.reader.cfg.later_sound;
        on.then(|| self.tail_before().carried.clone()).flatten()
    }

    /// The text of the network with its context behind that of the word which has waited.
    fn joined(&self, carried: &Carried, text: &[u8]) -> Vec<u8> {
        let word = carried.net.iter().map(|c| c.0);
        word.chain(text.iter().copied()).collect()
    }

    /// The word that has waited as it was read the first time, before the text of this stretch (`found`, or `text` when there is none), which nobody has read;
    /// `tail` = where that one ends.
    fn as_it_was_read(
        &self,
        carried: &Carried,
        found: Option<Text>,
        text: &[u8],
        tail: &mut Tail,
    ) -> Text {
        let own = found.unwrap_or_else(|| self.as_it_is(text));
        if own.tokens.iter().all(|t| *t == SPACE) {
            *tail = Tail {
                space: !own.tokens.is_empty(),
                ..(*carried.full).clone()
            };
        }
        let times = match own.times.len() == own.tokens.len() {
            true => [&carried.times[..], &own.times].concat(),
            false => Vec::new(),
        };
        Text {
            tokens: [&carried.tokens[..], &own.tokens].concat(),
            times,
            ..own
        }
    }

    /// Takes the last word away from the text of a reading when the end of the stretch cuts it: the next one reads it again as a whole (T67.79). It must have
    /// begun at most [`super::SecondConfig::carry_s`] before that end, and its beginning must be known. Gives the raw characters and the time of the revision
    /// when they are not those of the stretch; `carried` = the word that has waited for this one, `text` = that of the network with its context.
    fn leave_last_word(
        &self,
        found: Option<&mut Text>,
        tail: &mut Tail,
        carried: Option<&Carried>,
        text: &[u8],
    ) -> Option<Span> {
        let [own_s, end_s] = self.rows.map(out_time);
        let waited = carried.map_or(&[][..], |c| &c.raw);
        let raw = [waited, &self.letters].concat();
        let start_s = waited.first().map_or(own_s, |c| c.1);
        let span = |stay: &[(u8, f64)], end_s: f64, network: &[(u8, f64)]| Span {
            start_s: start_s.min(end_s),
            end_s,
            raw_tokens: stay.iter().map(|c| c.0).collect(),
            network: network.iter().map(|c| c.0).collect(),
        };
        // the letters of the network with its context, each with its time, behind those of the word that has waited
        let network = || {
            let mut net = carried.map_or_else(Vec::new, |c| c.net.clone());
            let times = self.letter_times(text);
            let times = times.into_iter().chain(std::iter::repeat(end_s));
            net.extend(text.iter().copied().zip(times));
            net
        };
        let whole = || (!waited.is_empty()).then(|| span(&raw, end_s, &network()));
        let cfg = &self.reader.cfg;
        let most_s = cfg.carry_s;
        let is_slow = self.time.as_ref().is_some_and(|(pace, _)| pace.is_slow());
        let is_on = self.has_tongue() && most_s > 0.0 && !cfg.later_sound && !is_slow;
        let Some(found) = found.filter(|_| is_on) else {
            return whole();
        };
        // after a part also a space of the network that the reading does not hear (the next stretch is limited as a segment there)
        let is_unheard =
            self.part && cuts_a_word(self.end, false) && found.tokens.last() != Some(&SPACE);
        if !(cuts_a_word(self.end, self.own.space) || is_unheard) {
            return whole();
        }
        let mut from = found.tokens.len() - last_word(&found.tokens).len();
        let before = self.tail_before();
        let is_known = from > 0 || before.space || !self.goes_on;
        if !is_known || tail.owes_space || found.times.len() != found.tokens.len() {
            return whole();
        }
        let Some((first, begin_s)) =
            (found.tokens.get(from).copied()).zip(found.times.get(from).copied())
        else {
            return whole();
        };
        let kept = found.tokens[..from].iter().rposition(|t| *t != SPACE);
        let mut begun_s = begin_s - (dots(first) + WRITTEN_DOTS) * tail.dot_s;
        // a word that waits again began when it did the first time
        if let Some(c) = carried.filter(|_| kept.is_none()) {
            begun_s = begun_s.min(c.start_s);
        }
        if end_s - begun_s > most_s {
            return whole();
        }
        let cut_s = kept.map_or(f64::NEG_INFINITY, |i| (found.times[i] + begin_s) / 2.0);
        let [stay, word] = split_at_word(&raw, cut_s);
        let all = network();
        // a segment counts from the word it takes over, and its count begins after the last space of the network; a word that the reading hears
        // as one across such a space would be older than counted, and the revision could come too late
        let spaced_inside = (word.iter().skip_while(|c| c.0 != SPACE)).any(|c| c.0 != SPACE);
        if !self.part && spaced_inside {
            return whole();
        }
        let [before_word, net] = split_at_word(&all, cut_s);
        let net = net.to_vec();
        // a space before the word with nothing of the stretch before it goes with the word
        if kept.is_none() && stay.is_empty() {
            from = 0;
        }
        let full = tail.clone();
        let tokens = found.tokens.split_off(from);
        let times = found.times.split_off(from);
        *tail = match kept {
            None => Tail {
                space: from > 0 || before.space,
                owes_space: from == 0 && before.owes_space,
                ..before.clone()
            },
            Some(i) => Tail {
                written_s: found.times[i],
                space: true,
                ..full.clone()
            },
        };
        let left_s = word
            .first()
            .map_or(end_s, |c| c.1 - out_time(1) + out_time(0));
        tail.carried = Some(Carried {
            tokens,
            times,
            net,
            raw: word.to_vec(),
            full: Box::new(full),
            start_s: begun_s,
        });
        Some(span(stay, left_s, before_word))
    }

    /// Whether callsigns that the text of the conversation has given are likely to come again (T67.60).
    fn gives_calls(&self) -> bool {
        let cfg = &self.reader.cfg;
        self.has_tongue() && cfg.by_hand && cfg.given > 0.0
    }

    /// The callsigns that the conversation has given before; it waits for the job of the text before.
    fn given_before(&self) -> &[u32] {
        match self.gives_calls() && self.keeps_tongue {
            true => &self.tail_before().given,
            false => &[],
        }
    }

    /// The chances of the callsigns: those of [`SecondReader::expect`], and more for the ones that the conversation has given, also those of no list (T67.65).
    /// `None` = all the same.
    fn chances(&self) -> Option<&Chances> {
        let with_given = || {
            let (given, calls) = (self.given_before(), &self.reader.calls);
            let own = self.used_own(self.own_before(), given);
            if given.is_empty() && own.is_empty() {
                return self.heard_calls.clone();
            }
            let n = given.len() + own.len();
            let each = self.reader.cfg.given * calls.len() as f64 / n as f64;
            let heard = self.heard_calls.as_ref().map_or(&[][..], Chances::more);
            let given = given.iter().map(|k| (*k, each));
            let more = heard.iter().copied().chain(given);
            if own.is_empty() {
                return Some(calls.chances(more));
            }
            let beside = self.reader.beside(&own);
            let each = vec![each; beside.calls().len()];
            Some(beside.chances(calls, more, each))
        };
        self.chances.get_or_init(with_given).as_ref()
    }

    /// When the network would have written the letters of a reading (s), and their evidence (nats).
    fn evidence(&self, reading: Option<&Reading>) -> Option<Vec<(f64, f64)>> {
        let (reading, sound) = (reading?, self.clip.as_ref()?);
        let clip_s = clip_time(sound.first);
        let of = |c: &SecondChar| (clip_s + c.end_s + WRITTEN_DOTS * dot_s(c), c.evidence);
        Some(reading.chars.iter().map(of).collect())
    }

    /// The last callsigns of the conversation after the text `now` with its `times`, and the least evidence in the word that may go on. `evidence` = that of the letters
    /// of a reading; without one those of a sure network are certain, and the others tell nothing. Only whole words count; `ends` = whether the last one is.
    /// `now` is the text with the spaces that [`Job::with_slow_calls`] takes away: a callsign that is put together is not given, or a later reading would hear its letters.
    fn given(
        &self,
        now: &[u8],
        times: &[f64],
        evidence: Option<&[(f64, f64)]>,
        ends: bool,
    ) -> (Vec<u32>, f64) {
        let (cfg, calls) = (&self.reader.cfg, &self.reader.calls);
        let mut given = self.given_before().to_vec();
        let least = self.each_word(now, times, evidence, ends, &mut |word, least| {
            let word = Some(word).filter(|w| least >= cfg.given_evidence && calls.is_call(w));
            if let Some(k) = word.and_then(|w| calls.node_of(&w)) {
                given.retain(|x| *x != k);
                given.push(k);
                given.drain(..given.len().saturating_sub(GIVEN_CALLS));
            }
        });
        (given, least)
    }

    /// Calls `is_over` with each whole word of the text `now` and the least evidence of its letters, the arguments as in [`Job::given`]; returns that of the word
    /// that may go on.
    fn each_word(
        &self,
        now: &[u8],
        times: &[f64],
        evidence: Option<&[(f64, f64)]>,
        ends: bool,
        is_over: &mut dyn FnMut(Vec<u8>, f64),
    ) -> f64 {
        let before = self.tail_before();
        let begins_line = !self.was_cut && !self.goes_on && !self.same_line;
        // the first word may have begun in the text before
        let (mut word, mut least) = match &before.full_word {
            _ if self.was_cut => (None, 0.0),
            _ if begins_line => (Some(Vec::new()), f64::INFINITY),
            Some(word) if word.is_empty() => (Some(Vec::new()), f64::INFINITY),
            word => (word.clone(), before.least),
        };
        if begins_line && self.keeps_tongue {
            // the last word of the line before did not go on
            if let Some(word) = before.full_word.clone() {
                is_over(word, before.least);
            }
        }
        let of = |i: usize| match evidence {
            Some(all) => (times.get(i))
                .and_then(|t| all.iter().find(|x| (x.0 - t).abs() < 1e-6))
                .map_or(0.0, |x| x.1),
            None if self.sure => f64::INFINITY,
            None => 0.0,
        };
        for (i, t) in now.iter().enumerate() {
            if *t == SPACE {
                if let Some(word) = word.replace(Vec::new()) {
                    is_over(word, least);
                }
                least = f64::INFINITY;
            } else if let Some(word) = &mut word {
                word.push(*t);
                least = least.min(of(i));
            }
        }
        if let Some(word) = word.filter(|_| ends) {
            is_over(word, least);
        }
        least
    }

    /// Whether callsigns of no list are noted in this conversation (T67.65).
    fn notes_calls(&self) -> bool {
        self.gives_calls() && self.reader.cfg.own_calls
    }

    /// The words that the network has written in this stretch with `text`, its text, from their starts on, and the last one, which may go on.
    fn net_words(&self, text: &[u8]) -> (Vec<Vec<u8>>, Option<Vec<u8>>) {
        let before = self.tail_before();
        let begins_line = !self.was_cut && !self.goes_on && !self.same_line;
        let mut out = Vec::new();
        let mut word = match &before.net_word {
            _ if self.was_cut => None,
            last if begins_line => {
                out.extend(last.clone());
                Some(Vec::new())
            }
            last => last.clone(),
        };
        for t in text {
            if *t == SPACE {
                out.extend(word.replace(Vec::new()));
            } else if let Some(word) = &mut word {
                word.push(*t);
            }
        }
        // a longer one is no callsign, and nobody keeps it
        word = word.filter(|w| w.len() <= LONGEST_WORD);
        out.extend(word.clone());
        (out, word)
    }

    /// The callsigns of no list that the conversation has noted before; it waits for the job of the text before.
    fn own_before(&self) -> &[Own] {
        match self.notes_calls() && self.keeps_tongue {
            true => &self.tail_before().own,
            false => &[],
        }
    }

    /// The same after the text `now`; `net` = the words of the network ([`Job::net_words`]), the other arguments as in [`Job::given`].
    fn own_calls(
        &self,
        now: &[u8],
        times: &[f64],
        evidence: Option<&[(f64, f64)]>,
        ends: bool,
        net: &[Vec<u8>],
    ) -> Vec<Own> {
        let (cfg, calls) = (&self.reader.cfg, &self.reader.calls);
        let mut own = self.own_before().to_vec();
        // what the reading of this stretch was told to expect
        let expected = self.used_own(&own, self.given_before());
        self.each_word(now, times, evidence, ends, &mut |word, least| {
            let is_new = !calls.contains(&word) && super::calls::has_form(&word);
            if least < cfg.given_evidence || !is_new {
                return;
            }
            let is_net = net.contains(&word);
            let counts = is_net || !expected.contains(&word);
            let at = own.iter().position(|o| o.word == word);
            let mut o = match at {
                Some(i) => own.remove(i),
                None => Own {
                    word,
                    reads: 0,
                    net: false,
                },
            };
            o.reads = o.reads.saturating_add(u32::from(counts));
            o.net |= is_net;
            own.push(o);
            own.drain(..own.len().saturating_sub(OWN_WORDS));
        });
        own
    }

    /// Those of the callsigns of no list that count as given (tokens), beside the callsigns `given` of the list.
    fn used_own(&self, own: &[Own], given: &[u32]) -> Vec<Vec<u8>> {
        let calls = &self.reader.calls;
        if own.is_empty() {
            return Vec::new();
        }
        let listed: Vec<Vec<u8>> = given.iter().map(|k| calls.word_of(*k)).collect();
        let is_beside =
            |word: &[u8], calls: &[Vec<u8>]| calls.iter().any(|c| copies::is_a_copy(word, c));
        let mut best: Vec<&Own> = (own.iter().rev())
            .filter(|o| {
                let counts = o.reads >= OWN_READS || o.net && !calls.has_active_near(&o.word);
                counts && !is_beside(&o.word, &listed)
            })
            .collect();
        // of two that are near each other the one that was read more often, then the one that the network has, then the newest
        best.sort_by_key(|o| std::cmp::Reverse((o.reads, o.net)));
        let mut out: Vec<Vec<u8>> = Vec::new();
        for o in best {
            if out.len() < GIVEN_CALLS && !is_beside(&o.word, &out) {
                out.push(o.word.clone());
            }
        }
        out
    }

    /// The last word of the line that ends with the text `now`, from its start on, with its `times`; `None` when nobody knows where it
    /// starts. It waits for the job of the text before.
    fn full_word(&self, now: &[u8], times: &[f64]) -> Option<(Vec<u8>, Vec<f64>)> {
        self.word_after(self.text_before(), now, times)
    }

    /// The same where the text before ends as `before` tells.
    fn word_after(&self, before: &Tail, now: &[u8], times: &[f64]) -> Option<(Vec<u8>, Vec<f64>)> {
        let n = last_word(now).len();
        let own = times.get(times.len().saturating_sub(n)..);
        let own = own.filter(|_| times.len() == now.len()).unwrap_or_default();
        if now.contains(&SPACE) {
            return Some((last_word(now).to_vec(), own.to_vec()));
        }
        if self.was_cut {
            return None;
        }
        if !self.goes_on && !self.same_line && !now.is_empty() {
            return Some((now.to_vec(), own.to_vec()));
        }
        let word = [before.full_word.as_ref()?, now].concat();
        (word.len() <= LONGEST_WORD).then(|| (word, [&before.times, own].concat()))
    }

    /// When the network has written the letters of `text`, its own text with some of them put right: one that it has not written has the
    /// time of the letter before it, so that a distance is rather too long. Empty when it has written none.
    fn letter_times(&self, text: &[u8]) -> Vec<f64> {
        let own: Vec<(u8, f64)> = self
            .letters
            .iter()
            .copied()
            .filter(|c| c.0 != SPACE)
            .collect();
        let (Some(first), Some(last)) = (own.first(), own.last()) else {
            return Vec::new();
        };
        let letters: Vec<u8> = text.iter().copied().filter(|t| *t != SPACE).collect();
        let same: Vec<Option<usize>> = if own.len() == letters.len() {
            (0..own.len()).map(Some).collect()
        } else {
            let raw: Vec<u8> = own.iter().map(|c| c.0).collect();
            match_map(&raw, &letters)
        };
        let (mut k, mut at) = (0, first.1);
        let time = |t: &u8| {
            if *t != SPACE {
                at = same[k].map_or(at, |i| own[i].1);
                k += 1;
                if k == letters.len() {
                    at = last.1;
                }
            }
            at
        };
        text.iter().map(time).collect()
    }

    /// How many tokens at the start of `text`, that of the network, the text before has already: letters that the network writes only in this
    /// stretch, while the reading of the one before has taken them. Only in parts; it waits for the job of that text.
    fn twice(&self, text: &[u8], full: Option<&Tail>) -> usize {
        if !self.parts || !self.goes_on {
            return 0;
        }
        // where the word that has waited is put back, the text before ends with it
        let before = full.unwrap_or_else(|| self.tail_before());
        if before.dot_s <= 0.0 || before.written_s <= self.before.written_s {
            return 0;
        }
        let rows = self.own_net().get(self.from * VOCAB..).unwrap_or_default();
        let mut own = written(rows, self.rows[0], 1.0);
        own.retain(|c| c.token != SPACE);
        let from = text.iter().take_while(|t| **t == SPACE).count();
        let letters = &text[from..];
        // the same letter sent again comes a whole letter and a gap later
        let is_there = |(c, t): (&DecodedChar, &u8)| {
            let apart_s = (dots(c.token) + WRITTEN_DOTS) * before.dot_s;
            c.token == *t && c.time_s < before.written_s + apart_s / 2.0
        };
        let most = own.iter().zip(letters).take_while(|x| is_there(*x)).count();
        (1..=most)
            .rev()
            .find(|n| {
                let same = &letters[..*n];
                before.word.ends_with(same) || before.seen.as_read.ends_with(same)
            })
            .map_or(0, |n| from + n)
    }

    /// The text `found`, or `text` when there is none, without its first `n` tokens.
    fn without(&self, found: Option<Text>, text: &[u8], n: usize) -> Text {
        let mut out = found.unwrap_or_else(|| self.as_it_is(text));
        out.tokens.drain(..n);
        out.times.drain(..n.min(out.times.len()));
        // the letters were sent and stand in the text before: an empty second opinion would say that nobody has sent them
        out.second &= out.tokens.iter().any(|t| *t != SPACE);
        out
    }

    /// The text of the network as one of the second opinion.
    fn as_it_is(&self, text: &[u8]) -> Text {
        Text {
            tokens: text.to_vec(),
            times: match self.sure {
                true => self.word_times(text),
                false => Vec::new(),
            },
            second: self.sure,
            apart: false,
        }
    }

    /// What is known about the station after this stretch, whose reading has told `told`. The parts of a transmission are of one station; the
    /// highest speed counts, because a fast one may be taken for a slow one, never the other way round.
    fn station(&self, told: Option<Station>) -> Option<Station> {
        if !self.parts {
            return None;
        }
        let before = self.station_before();
        let Some(now) = told else {
            return before;
        };
        let wpm = before.map_or(now.wpm, |b| b.wpm.max(now.wpm));
        Some(Station { wpm, ..now })
    }

    /// What the parts before this one have told about the station; nothing after a cut of the sound. It waits for the job of the last of them.
    fn station_before(&self) -> Option<Station> {
        match self.parts && self.goes_on && !self.was_cut {
            true => self.tail_before().station,
            false => None,
        }
    }

    /// The tones of ours and of another station beside it in the part before; `None` where another station may have come. It waits for the job of
    /// that part.
    fn apart_before(&self) -> Option<[f64; 2]> {
        let goes_on = self.one_station && !self.was_cut && self.same_line;
        goes_on.then(|| self.tail_before().apart_hz).flatten()
    }

    /// Whether the reading of the stretch before has left a space to this one, whose text `now`, that of the network, does not begin with one.
    fn is_owed(&self, now: &[u8]) -> bool {
        let is_letter = now.first().is_some_and(|t| *t != SPACE);
        is_letter && self.goes_on && self.tail_before().owes_space
    }

    /// Whether a space is missing before the text `now`: its first word and the last one of the text before it were written as one word,
    /// which is divided between them. It waits for the job of that text.
    fn is_apart(&self, now: &[u8]) -> bool {
        let first = now.split(|t| *t == SPACE).next().unwrap_or_default();
        if first.is_empty() || !self.same_line {
            return false;
        }
        let is_over = self.whole[1] || first.len() < now.len();
        self.reader.divides(
            &self.tail_before().word,
            first,
            is_over,
            self.is_foreign.get(),
        ) && self.may_change()
    }

    /// Whether a space is missing before the text `now` because of the silence before it. No callsign of the list lies across it, that of a
    /// station that was not heard, or waited, for a moment ([`SecondReader::has_call_across`]). And either it is long for the station
    /// ([`Pause::is_long`]: neither the network nor the readings may have a letter in that silence), or a word beside it is known and came in
    /// one go ([`Job::is_beside_a_word`]). `times` = those of a reading or of a text put right, `was_read` = whether they are of a reading. It
    /// waits for the job of the text before.
    fn is_paused(&self, now: &[u8], times: &[f64], was_read: bool) -> bool {
        // a word ends at a `=`
        let first = breaks::before_first(now.split(|t| *t == SPACE).next().unwrap_or_default());
        let Some(pause) = self.pause.as_ref().filter(|_| !first.is_empty()) else {
            return false;
        };
        let before = self.tail_before();
        // also a word that began in a part before: only a piece of it may stand in the last one
        let Some(last) = before
            .full_word
            .as_ref()
            .filter(|_| !before.word.is_empty())
        else {
            return false;
        };
        // the space beside a `=` is that of [`Job::with_breaks`], which every text has
        if self.reader.has_break_between(before.last_word(), now) {
            return false;
        }
        let is_whole = self.whole[1] || first.len() < now.len();
        let (token, written_s) = pause.first;
        let from_s = self.before.written_s.max(before.written_s);
        let is_long = |to_s: f64, token| pause.is_long(to_s - from_s, token);
        let is_long =
            is_long(written_s, token) && times.first().is_none_or(|s| is_long(*s, first[0]));
        let is_beside = || {
            let own = if was_read {
                times.to_vec()
            } else {
                self.letter_times(now)
            };
            // the number after a report belongs to it unless a gap lies between them
            let is_number = self.reader.has_number_beside(last, first);
            let digit = is_number.then_some(first[0]);
            digit.is_none_or(|d| pause.is_late_for(d, written_s - self.before.written_s))
                && self.is_beside_a_word((last, &before.times), (first, &own), digit, is_whole)
        };
        (is_long || !self.was_cut && is_beside())
            && !self.reader.has_call_across(last, first, is_whole)
            && self.may_change()
    }

    /// Whether one of the words `last` and `first` beside a silence is known ([`SecondReader::known_beside`]) and over ([`is_word_over`]),
    /// each measured by the times of its own side. `digit` = the start of the number of a report, `is_whole` = nothing more of the second one comes.
    fn is_beside_a_word(
        &self,
        last: Timed,
        first: Timed,
        digit: Option<u8>,
        is_whole: bool,
    ) -> bool {
        let (Some(from_s), Some(to_s)) = (last.1.last(), first.1.first()) else {
            return false;
        };
        let pause_s = to_s - from_s;
        let next = first.0.first().copied();
        let [before, after] = self.reader.known_beside(last.0, first.0, is_whole);
        let before = before.and_then(|n| {
            let from = last.0.len() - n;
            Some((&last.0[from..], last.1.get(last.1.len().checked_sub(n)?..)?))
        });
        // a callsign that lost its start in the silence got it back, and that start stands before the silence: it is no word of its own
        let has_start = self.letters.iter().find(|c| c.0 != SPACE).map(|c| c.0) == next
            || last.0.last().copied() != next;
        let after = after.filter(|_| has_start);
        let after = after.and_then(|n| Some((&first.0[..n], first.1.get(..n)?)));
        [before, after]
            .into_iter()
            .flatten()
            .any(|word| is_word_over(word, pause_s, digit))
    }

    /// Whether a text that the reading does not replace may be put right: not behind a filter so narrow that the sound tells nothing
    /// ([`super::Prepared::is_readable`]). There the text of the network stays as it is.
    fn may_change(&self) -> bool {
        let sound = self.clip.as_ref().map(|c| (&c.audio, c.tone_hz));
        let sound = sound.or(self.unread.as_ref().map(|(audio, hz)| (audio, *hz)));
        let Some((audio, tone_hz)) = sound.filter(|_| self.behind) else {
            return true;
        };
        let clip = self.reader.prepare(audio, tone_hz);
        clip.map_or(true, |c| c.is_readable())
    }

    /// The text `found`, or `text` when there is none, with a space before it.
    fn apart(&self, found: Option<Text>, text: &[u8]) -> Text {
        let mut out = found.unwrap_or_else(|| self.as_it_is(text));
        out.begin_apart();
        out
    }

    /// The text `found`, or `text` when there is none, with the spaces that are missing beside a `=`, also at its start; `found` when none is
    /// missing. Such a space confirms no letter: a `text` that nobody has read again is no second opinion then.
    fn with_breaks(&self, found: Option<Text>, text: &[u8]) -> Option<Text> {
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        // it waits for the job of the text before only when there may be something to do
        let is_near = self.same_line && now.first().is_some_and(|t| *t != SPACE);
        let before = match is_near {
            true => self.tail_before().last_word(),
            false => &[],
        };
        let begins = self.reader.has_break_between(before, now);
        if !begins && !self.reader.has_glued_break(before, now)
            || found.is_none() && !self.may_change()
        {
            return found;
        }
        let mut out = found.unwrap_or_else(|| Text {
            tokens: text.to_vec(),
            ..Text::default()
        });
        breaks::apart(&self.reader.calls, before, &mut out.tokens, &mut out.times);
        if begins {
            out.begin_apart();
        }
        Some(out)
    }

    /// The rows of the network without those after the stretch.
    fn own_net(&self) -> &[f32] {
        let n = self.from + (self.rows[1] + 1 - self.rows[0]) as usize;
        self.net.get(..n * VOCAB).unwrap_or(&self.net)
    }

    /// The times of the tokens of `text`, that of the network ([`word_times`]).
    fn word_times(&self, text: &[u8]) -> Vec<f64> {
        word_times(&self.own_net()[self.from * VOCAB..], self.rows[0], text)
    }

    /// Where the text before the stretch ends. It waits for the job of that one.
    fn tail_before(&self) -> &Tail {
        self.known.get_or_init(|| {
            let told = self.told.as_ref().and_then(|t| t.recv().ok());
            told.unwrap_or_else(|| self.before.clone())
        })
    }

    /// The same without the space that it has left to this one: the text as it stands on the screen.
    fn text_before(&self) -> &Tail {
        let before = self.tail_before();
        let Some(open) = &before.open else {
            return before;
        };
        self.real.get_or_init(|| Tail {
            space: false,
            word: open.word.clone(),
            full_word: Some(open.word.clone()),
            times: open.times.clone(),
            ..before.clone()
        })
    }

    /// Where `text` ends, that of the network; [`Job::read`] puts in its last word.
    fn tail(&self, text: &[u8]) -> Tail {
        let space = text.last() == Some(&SPACE);
        if text.iter().any(|t| *t != SPACE) {
            return Tail {
                written_s: self.own.written_s.max(self.before.written_s),
                space,
                ..self.own.clone()
            };
        }
        let before = self.tail_before();
        Tail {
            space: space || before.space,
            owes_space: before.owes_space && !space,
            ..before.clone()
        }
    }

    /// Whether the first word of the text of the network begins in it, and whether the last one ends in it.
    fn whole_words(&self) -> [bool; 2] {
        let mut whole = self.whole;
        if self.goes_on {
            // the text before may already have the start of the first word: a character that the network did not write, or one after
            // which it wrote a space that is not there
            let before = self.tail_before();
            whole[0] &=
                (before.space || self.opens) && before.written_s <= self.before.written_s + 0.1;
        }
        whole
    }

    /// Whether the last word is over in all that the reading hears.
    fn is_heard(&self) -> bool {
        self.whole[1] && !self.heard.as_ref().is_some_and(|h| h.1[1])
    }

    /// The text `found`, or `text` when there is none, in a conversation with a space beside its callsigns ([`super::glued::Talk`]); only for a text that no reading has
    /// replaced.
    fn with_call_spaces(&self, found: Option<Text>, text: &[u8]) -> Option<Text> {
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let talk = self.call_spaces();
        let Some(tokens) = talk.and_then(|t| t.divided(self.whole_words(), now)) else {
            return found;
        };
        if !self.may_change() {
            return found;
        }
        let mut out = found.unwrap_or_else(|| self.as_it_is(text));
        if !out.times.is_empty() {
            // a new space has the time of the token before it
            let (mut old, mut last) = (out.tokens.iter().zip(&out.times).peekable(), 0.0);
            let time = |t: &u8| {
                if let Some((_, s)) = old.next_if(|x| x.0 == t) {
                    last = *s;
                }
                last
            };
            out.times = tokens.iter().map(time).collect();
        }
        out.tokens = tokens;
        Some(out)
    }

    /// The text `found`, or `text` when there is none, in a conversation with the spaces that are missing in its first word, which began in the text before: the
    /// callsign in it may have begun there, too.
    fn with_known_start(&self, found: Option<Text>, text: &[u8]) -> Option<Text> {
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let Some(talk) = self.call_spaces().filter(|_| !now.is_empty()) else {
            return found;
        };
        // behind a space at the border the word begins here: only a general call (T67.61) is still in one go there
        let apart = usize::from(now[0] == SPACE);
        let talk = super::glued::Talk {
            call_spaces: talk.call_spaces && apart == 0,
            ..talk
        };
        let before = self.tail_before();
        let known = match &before.full_word {
            _ if apart > 0 => &[][..],
            Some(word) if self.goes_on && !self.was_cut && !before.space => word,
            _ => return found,
        };
        let first = now[apart..].split(|t| *t == SPACE).next();
        let first = first.unwrap_or_default();
        let ends = self.whole[1] || apart + first.len() < now.len();
        let mut places = talk.borders(&[known, first].concat(), [true, ends]);
        places.retain(|at| *at > known.len());
        if known.is_empty() && apart == 0 || places.is_empty() || !self.may_change() {
            return found;
        }
        let mut out = found.unwrap_or_else(|| self.as_it_is(text));
        for at in places.into_iter().rev() {
            let at = apart + at - known.len();
            out.tokens.insert(at, SPACE);
            if let Some(s) = out.times.get(at - 1).copied() {
                out.times.insert(at, s);
            }
        }
        Some(out)
    }

    /// The text `found`, or `text` when there is none, in a conversation without the spaces that cut a callsign of the list, also the one between it and the text
    /// before; not over a silence that ends a transmission. `tail` = where it ends, `was_read` as in [`Job::is_paused`].
    fn with_whole_calls(
        &self,
        found: Option<Text>,
        text: &[u8],
        was_read: bool,
        tail: &Tail,
    ) -> Option<Text> {
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let is_on = |t: &super::glued::Talk| t.call_spaces && now.contains(&SPACE);
        let Some(talk) = self.call_spaces().filter(is_on) else {
            return found;
        };
        let (known, begins) = self.known_start(now, self.tail_before());
        let n = known.0.len();
        let line = [known.0, now].concat();
        let own = match &found {
            Some(f) if was_read => f.times.clone(),
            _ => self.letter_times(now),
        };
        let times = [known.1, &own].concat();
        let ends = self.whole[1] || tail.owes_space;
        // the letter after the space is written when it is over
        let is_short = |at: usize| {
            let (Some(k), Some(next)) = (at.checked_sub(1), line.get(at + 1)) else {
                return false;
            };
            let has_times = times.len() == line.len();
            has_times && times[at + 1] - times[k] - dots(*next) * tail.dot_s < SILENCE_S
        };
        let cuts = talk.cuts(&line, [begins, ends], |at| at >= n && is_short(at));
        if cuts.is_empty() || !self.may_change() {
            return found;
        }
        let mut out = found.unwrap_or_else(|| self.as_it_is(text));
        for at in cuts.into_iter().rev() {
            out.tokens.remove(at - n);
            if !out.times.is_empty() {
                out.times.remove(at - n);
            }
        }
        Some(out)
    }

    /// Whether the text `now` has nothing and leaves the space before it to the next one: it stands inside a transmission.
    fn hands_on(&self, now: &[u8]) -> bool {
        now.is_empty() && self.goes_on && matches!(self.end, End::Inside(_))
    }

    /// The text of the network when only its spaces change: nobody has judged its letters.
    fn with_spaces(&self, text: &[u8]) -> Text {
        Text {
            tokens: text.to_vec(),
            ..Text::default()
        }
    }

    /// The tone of the station at the start and at the end of the stretch (Hz); `apart_hz` as in [`Tail`]. `None` = it is not known.
    fn station_hz(&self, apart_hz: Option<[f64; 2]>) -> [Option<f64>; 2] {
        let of = |c: &Clip| [c.other_hz.unwrap_or(c.tone_hz), c.tone_hz].map(Some);
        match apart_hz {
            Some([ours, _]) => [Some(ours); 2],
            None => self.clip.as_ref().map_or([None; 2], of),
        }
    }

    /// The text `found`, or `text` when there is none, without the spaces that cut a callsign of a slow hand (T67.74, [`slow::Slow`]), also the one between it and the text
    /// before, and with the space that the text before has left to it. The second value tells that the first word belongs to the last one before a silence. `tail` = where
    /// the text ends, `begin_hz` = the tone of the station at its start; `evidence` as in [`Job::given`].
    fn with_slow_calls(
        &self,
        found: Option<Text>,
        text: &[u8],
        was_read: bool,
        evidence: Option<&[(f64, f64)]>,
        tail: &Tail,
        begin_hz: Option<f64>,
    ) -> (Option<Text>, bool) {
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let is_left = self.tail_before().open.is_some() && now.first() != Some(&SPACE);
        let Some(calls) = self.reader.slow_calls().filter(|_| has_letter(now)) else {
            return match is_left && !self.hands_on(now) {
                true => {
                    let mut out = found.unwrap_or_else(|| self.with_spaces(text));
                    out.begin_apart();
                    (Some(out), false)
                }
                false => (found, false),
            };
        };
        let before = self.text_before();
        let is_moved = (before.end_hz.zip(begin_hz)).is_some_and(|(a, b)| (a - b).abs() > DRAWN_HZ);
        let is_same = self.same_line && !self.was_cut && !is_moved;
        // the last word of the text before, and whether it goes on without a gap
        let known = (before.full_word.as_ref()).filter(|_| is_same && !before.space);
        let goes_on = self.goes_on && !is_left && now[0] != SPACE;
        let begins = match known {
            Some(_) => true,
            None => {
                now[0] == SPACE || !self.was_cut && (before.space || is_left || !self.same_line)
            }
        };
        let known: Timed = known.map_or((&[], &[]), |word| (word, &before.times));
        // a silence between them is a gap also where no space was written
        let has_gap = !known.0.is_empty() && !goes_on && now[0] != SPACE;
        let gap = &[SPACE][..usize::from(has_gap)];
        let own = match &found {
            Some(f) if was_read => f.times.clone(),
            _ => self.letter_times(now),
        };
        let tokens = [known.0, gap, now].concat();
        let times = [known.1, &[0.0][..gap.len()], &own].concat();
        let (border, n) = (known.0.len(), known.0.len() + gap.len());
        let line = slow::Line {
            tokens: &tokens,
            times: &times,
            whole: [begins, self.whole[1] || tail.owes_space],
        };
        let is_given = |at: usize, call: u32| {
            let given = self.given(&now[..at.saturating_sub(n)], &own, evidence, false);
            given.0.contains(&call)
        };
        let mut cuts = calls.cuts(&line, is_given);
        // the words that are cut above have no stroke, so no place comes twice
        if self.reader.cfg.strokes {
            cuts.extend(calls.strokes(&line));
            cuts.sort_unstable();
        }
        // letters at two tones may be of two stations
        let is_mixed = self.clip.as_ref().is_some_and(|c| c.other_hz.is_some());
        if is_mixed && cuts.iter().any(|at| *at > border) || !cuts.is_empty() && !self.may_change()
        {
            cuts.clear();
        }
        let joined = border > 0 && !goes_on && cuts.contains(&border);
        cuts.retain(|at| *at >= n);
        let adds = is_left && !joined;
        if cuts.is_empty() && !adds {
            return (found, joined && !self.goes_on);
        }
        let mut out = found.unwrap_or_else(|| self.with_spaces(text));
        let has_times = out.times.len() == out.tokens.len();
        for at in cuts.iter().rev().map(|at| at - n) {
            out.apart &= at > 0;
            out.tokens.remove(at);
            if has_times {
                out.times.remove(at);
            }
        }
        if adds {
            out.begin_apart();
        }
        (Some(out), joined && !self.goes_on)
    }

    /// Whether the last word of the text `now` may be the first piece of a callsign of a slow hand that the next text goes on with; `None` = it is over. `times`, `evidence`
    /// as in [`Job::given`], `written_s` = when the last letter was written.
    fn opened(
        &self,
        now: &[u8],
        times: &[f64],
        evidence: Option<&[(f64, f64)]>,
        written_s: f64,
        carried: Option<(u8, f64)>,
    ) -> Option<Opened> {
        let calls = self.reader.slow_calls().filter(|_| self.has_tongue())?;
        let spaced = now.last() == Some(&SPACE);
        let (next, next_s) = match self.end {
            // the word that waits is the next one
            End::Inside(_) if spaced && carried.is_some() => {
                (carried.map(|c| c.0), carried.map_or(0.0, |c| c.1))
            }
            End::Inside(Some((row, t))) if t != SPACE && spaced => (Some(t), out_time(row)),
            End::Silence => (None, out_time(self.rows[1])),
            _ => return None,
        };
        // a text that is only a space stays: one that is taken away whole ends a word on the screen
        let text = &now[..now.len() - usize::from(spaced)];
        if !has_letter(text) || text.last() == Some(&SPACE) {
            return None;
        }
        let (word, word_times) =
            self.full_word(text, times.get(..text.len()).unwrap_or_default())?;
        let until_s = word_times.last().copied().unwrap_or(written_s) + LONGEST_GAP_S;
        let given = || self.given(text, times, evidence, false).0;
        // where no space was written none comes and goes on the screen
        let is_digit = next.is_some_and(|t| decode(&[t]).bytes().all(|b| b.is_ascii_digit()));
        let is_likely = !spaced || is_digit || self.is_call_likely(calls, text);
        let goes_on = next_s <= until_s && calls.may_go_on(&word, next, &given(), is_likely);
        (goes_on && self.may_change()).then_some(Opened { spaced, until_s })
    }

    /// Whether the word before the last one of the line that ends with `text` tells that a callsign comes ([`Slow::calls_follow`]); the last word is empty after a space.
    fn is_call_likely(&self, calls: slow::Slow, text: &[u8]) -> bool {
        let at = text.iter().rposition(|t| *t == SPACE);
        let first = &text[..at.unwrap_or(0)];
        if let Some(last) = first.iter().rposition(|t| *t != SPACE) {
            let word = self.full_word(&first[..=last], &[]);
            return word.is_some_and(|(word, _)| calls.calls_follow(&word));
        }
        if !self.same_line || self.was_cut {
            return false;
        }
        let before = self.text_before();
        match before.full_word.as_deref() {
            // the last word began in the text before, or that one ended with a space
            _ if at.is_none() && self.goes_on && !before.space => before.is_call_likely,
            Some([]) => before.is_call_likely,
            word => word.is_some_and(|word| calls.calls_follow(word)),
        }
    }

    /// The start of the first word of the text `now` in the text before, with its times, and whether that word begins in one of the two. The last word of the text before
    /// counts when no silence and no space lies after it. `before` = where that text ends.
    fn known_start<'a>(&self, now: &[u8], before: &'a Tail) -> (Timed<'a>, bool) {
        match (&before.full_word, self.goes_on) {
            _ if before.space => ((&[], &[]), true),
            (Some(word), true) if !self.was_cut => ((word, &before.times), true),
            _ => {
                let is_apart = now.first() == Some(&SPACE);
                ((&[], &[]), is_apart || self.whole_words()[0])
            }
        }
    }

    /// The text `found`, or `text` when there is none, in a conversation with the wrong copies put right of the callsigns that it has given ([`copies`]); `None` = there is
    /// none. `was`, `times`, `evidence` as in [`Job::given`]; `tail` = where the text ends, which gets the words that were seen.
    fn with_right_copies(
        &self,
        found: &Option<Text>,
        text: &[u8],
        (was, times): Timed,
        evidence: Option<&[(f64, f64)]>,
        opened: &Option<Opened>,
        tail: &mut Tail,
    ) -> Option<Text> {
        let copies = (self.reader.copies()).filter(|_| self.gives_calls())?;
        let now = found.as_ref().map_or(text, |f| &f.tokens);
        let before = self.text_before();
        tail.seen = match self.keeps_tongue {
            true => before.seen.clone(),
            false => Seen::default(),
        };
        tail.seen.as_read.clear();
        if now.is_empty() {
            return None;
        }
        let (mut known, mut begins) = self.known_start(now, before);
        let is_apart = before.space || now[0] == SPACE;
        if known.0.is_empty() && !is_apart && self.same_line && !self.was_cut {
            // a silence without a space: on the screen the word goes on
            begins = before.full_word.is_some();
            if let Some(word) = &before.full_word {
                known = (word, &before.times);
            }
        }
        if self.was_cut {
            tail.seen.is_open = false;
        } else if known.0.is_empty() && begins {
            // the last word of the text before did not go on
            copies.close(&mut tail.seen, before.full_word.as_deref());
        }
        let is_held = opened.as_ref().is_some_and(|o| o.spaced);
        let line = copies::Line {
            known: known.0,
            now,
            begins,
            ends: self.over || tail.owes_space || is_held,
            goes_on: self.end != End::Stream,
        };
        let edits = copies.edits(&line, &mut tail.seen, |to| {
            // the same place in the text without the joins
            let letters = now[..to].iter().filter(|t| **t != SPACE).count();
            let mut places = (0..was.len()).filter(|i| was[*i] != SPACE);
            let at = places.nth(letters).unwrap_or(was.len());
            self.given(&was[..at], times, evidence, false).0
        });
        if edits.is_empty() || !self.may_change() {
            return None;
        }
        let mut out = match found {
            Some(f) => Text {
                tokens: f.tokens.clone(),
                times: f.times.clone(),
                ..*f
            },
            None => self.as_it_is(text),
        };
        let word = last_word(now);
        let last_from = now.len() - word.len();
        if edits.iter().any(|e| e.at() >= last_from) {
            // the letters of the reading, for one that the network writes late; and no evidence for the callsign
            tail.seen.as_read = word.to_vec();
            tail.least = 0.0;
        }
        for edit in edits.iter().rev() {
            edit.make(&mut out.tokens, &mut out.times);
        }
        tail.word = last_word(&out.tokens).to_vec();
        Some(out)
    }

    /// The text of the network, which nobody reads again, with a space between words that were written without one, and with its callsigns
    /// put right when the network is sure of them; `None` = it stays as it is.
    fn right(&self, text: &[u8]) -> Option<Text> {
        let whole = self.whole_words();
        if !self.sure {
            return Some(Text {
                tokens: self.reader.divided(text, whole)?,
                ..Text::default()
            });
        }
        let chances = self.chances();
        let net = self.own_net();
        let tokens =
            self.knows()
                .put_right_part(net, self.from, text, chances, whole, self.behind)?;
        Some(Text {
            times: self.word_times(&tokens),
            tokens,
            second: true,
            apart: false,
        })
    }

    /// The text of the second reading, and where it ends; `None` when it does not take the place of `text`.
    fn again(&self, text: &[u8], reading: &Reading) -> Option<(Text, Tail)> {
        let first = self.clip.as_ref()?.first;
        let before = self.tail_before();
        let spaced = text.last() == Some(&SPACE);
        let begins: Vec<bool> = reading.chars.iter().map(|c| c.starts_word).collect();
        let (mut found, mut tail, later) =
            self.part_with(&reading.chars, &begins, first, before, spaced);
        let is_better = match self.sure {
            // what the network has made of two stations tells nothing about ours
            _ if reading.apart_hz.is_some() => true,
            true => self.is_better(text, reading, &found.tokens),
            false => self.is_as_long(text, reading, &found.tokens),
        };
        let is_likely =
            self.is_moved(&reading.chars, first, before) || self.is_likely(text, &found.tokens);
        // only its spaces change here, whatever was compared before
        if let Some(talk) = self.call_spaces() {
            let begins = talk.begins(&reading.chars, later, self.is_heard());
            (found, tail, _) = self.part_with(&reading.chars, &begins, first, before, spaced);
        }
        // an empty second opinion says that nobody has sent the letters
        found.second = !self.is_there(text, &found.tokens, &reading.chars, first, before);
        (is_better && is_likely).then_some((found, tail))
    }

    /// Whether nothing is left of `text` in the text `found` of a reading only because the text before, which ends at `before`, has all its letters:
    /// they were sent, but the network wrote them late (T67.33e). `first` as in [`Job::part_with`].
    fn is_there(
        &self,
        text: &[u8],
        found: &[u8],
        chars: &[SecondChar],
        first: u64,
        before: &Tail,
    ) -> bool {
        let letters = |t: &[u8]| t.iter().filter(|t| **t != SPACE).count();
        let taken = |c: &&SecondChar| before.has(c, first) && !self.before.has(c, first);
        letters(found) == 0 && (1..=chars.iter().filter(taken).count()).contains(&letters(text))
    }

    /// Whether the text before, which ends at `before`, has a letter of a reading that the network writes in this stretch, or has left one to
    /// it that the network wrote there: the stretch has other letters than its text then. `first` as in [`Job::part_with`].
    fn is_moved(&self, chars: &[SecondChar], first: u64, before: &Tail) -> bool {
        chars.iter().any(|c| {
            let [told, own] = [before, &self.before].map(|t| t.has(c, first));
            told != own
        })
    }

    /// Whether the text may be one by hand that comes through the CW filter of a receiver, or is read in short parts. The noise is known less
    /// well there, and so is where a sign or a word ends.
    fn with_care(&self) -> bool {
        self.reader.cfg.by_hand && (self.behind || self.short)
    }

    /// Whether the text `found` of a reading is not much less likely than `text`, by what the network has heard and as a text together.
    /// Only by hand behind the CW filter of a receiver, and when the network is nearly sure of `text`.
    fn is_likely(&self, text: &[u8], found: &[u8]) -> bool {
        if !(self.behind && self.with_care()) || self.confidence < NEARLY_SURE {
            return true;
        }
        let rows = &self.own_net()[self.from * VOCAB..];
        let heard = |t: &[u8]| f64::from(ctc_log_prob(rows, trimmed(t)));
        let chances = self.chances();
        heard(found) - heard(text) + self.knows().likelier(found, text, chances) >= LEAST_LIKELY
    }

    /// Whether the text `found` of a reading is about as long as `text`, of which the network is not sure: one of a hand with far fewer letters
    /// is that of a fast weak station, read as a slow one. Only by hand; a text without a letter says that nobody sent.
    fn is_as_long(&self, text: &[u8], reading: &Reading, found: &[u8]) -> bool {
        let letters = |t: &[u8]| t.iter().filter(|t| **t != SPACE).count();
        let (had, has) = (letters(text), letters(found));
        let fewer = had.saturating_sub(has);
        !self.reader.cfg.by_hand
            || reading.class == MACHINE
            || has == 0
            || fewer < 2
            || 4 * fewer <= had + 1
    }

    /// Whether the text `found` of a reading takes the place of `text`, of which the network is sure. It knows the letters: of a machine
    /// there is nothing to put right, and of a hand the reading has to have three of four of them, or it is that of another station, no
    /// word of two letters may go (one letter at the border may be in the text beside it), and its words must not be much less likely.
    fn is_better(&self, text: &[u8], reading: &Reading, found: &[u8]) -> bool {
        let letters: Vec<u8> = text.iter().copied().filter(|t| *t != SPACE).collect();
        reading.class != MACHINE
            && 4 * missing(&letters, &reading.chars) <= letters.len() + 1
            && found.iter().filter(|t| **t != SPACE).count() + 1 >= letters.len()
            && self.knows().likelier(found, text, self.chances()) >= -self.reader.cfg.sure_loss
    }

    /// What the reading of the sound is made of; `text` is that of the network with its context.
    fn order<'a>(&'a self, sound: &'a Clip, text: &'a [u8]) -> Order<'a> {
        let heard = (self.rows[0] - sound.first) as usize;
        // the words at a border are whole there, but not the first and the last one
        let (text, whole) = match &self.heard {
            Some((text, [before, after])) => (
                &text[..],
                [self.whole[0] && !before, self.whole[1] && !after],
            ),
            None => (text, self.whole),
        };
        Order {
            audio: Cow::Borrowed(&sound.audio),
            net: Cow::Borrowed(&self.net[(self.from - heard) * VOCAB..]),
            text: Cow::Borrowed(text),
            tone_hz: sound.tone_hz,
            other_hz: sound.other_hz,
            whole,
            sure: self.sure,
            one_station: self
                .one_station
                .then(|| self.rows.map(|r| r.saturating_sub(sound.first) as usize)),
            tuned_hz: sound.tuned_hz,
            apart_hz: self.apart_before(),
            chances: self.chances().map(Cow::Borrowed),
            station: self.station_before().filter(|_| self.short),
        }
    }

    /// The part of a reading that belongs to the stretch, and where it ends (without its last word). The clip of `chars` begins with the row `first`, the
    /// text before the stretch ends at `before`; `begins` = whether a word begins with each of them; `spaced` = the text of the network with its context ends with a space.
    ///
    /// For the network a slow station is silent inside a transmission as well, because it writes a character when it is over.
    /// [`Job::with_care`] such a silence loses no space, and the start of a character that goes on after it is left to the next stretch.
    ///
    /// A space stands before those characters for which `begins` holds; which of them belong to the stretch does not depend on it. The last value is the number of
    /// the first one after the stretch.
    fn part_with(
        &self,
        chars: &[SecondChar],
        begins: &[bool],
        first: u64,
        before: &Tail,
        spaced: bool,
    ) -> (Text, Tail, Option<usize>) {
        let clip_s = clip_time(first);
        let by_hand = self.reader.cfg.by_hand;
        let with_care = self.with_care();
        let mut text = Text {
            second: true,
            ..Text::default()
        };
        let mut tail = Tail {
            owes_space: false,
            ..before.clone()
        };
        // the character before the first one, and the one after the last one
        let (mut earlier, mut later) = (None, None);
        for (i, c) in chars.iter().enumerate() {
            let dot_s = dot_s(c);
            let ends_word = chars.get(i + 1).is_none_or(|n| n.starts_word);
            let mid_s = clip_s + (c.start_s + c.end_s) / 2.0;
            let written_s = clip_s + c.end_s + WRITTEN_DOTS * dot_s;
            // the text before tells what it has already
            let is_due =
                !by_hand && !self.goes_on && written_s <= self.done_s - due_s(dot_s, ends_word);
            let is_before = before.has(c, first) || is_due;
            if text.tokens.is_empty() && is_before {
                earlier = Some(i);
                continue;
            }
            // the character that the network writes next may be long over: a hand has longer gaps
            let is_next = by_hand
                && matches!(self.end, End::Inside(Some((_, t))) if t == c.token)
                && mid_s > self.own.written_s;
            // the start of a character that goes on after the end of the clip, read as one of its own
            let is_open = with_care
                && self.end == End::Silence
                && mid_s > self.own.written_s
                && chars.get(i + 1).is_some_and(|n| {
                    let mid_s = clip_s + (n.start_s + n.end_s) / 2.0;
                    let written_s = clip_s + n.end_s + WRITTEN_DOTS * dot_s;
                    !n.starts_word
                        && n.start_s - c.end_s < PARTS_GAP_DOTS * dot_s
                        && self.is_later(mid_s, written_s, dot_s, true)
                });
            if is_next || is_open || self.is_later(mid_s, written_s, dot_s, ends_word) {
                later = Some(i);
                break;
            }
            let starts_word = match (text.tokens.is_empty(), self.goes_on, earlier) {
                (false, _, _) => begins[i],
                (true, false, _) => self.opens && !(with_care && before.space),
                (true, true, _) if before.space => false,
                (true, true, Some(_)) => begins[i],
                // the reading does not know what is before it
                (true, true, None) => {
                    let gap_s = clip_s + c.start_s - before.written_s + WRITTEN_DOTS * dot_s;
                    self.opens || gap_s > WORD_GAP_DOTS * dot_s
                }
            };
            if starts_word {
                let at = text.times.last().copied().unwrap_or(written_s);
                text.push(SPACE, at);
            }
            text.push(c.token, written_s);
            (tail.written_s, tail.space, tail.dot_s) = (written_s, false, dot_s);
        }
        let gap = later.map(|i| begins[i]);
        let space = match self.end {
            // the network writes it at the start of the next stretch
            End::Inside(Some((_, SPACE))) => false,
            End::Inside(Some(_)) => gap.unwrap_or(self.own.space),
            End::Inside(None) => gap.unwrap_or(true) && self.own.space,
            End::Silence if with_care && !text.tokens.is_empty() => {
                self.own.space || gap.unwrap_or(spaced)
            }
            _ => self.own.space || text.tokens.is_empty() && self.opens,
        };
        let has_space = tail.space && self.goes_on;
        // the next part hears both sides of the gap; a space that the network has written is on the screen already and stays there
        let is_left = self.short
            && !self.own.space
            && matches!(self.end, End::Inside(Some((_, t))) if t != SPACE)
            && !text.tokens.is_empty();
        // an empty text hands on the space that it was left itself
        tail.owes_space = match text.tokens.is_empty() {
            true => before.owes_space && !space,
            false => is_left && space && !has_space,
        };
        if space && !has_space && !is_left {
            let at = text.times.last().copied();
            text.push(SPACE, at.unwrap_or(out_time(self.rows[0])));
            tail.space = true;
        }
        (text, tail, later)
    }

    /// Whether a character of a reading comes after the stretch: the middle of its sound, when the network would have written it, and
    /// its dot (s).
    ///
    /// The network writes a character three dots after its end, which is when the next one begins, and a space within a dot after the
    /// start of the next word or soon after the character before it. The limits lie in the middle between the characters. After a silence
    /// the network has not written the character for so long that one that is due is about to come: the next stretch begins with it.
    fn is_later(&self, mid_s: f64, written_s: f64, dot_s: f64, ends_word: bool) -> bool {
        let last_s = out_time(self.rows[1]);
        let late_s = if ends_word { LATE_DOTS * dot_s } else { 0.0 };
        match self.end {
            End::Inside(Some((row, SPACE))) => mid_s > out_time(row) - 2.5 * dot_s,
            End::Inside(Some((row, token))) => {
                let next_s = out_time(row);
                let start_s = next_s - (WRITTEN_DOTS + dots(token)) * dot_s;
                written_s + late_s > next_s - 2.0 * dot_s || mid_s > start_s - 1.5 * dot_s
            }
            End::Inside(None) => {
                written_s > (last_s - late_s).max(self.own.written_s + 2.0 * dot_s)
            }
            End::Silence => written_s > last_s - due_s(dot_s, ends_word),
            End::Stream => false,
        }
    }
}

impl SecondReader {
    /// The second reading of a sound. When the station may be at two tones, the letters of the text tell at which: it is the station that
    /// the network has heard ([`is_other`]). The second tone is not tried when the reading at the first one has nearly all of them.
    pub(super) fn make(&self, order: &Order) -> Option<Reading> {
        let words = decode(whole_words(&order.text, order.whole));
        let read = |tone_hz| {
            let clip = self.prepare(&order.audio, tone_hz).ok()?;
            if !clip.is_readable() {
                return None;
            }
            if let Some(part) = order.one_station {
                let is_there = self.has_other_station(&clip, part);
                // it was there a moment ago, or the channel was drawn away
                let is_moved = (tone_hz + clip.offset_hz - order.tuned_hz).abs() > DRAWN_HZ;
                if is_there || order.apart_hz.is_some() || is_moved {
                    let reading = self.read_without_other(order, &clip, part, is_there);
                    if is_there || reading.is_some() {
                        return reading;
                    }
                }
            }
            let (words, chances) = (words.trim(), order.chances.as_deref());
            let how = [order.whole[1], order.sure];
            self.read_part(&clip, &order.net, words, chances, how, order.station)
                .ok()
        };
        let one = read(order.tone_hz)?;
        let Some(other_hz) = order.other_hz.filter(|_| one.apart_hz.is_none()) else {
            return Some(one);
        };
        let letters: Vec<u8> = order.text.iter().copied().filter(|t| *t != SPACE).collect();
        if 8 * missing(&letters, &one.chars) <= letters.len() {
            return Some(one);
        }
        let other = read(other_hz).filter(|other| is_other(&letters, &one.chars, &other.chars));
        Some(other.unwrap_or(one))
    }
}

impl SecondReader {
    /// The reading of a sound in which another station sends at the same time close to ours, in the rows `part` too: that one is taken out first. The
    /// network has heard both, so its rows and its text tell nothing. `None` when it is not clear that there are two.
    fn read_without_other(
        &self,
        order: &Order,
        clip: &super::Prepared,
        part: [usize; 2],
        is_there: bool,
    ) -> Option<Reading> {
        const ROW: usize = ROW_SAMPLES as usize / BB_DECIM;
        let near_hz = order.apart_hz.unwrap_or([order.tuned_hz, 0.0]);
        let from = part[0].saturating_sub(APART_BEFORE) * ROW;
        let part = part.map(|row| row * ROW);
        let (clean, tones_hz) = self.without_other(clip, near_hz, part, from, is_there)?;
        let (chances, how) = (order.chances.as_deref(), [order.whole[1], false]);
        let mut reading = self
            .read_part(&clean, &[], "", chances, how, order.station)
            .ok()?;
        for c in &mut reading.chars {
            c.start_s += from as f64 / FB;
            c.end_s += from as f64 / FB;
        }
        reading.apart_hz = Some(tones_hz);
        Some(reading)
    }
}

/// What a reading tells about the station; `None` when it has too few characters.
fn station_of(reading: &Reading) -> Option<Station> {
    let wpm = speed(&reading.chars).filter(|_| reading.chars.len() >= STATION_CHARS)?;
    let class = reading.class;
    Some(Station { wpm, class })
}

/// When a clip begins whose first row is `first` (s, the time of the channel).
fn clip_time(first: u64) -> f64 {
    (first * ROW_SAMPLES) as f64 / f64::from(FS)
}

/// The dot of a character of a reading (s); 0 when its speed is not known.
fn dot_s(c: &SecondChar) -> f64 {
    if c.wpm > 0.0 {
        1.2 / c.wpm
    } else {
        0.0
    }
}

/// How long before the end of a silence a character may be due that the network writes after it (s): a dot, and more for the last one
/// of a word.
fn due_s(dot_s: f64, ends_word: bool) -> f64 {
    dot_s * if ends_word { LATE_DOTS } else { 1.0 }
}

/// The words of a text that are whole: `begins` = whether the first one begins in it, `ends` = whether the last one ends in it.
fn whole_words(text: &[u8], [begins, ends]: [bool; 2]) -> &[u8] {
    let space = |t: &u8| *t == SPACE;
    let from = match begins {
        true => 0,
        false => text.iter().position(space).unwrap_or(text.len()),
    };
    let text = &text[from..];
    match ends {
        true => text,
        false => &text[..text.iter().rposition(space).unwrap_or(0)],
    }
}

/// Whether the station that the network has heard is that of the reading `other`, at the tone of the first letter, and not that of `one`, at the
/// tone of the last one. `letters` = those of the network.
///
/// The one with more of its letters is it, with an exception: a station that alone has the first ones, a third of all. The channel was
/// listening to it when a stronger one came close, drew the channel away and covered the rest: most letters may be of that one.
fn is_other(letters: &[u8], one: &[SecondChar], other: &[SecondChar]) -> bool {
    let start = &letters[..(letters.len() / 3).max(3).min(letters.len())];
    if 4 * missing(start, other) <= start.len() && 2 * missing(start, one) > start.len() {
        return true;
    }
    missing(letters, other) < missing(letters, one)
}

/// How many of these letters a reading has not: the least number of changes that make them a part of it.
fn missing(letters: &[u8], reading: &[SecondChar]) -> usize {
    // the part may begin and end anywhere
    let mut row = vec![0; reading.len() + 1];
    for (i, x) in letters.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in reading.iter().enumerate() {
            let changed = corner + usize::from(*x != y.token);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row.into_iter().min().unwrap_or(0)
}

/// The token that a row shows.
fn token(row: &[f32]) -> u8 {
    let mut best = 0;
    for (i, v) in row.iter().enumerate() {
        if *v > row[best] {
            best = i;
        }
    }
    best as u8
}

/// How long the character that a row shows takes at [`SLOW_WPM`] (s); 0 for none and for a space.
fn length_s(row: &[f32]) -> f64 {
    dots(token(row)) * 1.2 / SLOW_WPM
}

/// The times (s) of the tokens of `text`, which is the text of these rows (the first is the row `start` of the channel) with some other
/// letters and some of its words divided or joined: each has the one of the first letter of its word, or of the letter whose place it takes.
/// Empty when there is no letter.
fn word_times(rows: &[f32], start: u64, text: &[u8]) -> Vec<f64> {
    let mut chars = written(rows, start, 1.0);
    chars.retain(|c| c.token != SPACE);
    let raw: Vec<u8> = chars.iter().map(|c| c.token).collect();
    let mut letters = text.to_vec();
    letters.retain(|t| *t != SPACE);
    let Some(latest) = chars.len().checked_sub(1).filter(|_| !letters.is_empty()) else {
        return Vec::new();
    };
    let same = match_map(&raw, &letters);
    // the words, the letters of the text in them, and the first letter of the rows that none of them has
    let (mut words, mut n, mut free) = (Vec::new(), 0, 0);
    for word in text.split(|t| *t == SPACE).filter(|w| !w.is_empty()) {
        let own = &same[n..n + word.len()];
        n += word.len();
        let mut kept = own.iter().enumerate().filter_map(|(k, i)| Some((k, (*i)?)));
        let first = kept
            .next()
            .map_or(free, |(k, i)| i.saturating_sub(k).max(free));
        words.push(chars[first.min(latest)].time_s);
        free = own.iter().flatten().last().map_or(free, |i| i + 1);
    }
    let (mut n, mut inside) = (0, false);
    let time = |t: &u8| {
        n += usize::from(inside && *t == SPACE);
        inside = *t != SPACE;
        words.get(n).or(words.last()).copied()
    };
    text.iter().filter_map(time).collect()
}

/// The characters that the rows give; the first is the row `start` of the channel.
fn written(rows: &[f32], start: u64, temperature: f32) -> Vec<DecodedChar> {
    let mut greedy = GreedyCtc::with_temperature(temperature);
    let mut chars = Vec::new();
    for (j, row) in (start..).zip(rows.as_chunks::<VOCAB>().0) {
        greedy.push(j, row, &mut chars);
    }
    greedy.flush(&mut chars);
    chars
}

/// How much later each letter was written than the one before it (s); the first one later than `before_s`, the last one of the text before.
fn steps_of(chars: &[DecodedChar], before_s: f64) -> Vec<(f64, u8)> {
    let mut last_s = before_s;
    let letters = chars.iter().filter(|c| c.token != SPACE);
    letters
        .map(|c| (c.time_s - std::mem::replace(&mut last_s, c.time_s), c.token))
        .collect()
}

/// The mean confidence of characters without the spaces, 0 without any.
fn mean(chars: &[DecodedChar]) -> f64 {
    let sure: Vec<f64> = chars
        .iter()
        .filter(|c| c.token != SPACE)
        .map(|c| f64::from(c.confidence))
        .collect();
    sure.iter().sum::<f64>() / sure.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        audio, audio_by_hand, keyed, keyed_by_hand, reader, sound as sound_of,
    };
    use super::super::SecondConfig;
    use super::*;
    use cw_core::morse;
    use cw_core::token::{encode, BLANK};

    /// A row of the network that gives the probability `p` to a token and the rest to the blank.
    fn row(token: u8, p: f32) -> Vec<f32> {
        let mut r = vec![-30.0; VOCAB];
        r[usize::from(BLANK)] = (1.0 - p).max(1e-6).ln();
        r[usize::from(token)] = p.ln();
        r
    }

    /// The reading of the sound of a job for this text of the network.
    fn heard(job: &Job, text: &[u8]) -> Reading {
        let sound = job.clip.as_ref().unwrap();
        job.reader.make(&job.order(sound, text)).unwrap()
    }

    impl Job {
        /// [`Job::part_with`] with the words of the characters themselves.
        fn part(
            &self,
            chars: &[SecondChar],
            first: u64,
            before: &Tail,
            spaced: bool,
        ) -> (Text, Tail) {
            let begins: Vec<bool> = chars.iter().map(|c| c.starts_word).collect();
            let (text, tail, _) = self.part_with(chars, &begins, first, before, spaced);
            (text, tail)
        }
    }

    /// The tokens of a text, with the spaces at its ends.
    fn row_of(text: &str) -> Vec<u8> {
        let token = |c: char| match c {
            ' ' => SPACE,
            c => encode(&c.to_string()).unwrap()[0],
        };
        text.chars().map(token).collect()
    }

    /// The settings with the space of a long silence (T67.23).
    fn spaces_silence() -> SecondConfig {
        SecondConfig {
            silence_space: true,
            ..SecondConfig::default()
        }
    }

    fn sound() -> Sound {
        Sound::new(
            Arc::new(reader(spaces_silence(), &[])),
            HeardCalls::default(),
            1.0,
        )
    }

    /// The rows of a network that writes `text`, each sign three dots after its end in `audio(text, ..)`, and one second more.
    fn written(text: &str) -> Vec<Vec<f32>> {
        written_with(text, 0.1)
    }

    /// The same: it writes a space `space_s` after the character before.
    fn written_with(text: &str, space_s: f64) -> Vec<Vec<f32>> {
        let (_, marks) = keyed(text, 25);
        let mut ends = marks.iter().map(|m| m.1 as f64 / 500.0);
        let last_s = marks.last().unwrap().1 as f64 / 500.0;
        let mut rows = vec![row(BLANK, 1.0); ((last_s + 1.0) / 0.016) as usize];
        let mut at = 0.0;
        for t in encode(text).unwrap() {
            let n = morse::pattern(t).map_or(0, str::len);
            at = ends
                .by_ref()
                .take(n)
                .last()
                .map_or(at + space_s, |e| e + 0.15);
            rows[((at - out_time(0)) / 0.016).ceil() as usize] = row(t, 0.9);
        }
        rows
    }

    #[test]
    fn the_confidence_is_the_mean_of_the_characters_without_spaces() {
        let [e, t] = [encode("E").unwrap()[0], encode("T").unwrap()[0]];
        let rows = [row(e, 0.9), row(BLANK, 1.0), row(SPACE, 0.6), row(t, 0.7)].concat();
        let mean =
            |rows: &[f32], temperature: f32| super::mean(&super::written(rows, 0, temperature));
        assert!((mean(&rows, 1.0) - 0.8).abs() < 1e-3);
        // a higher temperature makes the network less sure, and without a character it is sure of nothing
        assert!(mean(&rows, 2.0) < 0.79);
        assert!(mean(&row(SPACE, 0.99), 1.0).abs() < 1e-12);
        assert!(mean(&[], 1.0).abs() < 1e-12);
    }

    #[test]
    fn the_first_character_makes_the_margin_longer() {
        // at 15 WPM a dot takes 0.08 s; "Q" has 13 of them
        let length = |s: &str| length_s(&row(encode(s).unwrap()[0], 0.9));
        assert!((length("E") - 0.08).abs() < 1e-9);
        assert!((length("Q") - 13.0 * 0.08).abs() < 1e-9);
        assert!(length_s(&row(SPACE, 0.9)).abs() < 1e-9);
        assert!(length_s(&row(BLANK, 1.0)).abs() < 1e-9);
        // the longest one fits
        let margin = |s: &str| ((BACK_S + length(s)) / 0.016) as usize;
        assert!(["0", "?", ","].iter().all(|s| margin(s) <= BEFORE_ROWS));
    }

    #[test]
    fn a_text_ends_after_its_last_character_and_before_or_after_a_space() {
        let e = encode("E").unwrap()[0];
        let tail = |t: &[u8]| {
            let rows: Vec<f32> = t.iter().flat_map(|t| row(*t, 0.9)).collect();
            Tail::of(&super::written(&rows, 100, 1.0))
        };
        let same = |a: Tail, row: u64, space: bool| {
            assert!(
                (a.written_s - out_time(row)).abs() < 1e-9 && a.space == space,
                "{a:?}"
            );
        };
        same(
            tail(&[BLANK, SPACE, BLANK, e, SPACE, SPACE, BLANK]),
            103,
            true,
        );
        same(tail(&[BLANK, e, SPACE, e, BLANK]), 103, false);
        for (t, space) in [
            (&[BLANK; 3][..], false),
            (&[BLANK, SPACE], true),
            (&[], false),
        ] {
            let t = tail(t);
            assert!(t.written_s == f64::NEG_INFINITY && t.space == space);
        }
    }

    #[test]
    fn only_words_that_are_whole_are_told_to_the_reader() {
        let words = |s: &str, whole: [bool; 2]| decode(whole_words(&encode(s).unwrap(), whole));
        assert_eq!(words("CQ DE K1", [true, true]), "CQ DE K1");
        assert_eq!(words("CQ DE K1", [false, true]).trim(), "DE K1");
        assert_eq!(words("CQ DE K1", [true, false]).trim(), "CQ DE");
        assert_eq!(words("CQ DE K1", [false, false]).trim(), "DE");
        for whole in [[false, true], [true, false], [false, false]] {
            assert_eq!(words("K1ABC", whole), "");
        }
    }

    /// Where the rows can be cut: in the middle of the blanks between two tokens.
    fn gaps(rows: &[Vec<f32>]) -> Vec<usize> {
        let at: Vec<usize> = (0..rows.len())
            .filter(|j| token(&rows[*j]) != BLANK)
            .collect();
        let middle = |w: &[usize]| w[0] + 1 + (w[1] - w[0] - 1).div_ceil(2);
        at.windows(2)
            .filter(|w| w[1] > w[0] + 1)
            .map(middle)
            .collect()
    }

    /// The texts of a channel whose rows are cut at `cuts`, part by part; `end` = how the last one ends.
    fn texts(
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
        cuts: &[usize],
        end: End,
    ) -> Vec<String> {
        texts_of(false, reader, sound, rows, cuts, end)
    }

    /// [`texts`], also for short parts (`parts`), which hear 40 rows after their end.
    fn texts_of(
        parts: bool,
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
        cuts: &[usize],
        end: End,
    ) -> Vec<String> {
        told_of(parts, reader, sound, rows, cuts, end).0
    }

    /// The same, and where the last text ends.
    fn told_of(
        parts: bool,
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
        cuts: &[usize],
        end: End,
    ) -> (Vec<String>, Tail) {
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(parts);
        s.push(sound, 600.0, Some(0));
        let mut from = 0;
        let mut out = Vec::new();
        for &to in cuts.iter().chain([&rows.len()]) {
            let next = (to..rows.len()).find(|j| token(&rows[*j]) != BLANK);
            let end = next.map_or(end, |j| End::Inside(Some((j as u64, token(&rows[j])))));
            let part = rows[from..to].concat();
            let later = match parts {
                true => rows[to..(to + 40).min(rows.len())].concat(),
                false => Vec::new(),
            };
            let job = s.stretch(&part, from as u64, to as u64 - 1, end, &later);
            let network: Vec<u8> = super::written(&part, 0, 1.0)
                .iter()
                .map(|c| c.token)
                .collect();
            let read = job.read(&network);
            out.push(decode(&read.map_or(network, |t| t.tokens)));
            from = to;
        }
        let told = s.told.unwrap().recv().unwrap();
        (out, told)
    }

    #[test]
    fn a_text_is_the_same_wherever_it_is_cut() {
        let text = "K1ABC DL2XYZ";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        for space_s in [0.02, 0.1, 0.24] {
            let all = written_with(text, space_s);
            let gaps = gaps(&all);
            assert!(gaps.len() >= 10, "{}", gaps.len());
            for &cut in &gaps {
                // both parts are read again, or only the second, or only the first one
                for sure in [None, Some(0..cut), Some(cut..all.len())] {
                    let mut rows = all.clone();
                    for j in sure.clone().unwrap_or_default() {
                        rows[j] = row(token(&all[j]), 0.99);
                    }
                    for short in [false, true] {
                        let parts = texts_of(short, &reader, &sound, &rows, &[cut], End::Stream);
                        assert_eq!(parts.concat(), text, "{space_s} {cut} {sure:?} {parts:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn no_part_loses_a_character_that_the_network_missed_at_its_edge() {
        let text = "K1ABC DL2XYZ";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        let all = written_with(text, 0.24);
        let at: Vec<usize> = (0..all.len())
            .filter(|j| token(&all[*j]) != BLANK)
            .collect();
        for &missed in at[1..at.len() - 1]
            .iter()
            .filter(|j| token(&all[**j]) != SPACE)
        {
            let mut all = all.clone();
            all[missed] = row(BLANK, 1.0);
            // the gap in which it is missing
            let cut = gaps(&all).into_iter().find(|c| {
                let of = |j: &usize| token(&all[*j]) != BLANK;
                (0..missed).rfind(of) < Some(*c) && Some(*c) <= (missed..all.len()).find(of)
            });
            let cut = cut.unwrap();
            for sure in [None, Some(0..cut), Some(cut..all.len())] {
                let mut rows = all.clone();
                for j in sure.clone().unwrap_or_default() {
                    rows[j] = row(token(&all[j]), 0.99);
                }
                for short in [false, true] {
                    let parts = texts_of(short, &reader, &sound, &rows, &[cut], End::Stream);
                    assert_eq!(parts.concat(), text, "{missed} {cut} {sure:?} {parts:?}");
                }
            }
        }
    }

    /// A reader of conversations with the rule for the spaces of a callsign (T67.59), or without it.
    fn talking(call_spaces: bool, calls: &[&str]) -> Arc<SecondReader> {
        let cfg = SecondConfig {
            call_spaces,
            ..SecondConfig::talk()
        };
        let table = Arc::new(cw_lang::CharTable::every_letter());
        let words = ["DEAR", "DESK", "DESPITE", "ON", "THE"];
        let words = super::super::WordTree::new(words, &table, 0.5);
        Arc::new(reader(cfg, calls).with_talk(table, Arc::new(words)))
    }

    /// [`talking`] with the rule for the callsigns that the conversation has given (T67.60): `given` and `given_evidence`.
    fn giving(given: f64, given_evidence: f64, calls: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(talking(true, calls)).unwrap();
        (r.cfg.given, r.cfg.given_evidence) = (given, given_evidence);
        Arc::new(r)
    }

    #[test]
    fn a_conversation_remembers_the_callsigns_that_it_has_read_with_evidence() {
        let text = "K DE SP9XYZ K1ABC K";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let rows = written(text);
        let given = |r: &Arc<SecondReader>, cuts: &[usize], parts: bool| {
            let (texts, tail) = told_of(parts, r, &sound, &rows, cuts, End::Stream);
            assert_eq!(texts.concat(), text, "{cuts:?}");
            tail.given
        };
        // one of them stands outside the list
        let on = giving(1.0, 60.0, &["SP9XYZ", "SP9XYS"]);
        let known = on.calls.node_of(&encode("SP9XYZ").unwrap()).unwrap();
        for &cut in &gaps(&rows) {
            // also when the border of two parts cuts it
            assert_eq!(given(&on, &[cut], true), [known], "{cut}");
        }
        assert_eq!(given(&on, &[], true), [known]);
        // the network is sure of a text that nobody can read again, or not
        let sure: Vec<Vec<f32>> = rows.iter().map(|r| row(token(r), 0.99)).collect();
        let unread = |rows: &[Vec<f32>]| told_of(true, &on, &[], rows, &[], End::Stream).1.given;
        assert_eq!(unread(&sure), [known]);
        assert!(unread(&rows).is_empty());
        // too little evidence, the rule is off, and it is no conversation
        assert!(given(&giving(1.0, 2000.0, &["SP9XYZ"]), &[], true).is_empty());
        assert!(given(&giving(0.0, 60.0, &["SP9XYZ"]), &[], true).is_empty());
        assert!(given(&on, &[], false).is_empty());
    }

    #[test]
    fn a_conversation_forgets_the_oldest_callsigns_and_those_of_another_one() {
        let names: Vec<String> = (1..9).map(|n| format!("SP{n}XYZ")).collect();
        let calls: Vec<&str> = names.iter().map(String::as_str).collect();
        let reader = giving(0.3, 25.0, &calls);
        let node = |n: usize| reader.calls.node_of(&encode(calls[n]).unwrap()).unwrap();
        let sure = |text: &str| -> Vec<Vec<f32>> {
            let rows = written(text);
            rows.iter().map(|r| row(token(r), 0.99)).collect()
        };
        let given = |rows: &[Vec<f32>], cuts: &[usize]| {
            told_of(true, &reader, &[], rows, cuts, End::Stream).1.given
        };
        // seven of them, and the third one again
        let text = [&calls[..7], &[calls[2]]].concat().join(" ");
        assert_eq!(given(&sure(&text), &[]), [1, 3, 4, 5, 6, 2].map(node));
        // a silence that ends the conversation, and a shorter one
        let two = |silence_s: f64| {
            let silence = vec![row(BLANK, 1.0); (silence_s / 0.016) as usize];
            let first = sure(calls[0]);
            let cuts = [first.len(), first.len() + silence.len()];
            given(&[first, silence, sure(calls[1])].concat(), &cuts)
        };
        assert_eq!(two(5.0), [0, 1].map(node));
        assert_eq!(two(130.0), [1].map(node));
    }

    #[test]
    fn a_callsign_that_the_conversation_has_given_wins_where_the_sound_is_poor() {
        let letters = || "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars();
        let name = |a, b| letters().map(move |c| format!("SP9{a}{b}{c}"));
        let names: Vec<String> = letters()
            .flat_map(|a| letters().flat_map(move |b| name(a, b)))
            .collect();
        let calls: Vec<&str> = names.iter().map(String::as_str).collect();
        let first = "K DE SP9XYZ K";
        // `sent`, the last mark of whose callsign has the level `level`, while the network writes `text`
        let clip = |sent: &str, level: f32, text: &str| {
            let (key, marks) = keyed(sent, 25);
            let mark = marks[marks.len() - 4];
            let mut x = super::super::tests::sound(&key, 0.0, 1);
            x[mark.0 * 16..mark.1 * 16]
                .iter_mut()
                .for_each(|x| *x *= level);
            let noise = cw_testkit::noise(0.1, x.len(), 1);
            x.iter_mut().zip(noise).for_each(|(x, n)| *x += n);
            let mut rows = written(text);
            rows.resize(x.len() / 128, row(BLANK, 1.0));
            (x, rows)
        };
        let read = |given: f64, second: (Vec<f32>, Vec<Vec<f32>>)| {
            let one = clip(first, 1.0, first);
            let n = one.1.len();
            let sound = [one.0, second.0, audio("", 0.05)].concat();
            let rows = [one.1, second.1].concat();
            let reader = giving(given, 60.0, &calls);
            let texts = texts_of(true, &reader, &sound, &rows, &[n], End::Stream);
            assert_eq!(texts[0].trim(), first);
            texts[1].trim().to_string()
        };
        let other = "K DE SP9XYG K";
        // the last dot of the "Z" is hardly there, and the network writes a "G"
        assert_eq!(read(0.0, clip(first, 0.2, other)), other);
        assert_eq!(read(0.5, clip(first, 0.2, other)), first);
        // another station that is heard well keeps its callsign
        assert_eq!(read(0.5, clip(other, 1.0, other)), other);
    }

    /// [`giving`] with the rule for the callsigns of no list (T67.65), or without it; `active` of `calls` are on the air these weeks.
    fn noting(own_calls: bool, calls: &[&str], active: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(giving(0.3, 8.0, calls)).unwrap();
        r.cfg.own_calls = own_calls;
        let tree = super::super::CallTree::new(calls.iter().copied());
        r.calls = Arc::new(tree.with_active(active.iter().copied()));
        Arc::new(r)
    }

    /// The callsigns beside the list in the chances of the stretch that comes after these: texts of a network that is sure, or silences of so many
    /// seconds. `set` sets up the channel.
    fn used_after(
        reader: &Arc<SecondReader>,
        stretches: &[Result<&str, f64>],
        set: impl Fn(&mut Sound),
    ) -> Vec<String> {
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(true);
        set(&mut s);
        let mut from = 0;
        let mut stretch = |stretch: &Result<&str, f64>| {
            let rows = match stretch {
                Ok(text) => sure(text),
                Err(silence_s) => vec![row(BLANK, 1.0); (silence_s / 0.016) as usize],
            };
            let rows = rows.concat();
            let to = from + (rows.len() / VOCAB) as u64;
            let job = s.stretch(&rows, from, to - 1, End::Stream, &[]);
            from = to;
            let network: Vec<u8> = super::written(&rows, 0, 1.0)
                .iter()
                .map(|c| c.token)
                .collect();
            (job, network)
        };
        for part in stretches {
            let (job, network) = stretch(part);
            job.read(&network);
        }
        let (job, _) = stretch(&Ok("K"));
        let beside = job.chances().and_then(Chances::beside);
        beside.map_or_else(Vec::new, |(b, _)| {
            b.calls().iter().map(|c| decode(c)).collect()
        })
    }

    #[test]
    fn a_callsign_of_no_list_counts_after_two_readings_or_one_that_the_network_has() {
        let none = |_: &mut Sound| {};
        let on = noting(true, &["K1ABC"], &[]);
        let one = [Ok("DE SP9XYZ K")];
        // the network has written the word: one reading
        assert_eq!(used_after(&on, &one, none), ["SP9XYZ"]);
        assert!(used_after(&noting(false, &["K1ABC"], &[]), &one, none).is_empty());
        // words that are no callsigns, or are on the list
        assert!(used_after(&on, &[Ok("5NN TU 73 K1ABC DE")], none).is_empty());
        // an active callsign one dot off: two readings
        let near = noting(true, &["SP9XYG"], &["SP9XYG"]);
        assert!(used_after(&near, &one, none).is_empty());
        let two = [Ok("DE SP9XYZ SP9XYZ K")];
        assert_eq!(used_after(&near, &two, none), ["SP9XYZ"]);
        // one that is not on the air does not matter
        let off = noting(true, &["SP9XYG"], &[]);
        assert_eq!(used_after(&off, &one, none), ["SP9XYZ"]);
    }

    #[test]
    fn a_word_near_a_given_callsign_does_not_count_and_of_two_near_ones_the_more_frequent() {
        let none = |_: &mut Sound| {};
        let on = noting(true, &["K1ABC"], &[]);
        // a wrong copy of a callsign of the list that the conversation has given, also read twice
        assert!(used_after(&on, &[Ok("K1ABC K1ABD K1ABD")], none).is_empty());
        for (text, want) in [
            ("SP9XYS SP9XYZ SP9XYZ", "SP9XYZ"),
            ("SP9XYZ SP9XYZ SP9XYS", "SP9XYZ"),
            // as often: the newest
            ("SP9XYZ SP9XYS", "SP9XYS"),
        ] {
            assert_eq!(used_after(&on, &[Ok(text)], none), [want], "{text}");
        }
    }

    #[test]
    fn so_many_words_are_noted_and_so_many_count() {
        let on = noting(true, &["K1ABC"], &[]);
        let names = [
            "K1AAA", "N2BBB", "W3CCC", "G4DDD", "F5EEE", "I6FFF", "OK7GGG", "DL8HHH", "EA9JJJ",
            "LA1KKK", "OH2LLL", "SM3MMM", "ON4NNN", "PA5OOO",
        ];
        let text = names.join(" ");
        let rows = sure(&text);
        let tail = told_of(true, &on, &[], &rows, &[], End::Stream).1;
        let noted: Vec<String> = tail.own.iter().map(|o| decode(&o.word)).collect();
        assert_eq!(noted, names[names.len() - OWN_WORDS..]);
        let mut newest: Vec<&str> = names[names.len() - GIVEN_CALLS..].to_vec();
        newest.sort_by_key(|c| encode(c).unwrap());
        assert_eq!(used_after(&on, &[Ok(&text)], |_| {}), newest);
    }

    #[test]
    fn a_callsign_of_no_list_is_forgotten_with_the_conversation_and_noted_nowhere_else() {
        let none = |_: &mut Sound| {};
        let on = noting(true, &["K1ABC"], &[]);
        let one = "DE SP9XYZ K";
        assert_eq!(used_after(&on, &[Ok(one), Err(5.0)], none), ["SP9XYZ"]);
        assert!(used_after(&on, &[Ok(one), Err(130.0)], none).is_empty());
        // one of many channels, no conversation, and a contest
        let many = |s: &mut Sound| s.one_of_many(true);
        assert!(used_after(&on, &[Ok(one)], many).is_empty());
        assert!(used_after(&on, &[Ok(one)], |s| s.in_parts(false)).is_empty());
        let mut contest = Arc::into_inner(noting(true, &["K1ABC"], &[])).unwrap();
        contest.cfg.by_hand = false;
        assert!(used_after(&Arc::new(contest), &[Ok(one)], none).is_empty());
    }

    /// The clips of a station of no list: `sent` with its last mark of the callsign at the level `level`, while the network writes `text`.
    fn faded(sent: &str, level: f32, text: &str) -> (Vec<f32>, Vec<Vec<f32>>) {
        let (key, marks) = keyed(sent, 25);
        let mark = marks[marks.len() - 4];
        let mut x = super::super::tests::sound(&key, 0.0, 1);
        x[mark.0 * 16..mark.1 * 16]
            .iter_mut()
            .for_each(|x| *x *= level);
        let noise = cw_testkit::noise(0.1, x.len(), 1);
        x.iter_mut().zip(noise).for_each(|(x, n)| *x += n);
        let mut rows = written(text);
        rows.resize(x.len() / 128, row(BLANK, 1.0));
        (x, rows)
    }

    /// A list without the station of [`faded`].
    fn others() -> Vec<String> {
        let letters = || "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars();
        let name = |a| letters().map(move |b| format!("SQ8{a}{b}"));
        letters().flat_map(name).collect()
    }

    /// The texts of two clips, one after the other, and where the second one ends.
    fn read_both(
        reader: &Arc<SecondReader>,
        first: &(Vec<f32>, Vec<Vec<f32>>),
        second: &(Vec<f32>, Vec<Vec<f32>>),
    ) -> ([String; 2], Tail) {
        let sound = [&first.0[..], &second.0, &audio("", 0.05)].concat();
        let rows = [&first.1[..], &second.1].concat();
        let cut = [first.1.len()];
        let (texts, tail) = told_of(true, reader, &sound, &rows, &cut, End::Stream);
        ([0, 1].map(|i| texts[i].trim().to_string()), tail)
    }

    const CALL: &str = "K DE SP9XYZ K";
    const WRONG: &str = "K DE SP9XYG K";

    #[test]
    fn a_callsign_of_no_list_wins_where_the_sound_is_poor() {
        let names = others();
        let calls: Vec<&str> = names.iter().map(String::as_str).collect();
        let [on, off] = [true, false].map(|on| noting(on, &calls, &[]));
        // the last dot of the "Z" is hardly there, and the network writes a "G"
        let weak = faded(CALL, 0.2, WRONG);
        // the reading of the first one, which the network writes as `text`, and then of the weak one
        let both = |r, sent: &str, text: &str| read_both(r, &faded(sent, 1.0, text), &weak);
        // twice clearly
        let twice = "K DE SP9XYZ SP9XYZ K";
        assert_eq!(both(&off, twice, twice).0, [twice, WRONG]);
        assert_eq!(both(&on, twice, twice).0, [twice, CALL]);
        // once, and the network agrees; the reading that was told to expect it does not count without the network
        assert_eq!(both(&off, CALL, CALL).0, [CALL, WRONG]);
        let (texts, tail) = both(&on, CALL, CALL);
        assert_eq!(texts, [CALL, CALL]);
        let noted = |t: &Tail| {
            let all = t.own.iter().map(|o| (decode(&o.word), o.reads, o.net));
            all.collect::<Vec<_>>()
        };
        assert_eq!(noted(&tail), [("SP9XYZ".to_string(), 1, true)]);
        // the network does not agree, and once is not enough
        assert_eq!(both(&on, CALL, WRONG).0, [CALL, WRONG]);
    }

    #[test]
    fn a_callsign_of_no_list_is_the_same_inline_on_threads_and_at_a_desk() {
        let names = others();
        let calls: Vec<&str> = names.iter().map(String::as_str).collect();
        let (clear, weak) = (faded(CALL, 1.0, CALL), faded(CALL, 0.2, WRONG));
        // the two jobs of a channel, with the texts of the network
        let jobs = |reader: Arc<SecondReader>| {
            let mut s = Sound::new(reader, HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            s.push(
                &[&clear.0[..], &weak.0, &audio("", 0.05)].concat(),
                600.0,
                Some(0),
            );
            let mut from = 0;
            [&clear.1, &weak.1].map(|rows| {
                let part = rows.concat();
                let to = from + rows.len() as u64;
                let job = s.stretch(&part, from, to - 1, End::Stream, &[]);
                from = to;
                let network: Vec<u8> = super::written(&part, 0, 1.0)
                    .iter()
                    .map(|c| c.token)
                    .collect();
                (job, network)
            })
        };
        let text = |read: Option<Text>| decode(&read.unwrap().tokens).trim().to_string();
        let inline = jobs(noting(true, &calls, &[])).map(|(job, net)| text(job.read(&net)));
        assert_eq!(inline, [CALL, CALL]);
        let [first, second] = jobs(noting(true, &calls, &[]));
        let threads = std::thread::scope(|scope| {
            // the second one waits for the first one
            let second = scope.spawn(move || text(second.0.read(&second.1)));
            let first = scope.spawn(move || text(first.0.read(&first.1)));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_eq!(threads, inline);
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let here = Arc::into_inner(noting(true, &calls, &[])).unwrap();
        let there = noting(true, &calls, &[]);
        let at_desk = jobs(Arc::new(here.with_desk(Arc::clone(&desk)))).map(|(job, net)| {
            let Step::Waits(mut wait) = job.begin(net) else {
                panic!("it does not wait");
            };
            assert!(desk.answer(there.answer(&desk.take().unwrap())));
            text(wait(Call::Look).unwrap())
        });
        assert_eq!(at_desk, inline);
    }

    /// [`giving`] with the rule for the wrong copies of these callsigns (T67.73), or without it.
    fn mending(given_copies: bool, calls: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(giving(0.3, 25.0, calls)).unwrap();
        r.cfg.given_copies = given_copies;
        Arc::new(r)
    }

    /// The rows of a network that is sure of its text.
    fn sure(text: &str) -> Vec<Vec<f32>> {
        let rows = written(text);
        rows.iter().map(|r| row(token(r), 0.99)).collect()
    }

    #[test]
    fn a_wrong_copy_of_a_callsign_that_was_given_is_put_right_wherever_the_text_is_cut() {
        let text = "K DE SP9XYZ SP9XYS K";
        let calls = ["SP9XYZ"];
        let loud = [audio(text, 0.05), audio("", 0.05)].concat();
        let [on, off] = [true, false].map(|on| mending(on, &calls));
        let whole = "K DE SP9XYZ SP9XYZ K";
        for (sound, rows) in [(&loud[..], written(text)), (&[], sure(text))] {
            let read =
                |r, cuts: &[usize]| texts_of(true, r, sound, &rows, cuts, End::Stream).concat();
            assert_eq!([read(&off, &[]), read(&on, &[])], [text, whole]);
            // the start of the word stands on the screen, and is that of the callsign; the last letter is wrong
            for &cut in &gaps(&rows) {
                assert_eq!(
                    [read(&off, &[cut]), read(&on, &[cut])],
                    [text, whole],
                    "{cut}"
                );
            }
        }
        // no conversation at one station
        let rows = sure(text);
        assert_eq!(texts_of(false, &on, &[], &rows, &[], End::Stream), [text]);
        let mut none = Arc::into_inner(mending(true, &calls)).unwrap();
        none.cfg.given = 0.0;
        assert_eq!(
            texts_of(true, &Arc::new(none), &[], &rows, &[], End::Stream),
            [text]
        );
    }

    /// `SP9XYMI` is `SP9XYZ` with a gap too many: one conversation in two parts, wherever the border lies.
    #[test]
    fn a_wrong_copy_near_in_its_elements_is_put_right_over_two_parts() {
        let text = "K DE SP9XYZ SP9XYMI K";
        let rows = sure(text);
        let [on, off] = [true, false].map(|on| mending(on, &["SP9XYZ"]));
        for (i, &cut) in gaps(&rows).iter().enumerate() {
            let read = |r| texts_of(true, r, &[], &rows, &[cut], End::Stream).concat();
            // behind the "M", which "SP9XYZ" does not have, and before the end of the word
            let new = if i == 17 {
                text
            } else {
                "K DE SP9XYZ SP9XYZ K"
            };
            assert_eq!([read(&off), read(&on)], [text, new], "{i}");
        }
        let read = texts_of(true, &on, &[], &rows, &[], End::Stream);
        assert_eq!(read, ["K DE SP9XYZ SP9XYZ K"]);
    }

    #[test]
    fn the_start_of_a_word_that_stands_on_the_screen_stays_when_it_is_wrong() {
        let text = "K DE SP9XYZ SP8XYZ K";
        let rows = sure(text);
        let on = mending(true, &["SP9XYZ"]);
        for (i, &cut) in gaps(&rows).iter().enumerate() {
            let read = texts_of(true, &on, &[], &rows, &[cut], End::Stream).concat();
            // behind the wrong digit and before the end of the word: nobody knew yet that the word is over
            let is_known = (14..=16).contains(&i);
            let new = if is_known {
                text
            } else {
                "K DE SP9XYZ SP9XYZ K"
            };
            assert_eq!(read, new, "{i}");
        }
    }

    #[test]
    fn a_wrong_copy_that_comes_again_is_another_station_over_parts_and_silences() {
        let on = mending(true, &["SP9XYZ"]);
        let silence = |s: f64| vec![row(BLANK, 1.0); (s / 0.016) as usize];
        let read = |silence_s: f64| {
            let mut rows: Vec<Vec<f32>> = Vec::new();
            let mut cuts = Vec::new();
            for text in ["DE SP9XYZ K", "DE SP9XYS K", "DE SP9XYS K", "DE SP9XYS K"] {
                rows.extend(sure(text));
                cuts.push(rows.len());
                rows.extend(silence(silence_s));
                cuts.push(rows.len());
            }
            let texts = texts_of(true, &on, &[], &rows, &cuts, End::Stream);
            texts
                .iter()
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(read(5.0), "DE SP9XYZ K|DE SP9XYZ K|DE SP9XYS K|DE SP9XYS K");
        // another conversation: neither the callsign nor the words are known
        assert_eq!(
            read(130.0),
            "DE SP9XYZ K|DE SP9XYS K|DE SP9XYS K|DE SP9XYS K"
        );
        // twice in one part
        let text = "DE SP9XYZ SP9XYS SP9XYS K";
        assert_eq!(
            texts_of(true, &on, &[], &sure(text), &[], End::Stream),
            [text]
        );
        // the first time as the last word of a part, which does not go on
        let mut rows = sure("DE SP9XYZ SP9XYS");
        let mut cuts = vec![rows.len()];
        rows.extend(silence(5.0));
        cuts.push(rows.len());
        rows.extend(sure("SP9XYS K"));
        let texts = texts_of(true, &on, &[], &rows, &cuts, End::Stream);
        assert_eq!(texts.concat().trim_start(), "DE SP9XYZ SP9XYSSP9XYS K");
    }

    /// The last word before the silence that ends a transmission is over, but that of a slow station may go on.
    #[test]
    fn a_wrong_copy_at_the_end_of_a_transmission_is_put_right() {
        let on = mending(true, &["SP9XYZ"]);
        let text = "DE SP9XYZ SP9XYS";
        let read = |rows: &[Vec<f32>]| {
            let mut s = Sound::new(Arc::clone(&on), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            let last = rows.len() as u64 - 1;
            let job = s.stretch(&rows.concat(), 0, last, End::Silence, &[]);
            job.read(&row_of(text)).map(|t| decode(&t.tokens))
        };
        assert_eq!(read(&sure(text)).as_deref(), Some("DE SP9XYZ SP9XYZ"));
        assert_eq!(read(&written_slowly(text, 60)), None);
        // a silence inside the word, which began before it
        let rows: Vec<Vec<f32>> = written_slowly("DE SP9XYZ SP9XYS K", 60);
        let mut at = (0..rows.len()).filter(|j| token(&rows[*j]) != BLANK);
        let digit = at.nth("DE SP9XYZ SP9".len() - 1).unwrap();
        let cuts = [digit + 1 + END_BLANK_FRAMES as usize];
        assert!(at.next().unwrap() > cuts[0]);
        let texts = texts_of(true, &on, &[], &rows, &cuts, End::Stream);
        assert_eq!(texts, ["DE SP9XYZ SP9", "XYZ K"]);
        // the same when the silence lies before the last letter, or behind the first one: nothing is lost
        for n in [5, 1] {
            let text = "DE SP9XYZ SP9XYZ K";
            let mut rows = sure(text);
            let mut at = (0..rows.len()).filter(|j| token(&rows[*j]) != BLANK);
            let sign = at.nth("DE SP9XYZ ".len() + n - 1).unwrap();
            rows.splice(sign + 1..sign + 1, vec![row(BLANK, 1.0); 100]);
            let cuts = [sign + 101];
            let off = mending(false, &["SP9XYZ"]);
            let read = |r| texts_of(true, r, &[], &rows, &cuts, End::Stream);
            assert_eq!(read(&on), read(&off), "{n}");
        }
    }

    /// Conversations drawn by chance, with wrong copies, other stations and borders anywhere: with the rule only words change that are one letter off a callsign of the list
    /// that stands before them, or whose dots and dashes are at most one element off those of such a callsign.
    #[test]
    fn only_wrong_copies_of_given_callsigns_change() {
        let calls = ["SP9XYZ", "K1ABC", "DL2QRS", "OK1VWX", "G4JKL"];
        let others = [
            "599", "5NN14", "100W", "THE", "RIG", "K", "BK", "73", "SP5AAA", "ON4UN/P",
        ];
        let [on, off] = [true, false].map(|on| mending(on, &calls));
        let mut rng = cw_core::rng::Rng::from_seed(6773);
        let mut pick = |n: usize| (rng.f64() * n as f64) as usize;
        let (mut changed, mut texts, mut far) = (0, 0, 0);
        for _ in 0..150 {
            let mut words = Vec::new();
            for _ in 0..14 {
                let mut word = calls[pick(2)].to_string();
                match pick(7) {
                    0 | 1 => {}
                    2 => {
                        let at = pick(word.len());
                        word.replace_range(at..=at, ["E", "5", "V", "T"][pick(4)]);
                    }
                    3 => drop(word.remove(pick(word.len()))),
                    4 => word.insert(pick(word.len() + 1), 'E'),
                    // letters that have fallen into two, or run into one
                    5 => {
                        let broken = [("Z", "MI"), ("C", "NN"), ("Q", "MA"), ("J", "AM")];
                        for (one, two) in broken {
                            word = word.replace(one, two);
                        }
                        word = word.replace("SP", "SAE");
                    }
                    _ => word = others[pick(others.len())].to_string(),
                }
                words.push(word);
            }
            let rows = sure(&words.join(" "));
            let gaps = gaps(&rows);
            let mut cuts: Vec<usize> = (0..3).map(|_| gaps[pick(gaps.len())]).collect();
            cuts.sort_unstable();
            cuts.dedup();
            let read = |r| texts_of(true, r, &[], &rows, &cuts, End::Stream).concat();
            let (old, new) = (read(&off), read(&on));
            texts += usize::from(old != new);
            let mut new = new.split(' ');
            let mut given: Vec<&str> = Vec::new();
            for word in old.split(' ') {
                let mut now = new.next().unwrap().to_string();
                if now.len() < word.len() && !given.contains(&word) && word != now {
                    // a letter at an end that was set apart, or one that is gone
                    let apart = [&word[..word.len() - 1], &word[1..]];
                    let is_apart = apart.iter().any(|w| given.contains(w));
                    if is_apart {
                        now += new.next().unwrap();
                        assert_eq!(now, word, "{old}");
                        changed += 1;
                        continue;
                    }
                }
                if now != word {
                    changed += 1;
                    let tokens = [word, now.as_str()].map(|w| encode(w).unwrap());
                    assert!(given.contains(&now.as_str()), "{word} {now}: {old}");
                    // one letter off, or else at most one dot or dash
                    if !super::super::glued::is_near(&tokens[0], &tokens[1]) {
                        far += 1;
                        let [a, b] = tokens.map(|w| {
                            w.iter()
                                .map(|t| cw_core::morse::pattern(*t).unwrap())
                                .collect::<String>()
                        });
                        let (a, b) = (a.as_bytes(), b.as_bytes());
                        assert!(
                            a == b || super::super::glued::is_near(a, b),
                            "{word} {now}: {old}"
                        );
                    }
                    assert!(!calls.contains(&word), "{word} {now}: {old}");
                }
                given.extend(calls.iter().filter(|c| **c == word));
            }
            assert_eq!(new.next(), None, "{old}");
        }
        assert!(
            changed > 300 && texts > 100 && far > 20,
            "{changed} {texts} {far}"
        );
    }

    /// A callsign that was put right does not count as given once more, wherever the text is cut: with six others behind it, it is forgotten.
    #[test]
    fn a_callsign_that_was_put_right_is_no_new_evidence() {
        let names: Vec<String> = (1..8).map(|n| format!("SP{n}XYZ")).collect();
        let calls: Vec<&str> = names.iter().map(String::as_str).collect();
        let reader = mending(true, &calls);
        let given = |rows: &[Vec<f32>], cuts: &[usize]| {
            told_of(true, &reader, &[], rows, cuts, End::Stream).1.given
        };
        let node = |n: usize| reader.calls.node_of(&encode(calls[n]).unwrap()).unwrap();
        // one letter off the first callsign alone
        let rows = sure("SP1XYZ SP2XYZ SP1XYS");
        assert_eq!(given(&rows, &[]), [0, 1].map(node));
        for &cut in &gaps(&rows) {
            assert_eq!(given(&rows, &[cut]), [0, 1].map(node), "{cut}");
        }
    }

    /// The reading has taken the last letter of a word, and the network writes it with the next part: it comes once, although the word was put right.
    #[test]
    fn a_letter_that_the_network_writes_late_comes_once_behind_a_word_that_was_put_right() {
        let [_, mut late] = two_parts("SP9XYS TU", 4, true, true);
        // the reading has the letter at the time at which the network writes it
        let before = Tail {
            written_s: late.letters[0].1,
            dot_s: 0.048,
            word: row_of("SP9XYZ"),
            ..late.before.clone()
        };
        let text = row_of("S TU");
        let twice = |job: &mut Job, as_read: &str| {
            let mut tail = before.clone();
            tail.seen.as_read = row_of(as_read);
            job.known = OnceCell::from(tail);
            job.twice(&text, None)
        };
        assert_eq!(twice(&mut late, ""), 0);
        assert_eq!(twice(&mut late, "SP9XYS"), 1);
    }

    /// [`mending`] with the rule for the callsigns of a slow hand (T67.74), or without it: `active` are heard in the year of the list, all of `calls` are in the list.
    fn joining(slow_calls: bool, active: &[&str], calls: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(mending(true, calls)).unwrap();
        // the rule for short gaps (T67.59) would take a part of them away
        (r.cfg.slow_calls, r.cfg.call_spaces) = (slow_calls, false);
        let tree = super::super::CallTree::new(calls.iter().copied());
        r.calls = Arc::new(tree.with_active(active.iter().copied()));
        Arc::new(r)
    }

    /// The rows of a network that is sure of a slow hand: each word with the time from the last letter of the one before to its first one (s), and between them a space.
    fn typed_by(words: &[(f64, &str)]) -> Vec<Vec<f32>> {
        let mut rows = vec![row(BLANK, 1.0); 40];
        let blank = |n: usize| vec![row(BLANK, 1.0); n];
        for (k, (gap_s, word)) in words.iter().enumerate() {
            if k > 0 {
                let gap = (gap_s / 0.016).round() as usize;
                rows.extend(blank(19));
                rows.push(row(SPACE, 0.99));
                rows.extend(blank(gap - 21));
            }
            for (i, t) in row_of(word).into_iter().enumerate() {
                rows.extend(blank(if i > 0 { 24 } else { 0 }));
                rows.push(row(t, 0.99));
            }
        }
        rows.extend(blank(60));
        rows
    }

    /// The texts of a channel whose rows are cut at `cuts` and by every silence that ends a transmission, and what they tell about their borders.
    fn overs_of(
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
        cuts: &[usize],
    ) -> Vec<(String, Border)> {
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(true);
        s.push(sound, 600.0, Some(0));
        overs_with(s, rows, cuts)
    }

    /// The same for a channel that has its sound.
    fn overs_with(s: Sound, rows: &[Vec<f32>], cuts: &[usize]) -> Vec<(String, Border)> {
        overs_by(s, rows, cuts, |_, job, network| job.read_now(network))
    }

    /// The same where `read` makes what the job of each stretch, the `k`th from 0, gives.
    fn overs_by(
        mut s: Sound,
        rows: &[Vec<f32>],
        cuts: &[usize],
        mut read: impl FnMut(usize, &Job, &[u8]) -> Told,
    ) -> Vec<(String, Border)> {
        let is_blank = |j: usize| token(&rows[j]) == BLANK;
        let (mut out, mut from) = (Vec::new(), None);
        let mut blanks = 0;
        for j in 0..rows.len() {
            blanks = if is_blank(j) { blanks + 1 } else { 0 };
            let Some(first) = from else {
                match blanks {
                    0 => from = Some(j),
                    _ => s.keep(&rows[j], j as u64),
                }
                continue;
            };
            let end = if j + 1 == rows.len() {
                End::Stream
            } else if blanks as u64 >= END_BLANK_FRAMES {
                End::Silence
            } else if cuts.contains(&(j + 1)) {
                let next = (j + 1..rows.len()).find(|k| !is_blank(*k)).unwrap();
                End::Inside(Some((next as u64, token(&rows[next]))))
            } else {
                continue;
            };
            let part = rows[first..=j].concat();
            let later = match end {
                End::Inside(_) => rows[j + 1..(j + 41).min(rows.len())].concat(),
                _ => Vec::new(),
            };
            let job = s.stretch(&part, first as u64, j as u64, end, &later);
            let network: Vec<u8> = (super::written(&part, 0, 1.0).iter())
                .map(|c| c.token)
                .collect();
            let told = read(out.len(), &job, &network);
            let text = told.text.map_or(network, |t| t.tokens);
            out.push((decode(&text), told.border));
            from = matches!(end, End::Inside(_)).then_some(j + 1);
        }
        out
    }

    /// The same as one text.
    fn whole_of(reader: &Arc<SecondReader>, rows: &[Vec<f32>], cuts: &[usize]) -> String {
        let texts = overs_of(reader, &[], rows, cuts);
        texts.iter().map(|t| t.0.as_str()).collect()
    }

    /// Whether the callsign `pieces` of `text` is put together when the text is cut behind its sign `i`: not when the space inside is given before all pieces have come, also
    /// by itself between that border and a silence (`silent` = one comes between the pieces); a border right before a silence does not occur.
    fn is_in_time(text: &str, pieces: &str, silent: bool, i: usize) -> bool {
        let from = text.find(pieces).unwrap();
        let second = from + pieces.find(' ').unwrap() + 1;
        !(second..from + pieces.len() - 1).contains(&i)
            && !(silent && i < second && i + 2 >= second)
    }

    #[test]
    fn a_callsign_that_a_slow_hand_cuts_is_whole_in_one_text_and_over_every_border() {
        let calls = ["SP9XYZ"];
        let [on, off] = [true, false].map(|on| joining(on, &calls, &calls));
        for (cut_up, pieces) in [
            ("SP 9XYZ", &["SP", "9XYZ"][..]),
            ("SP9 XYZ", &["SP9", "XYZ"]),
            ("S P 9 XYZ", &["S", "P", "9", "XYZ"]),
            ("SP9XY Z", &["SP9XY", "Z"]),
        ] {
            // the space comes 0.3 s after the letter, and the silence begins there: from 1.8 s on it ends the transmission
            for gap_s in [0.9, 1.4, 1.9] {
                let mut words = vec![(0.0, "K"), (0.9, "DE")];
                words.extend(pieces.iter().map(|w| (gap_s, *w)));
                words.push((0.9, "K"));
                let rows = typed_by(&words);
                let was = format!("K DE {cut_up} K");
                assert_eq!(whole_of(&off, &rows, &[]), was);
                // over two silences the first space stands on the screen before the last piece comes
                let is_late = gap_s > 1.8 && pieces.len() > 2;
                let whole = if is_late { &was } else { "K DE SP9XYZ K" };
                assert_eq!(whole_of(&on, &rows, &[]), whole, "{was} {gap_s}");
                for (i, cut) in gaps(&rows).into_iter().enumerate() {
                    assert_eq!(whole_of(&off, &rows, &[cut]), was);
                    let read = whole_of(&on, &rows, &[cut]);
                    let want = match is_in_time(&was, cut_up, gap_s > 1.8, i) {
                        true => whole,
                        false => &was,
                    };
                    assert_eq!(read, want, "{gap_s} {i}");
                }
            }
        }
    }

    /// `K DE SP 9XYZ K` at 24 WPM with `more` steps of 2 ms between the pieces: the steps of the key, where the second piece begins, and the rows of the network.
    fn keyed_in_pieces(more: usize) -> (Vec<bool>, usize, Vec<Vec<f32>>) {
        let (mut key, mut marks) = (Vec::new(), Vec::<(usize, usize)>::new());
        let mut second = 0;
        for word in ["K DE", "SP", "9XYZ", "K"] {
            let (own, m) = keyed(word, 25);
            let from = m[0].0;
            let gap = if word == "9XYZ" { more } else { 7 * 25 };
            let begin = marks.last().map_or(from, |last| last.1 + gap);
            if word == "9XYZ" {
                second = begin;
            }
            key.resize(begin, false);
            key.extend(&own[from..m[m.len() - 1].1]);
            marks.extend(m.iter().map(|x| (x.0 - from + begin, x.1 - from + begin)));
        }
        key.resize(key.len() + 600, false);
        let rows = written_after("K DE SP 9XYZ K", &marks, 25, [3.1, 3.1, 6.0]);
        (key, second, rows)
    }

    #[test]
    fn a_reading_puts_a_callsign_that_a_slow_hand_cuts_together() {
        let calls = ["SP9XYZ"];
        let [on, off] = [true, false].map(|on| joining(on, &calls, &calls));
        // from the one letter to the other as the network writes them it is 0.85 s more
        for more in [300, 500] {
            let (key, _, rows) = keyed_in_pieces(more);
            let sound = sound_of(&key, 0.03, 21);
            let read = |r: &Arc<SecondReader>, cuts: &[usize]| {
                let texts = overs_of(r, &sound, &rows, cuts);
                texts.iter().map(|t| t.0.as_str()).collect::<String>()
            };
            assert_eq!(read(&off, &[]), "K DE SP 9XYZ K", "{more}");
            assert_eq!(read(&on, &[]), "K DE SP9XYZ K", "{more}");
            for (i, cut) in gaps(&rows).into_iter().enumerate() {
                let read = read(&on, &[cut]);
                match is_in_time("K DE SP 9XYZ K", "SP 9XYZ", more > 400, i) {
                    true => assert_eq!(read, "K DE SP9XYZ K", "{more} {i}"),
                    false => assert_eq!(read.replace(' ', ""), "KDESP9XYZK", "{more} {i}"),
                }
            }
        }
    }

    /// A station that comes at another tone goes on with no word of the one before.
    #[test]
    fn a_piece_at_another_tone_is_of_another_station() {
        let on = joining(true, &["SP9XYZ"], &["SP9XYZ"]);
        let (key, second, rows) = keyed_in_pieces(500);
        for (hz, want) in [(603.0, "K DE SP9XYZ K"), (620.0, "K DE SP 9XYZ K")] {
            let mut s = Sound::new(Arc::clone(&on), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            let sound = |part: &[bool], hz: f64, seed: u64| -> Vec<f32> {
                let n = part.len() * 16;
                let noise = cw_testkit::noise(0.03, n, seed);
                let tone = cw_testkit::tone(hz, 0.1, n);
                (noise.iter().zip(tone).enumerate())
                    .map(|(i, (n, t))| n + if part[i / 16] { t } else { 0.0 })
                    .collect()
            };
            let at = second - 50;
            s.push(&sound(&key[..at], 600.0, 1), 600.0, Some(0));
            s.push(&sound(&key[at..], hz, 2), hz, Some(0));
            let texts = overs_with(s, &rows, &[]);
            let text: String = texts.iter().map(|t| t.0.as_str()).collect();
            assert_eq!(text, want, "{hz}");
        }
    }

    /// Each of these texts stays as it is, wherever it is cut, and none loses a space.
    #[test]
    fn other_words_of_a_slow_hand_stay_apart() {
        let calls = [
            "SP9XYZ", "SP9X", "K1ABC", "TU5QRS", "ON4THE", "DE4ON", "SM7IN", "G4JKL", "OK73DX",
        ];
        let active = [
            "SP9X", "K1ABC", "TU5QRS", "ON4THE", "DE4ON", "SM7IN", "OK73DX",
        ];
        let on = joining(true, &active, &calls);
        for text in [
            // only in the list, and not given before
            "K DE SP9 XYZ K",
            "K DE G4 JKL K",
            // four signs
            "K DE SP 9X K",
            // a word that is sent beside a callsign
            "K TU 5QRS K",
            "K DE 4ON K",
            "K OK 73 DX K",
            // ordinary words and numbers alone
            "K ON 4 THE K",
            // no callsign of the list
            "K DE SM7 ABC K",
            // more than four pieces
            "K O K7 3 D X K",
        ] {
            let words: Vec<(f64, &str)> = text.split(' ').map(|w| (1.2, w)).collect();
            let rows = typed_by(&words);
            assert_eq!(whole_of(&on, &rows, &[]), text);
            for cut in gaps(&rows) {
                assert_eq!(whole_of(&on, &rows, &[cut]), text, "{cut}");
            }
            let words: Vec<(f64, &str)> = text.split(' ').map(|w| (1.9, w)).collect();
            assert_eq!(whole_of(&on, &typed_by(&words), &[]), text);
        }
        // a piece that is a callsign itself
        let calls = ["K1ABC", "K1ABCD"];
        let on = joining(true, &calls, &calls);
        for gap_s in [1.2, 1.9] {
            let rows = typed_by(&[(0.0, "DE"), (gap_s, "K1ABC"), (gap_s, "D"), (gap_s, "K")]);
            assert_eq!(whole_of(&on, &rows, &[]), "DE K1ABC D K");
        }
    }

    /// A callsign that is not heard in the year of the list counts when the conversation has given it.
    #[test]
    fn a_callsign_that_was_given_before_is_put_together() {
        let calls = ["SP9XYZ", "SP9ABC"];
        let [on, off] = [true, false].map(|on| joining(on, &[], &calls));
        for gap_s in [1.2, 1.9] {
            let read = |r: &Arc<SecondReader>, words: &[&str], cut: Option<usize>| {
                let words: Vec<(f64, &str)> = words.iter().map(|w| (gap_s, *w)).collect();
                let rows = typed_by(&words);
                let cuts: Vec<usize> = cut.iter().map(|k| gaps(&rows)[*k]).collect();
                whole_of(r, &rows, &cuts)
            };
            let words = ["DE", "SP9XYZ", "SP9", "XYZ", "K"];
            for cut in std::iter::once(None).chain((0..16).map(Some)) {
                assert_eq!(read(&off, &words, cut), "DE SP9XYZ SP9 XYZ K");
                let is_whole =
                    cut.is_none_or(|i| is_in_time(&words.join(" "), "SP9 XYZ", gap_s > 1.8, i));
                let want = match is_whole {
                    true => "DE SP9XYZ SP9XYZ K",
                    false => "DE SP9XYZ SP9 XYZ K",
                };
                assert_eq!(read(&on, &words, cut), want, "{cut:?}");
                // another one
                let words = ["DE", "SP9XYZ", "SP9", "ABC", "K"];
                assert_eq!(read(&on, &words, cut), "DE SP9XYZ SP9 ABC K");
            }
            // it is given only later
            let words = ["DE", "SP9", "XYZ", "SP9XYZ", "K"];
            assert_eq!(read(&on, &words, None), "DE SP9 XYZ SP9XYZ K");
        }
    }

    /// `I`, `A` or `5` at a border keeps its space, which would come and go on the screen in every other sentence, but where a callsign is likely.
    #[test]
    fn an_ordinary_word_at_a_border_goes_on_only_where_a_callsign_is_likely() {
        let calls = ["ON4XYZ", "ONA4XYZ", "K1ABC"];
        let [on, off] = [true, false].map(|on| joining(on, &calls, &calls));
        for (before, rest, is_likely) in [
            ("DE", "A4XYZ", true),
            ("K1ABC", "A4XYZ", true),
            ("HR", "A4XYZ", false),
            ("K", "A4XYZ", false),
            // a digit comes next, which nobody knows before a silence
            ("HR", "4XYZ", true),
        ] {
            let words = ["K", before, "ON", rest, "K"];
            for gap_s in [1.2, 1.9] {
                let rows = typed_by(&words.map(|w| (gap_s, w)));
                let text = words.join(" ");
                let whole = format!("K {before} ON{rest} K");
                assert_eq!(whole_of(&off, &rows, &[]), text);
                // in one text it is one, over a border or a silence where it is likely
                let is_one = gap_s < 1.8 || is_likely && before != "HR";
                assert_eq!(
                    whole_of(&on, &rows, &[]),
                    if is_one { whole.clone() } else { text.clone() }
                );
                // right after the space, and right before it
                let space = text.find(&format!(" {rest}")).unwrap();
                for at in [space - 1, space] {
                    let read = whole_of(&on, &rows, &[gaps(&rows)[at]]);
                    if gap_s < 1.8 {
                        let is_one = is_likely || at < space;
                        assert_eq!(
                            read,
                            if is_one { whole.clone() } else { text.clone() },
                            "{text} {at}"
                        );
                    }
                }
            }
        }
    }

    /// Two seconds from letter to letter are the longest; a new line, a cut of the sound and another station keep the words apart.
    #[test]
    fn a_long_gap_a_new_line_and_another_station_keep_the_pieces_apart() {
        let calls = ["SP9XYZ"];
        let on = joining(true, &calls, &calls);
        let texts = |gap_s: f64| {
            let rows = typed_by(&[(0.0, "K"), (0.9, "DE"), (0.9, "SP"), (gap_s, "9XYZ")]);
            overs_of(&on, &[], &rows, &[])
        };
        let all = |t: &[(String, Border)]| t.iter().map(|t| t.0.as_str()).collect::<String>();
        assert_eq!(all(&texts(1.98)), "K DE SP9XYZ");
        let late = texts(2.1);
        assert_eq!(late.len(), 2);
        assert_eq!(all(&late), "K DE SP 9XYZ");
        assert!(!late[1].1.joined);
        assert_eq!(all(&texts(4.0)), "K DE SP 9XYZ");
        // the same border, with what lies between the texts changed
        let rows = typed_by(&[(0.0, "DE"), (0.9, "SP"), (1.9, "9XYZ"), (0.9, "K")]);
        let read = |change: &dyn Fn(&mut Job)| {
            let mut s = Sound::new(Arc::clone(&on), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            let at: Vec<usize> = (0..rows.len())
                .filter(|j| token(&rows[*j]) != BLANK)
                .collect();
            let (last, next) = (at[5] + END_BLANK_FRAMES as usize, at[6]);
            assert_eq!(token(&rows[at[5]]), SPACE);
            let mut out = Vec::new();
            for (k, [a, b], end) in [
                (0, [0, last], End::Silence),
                (1, [next, rows.len() - 1], End::Stream),
            ] {
                let part = rows[a..=b].concat();
                let network: Vec<u8> = (super::written(&part, 0, 1.0).iter())
                    .map(|c| c.token)
                    .collect();
                let mut job = s.stretch(&part, a as u64, b as u64, end, &[]);
                if k == 1 {
                    change(&mut job);
                }
                let told = job.read_now(&network);
                let text = told.text.map_or(network, |t| t.tokens);
                out.push((decode(&text), told.border));
            }
            out
        };
        let same = read(&|_| ());
        assert_eq!(all(&same), "DE SP9XYZ K");
        assert!(same[0].1.open_s.is_some() && same[1].1.joined);
        let apart: [&dyn Fn(&mut Job); 2] =
            [&|job| job.same_line = false, &|job| job.was_cut = true];
        for (k, change) in apart.into_iter().enumerate() {
            let read = read(change);
            assert_eq!(all(&read), "DE SP 9XYZ K", "{k}");
            assert!(!read[1].1.joined);
        }
    }

    /// Only a conversation at one station has the rule, with the spaces of callsigns or without them.
    #[test]
    fn the_callsigns_of_a_slow_hand_are_of_a_conversation_alone() {
        let calls = ["SP9XYZ"];
        let rows = typed_by(&[(0.0, "DE"), (1.2, "SP"), (1.2, "9XYZ"), (1.2, "K")]);
        let on = joining(true, &calls, &calls);
        assert_eq!(
            texts_of(false, &on, &[], &rows, &[], End::Stream),
            ["DE SP 9XYZ K"]
        );
        let with = |change: &dyn Fn(&mut SecondReader)| {
            let mut r = Arc::into_inner(joining(true, &calls, &calls)).unwrap();
            change(&mut r);
            whole_of(&Arc::new(r), &rows, &[])
        };
        assert_eq!(with(&|r| r.cfg.call_spaces = true), "DE SP9XYZ K");
        assert_eq!(with(&|r| r.cfg.given = 0.0), "DE SP9XYZ K");
        assert_eq!(with(&|r| r.cfg.by_hand = false), "DE SP 9XYZ K");
        assert_eq!(with(&|r| r.talk = None), "DE SP 9XYZ K");
    }

    /// The pieces are no wrong copies of the callsign, and a callsign that was put together is not given: no letter changes for it.
    #[test]
    fn the_pieces_of_a_callsign_are_no_wrong_copies_of_it() {
        let calls = ["SP9XYZ"];
        let on = joining(true, &calls, &calls);
        let words = ["DE", "SP9XYZ", "SP9", "XYZ", "SP9XYS", "SP9XY", "Z", "K"];
        for gap_s in [1.2, 1.9] {
            let rows = typed_by(&["DE", "SP9", "XYZ", "SP9XYS", "K"].map(|w| (gap_s, w)));
            for cut in std::iter::once(None).chain(gaps(&rows).into_iter().map(Some)) {
                let read = whole_of(&on, &rows, cut.as_slice());
                assert!(read.ends_with(" SP9XYS K"), "{read}");
            }
            let words: Vec<(f64, &str)> = words.iter().map(|w| (gap_s, *w)).collect();
            let rows = typed_by(&words);
            let want = "DE SP9XYZ SP9XYZ SP9XYZ SP9XYZ K";
            assert_eq!(whole_of(&on, &rows, &[]), want);
            for (i, cut) in gaps(&rows).into_iter().enumerate() {
                let text = "DE SP9XYZ SP9 XYZ SP9XYS SP9XY Z K";
                if ["SP9 XYZ", "SP9XY Z"]
                    .iter()
                    .all(|p| is_in_time(text, p, gap_s > 1.8, i))
                {
                    assert_eq!(whole_of(&on, &rows, &[cut]), want, "{i}");
                }
            }
        }
    }

    /// Conversations drawn by chance, cut anywhere: with the rule the texts without their spaces are the same, no space is new, and each one that is gone stood in a callsign
    /// of the list.
    #[test]
    fn a_slow_hand_loses_only_spaces_inside_callsigns() {
        let calls = ["SP9XYZ", "K1ABC", "DL2QRS", "OK1VWX", "G4JKL", "SP9XY"];
        let [on, off] = [true, false].map(|on| joining(on, &calls[..4], &calls));
        let words = ["DE", "K", "UR", "RST", "599", "THE", "ON", "TU", "E", "5"];
        let mut rng = cw_core::rng::Rng::from_seed(6774);
        let (mut joined, mut texts, mut doubled) = (0, 0, 0);
        for _ in 0..400 {
            let mut line: Vec<(f64, String)> = Vec::new();
            for _ in 0..4 {
                let gap_s = 0.6 + 2.0 * rng.f64();
                if rng.f64() < 0.5 {
                    let word = words[(rng.f64() * words.len() as f64) as usize];
                    line.push((gap_s, word.to_string()));
                    continue;
                }
                let call = calls[(rng.f64() * calls.len() as f64) as usize];
                let at = 1 + (rng.f64() * (call.len() - 1) as f64) as usize;
                line.push((gap_s, call[..at].to_string()));
                line.push((0.6 + 1.6 * rng.f64(), call[at..].to_string()));
            }
            let line: Vec<(f64, &str)> = line.iter().map(|w| (w.0, w.1.as_str())).collect();
            let rows = typed_by(&line);
            let gaps = gaps(&rows);
            let cuts: Vec<usize> = gaps.into_iter().filter(|_| rng.f64() < 0.15).collect();
            let [with, without] = [&on, &off].map(|r| whole_of(r, &rows, &cuts));
            if with.replace(' ', "") != without.replace(' ', "") {
                // T67.73 alone has completed a piece whose last letter came in the next text, and written that letter twice
                let sent: String = line.iter().map(|w| w.1).collect();
                assert_eq!(with.replace(' ', ""), sent, "{cuts:?} {without}");
                doubled += 1;
                continue;
            }
            // each word of the one is a word of the other, or some of its words that are a callsign together
            let mut own = without.split(' ').filter(|w| !w.is_empty());
            for word in with.split(' ').filter(|w| !w.is_empty()) {
                let (mut pieces, mut n) = (String::new(), 0);
                while pieces.len() < word.len() {
                    pieces += own.next().unwrap();
                    n += 1;
                }
                assert_eq!(pieces, word, "{with} | {without}");
                assert!(n == 1 || calls.contains(&word), "{with} | {without}");
                joined += usize::from(n > 1);
            }
            texts += usize::from(with != without);
        }
        assert!(joined > 200 && texts > 150, "{joined} {texts}");
        assert!(doubled <= 2, "{doubled}");
    }

    #[test]
    fn a_callsign_that_the_border_of_two_parts_cuts_gets_its_space() {
        let text = "K 73DESP9XYZ K";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let rows = written(text);
        // without the word that waits (T67.79): the border stays where it cuts
        let [with, without] = [true, false].map(|on| {
            let mut r = Arc::into_inner(talking(on, &["SP9XYZ"])).unwrap();
            r.cfg.carry_s = 0.0;
            Arc::new(r)
        });
        let waits = talking(true, &["SP9XYZ"]);
        for (k, &cut) in gaps(&rows).iter().enumerate() {
            let read = |r: &Arc<SecondReader>| {
                texts_of(true, r, &sound, &rows, &[cut], End::Stream).concat()
            };
            let (new, old) = (read(&with), read(&without));
            // only spaces change
            assert_eq!(new.replace(' ', ""), old.replace(' ', ""), "{k}");
            // the first part ends inside the callsign: after "DES" and "DESP", which may be the start of "DESPITE", nobody knows yet
            let [had, has] = match k {
                6 | 7 => [text, text],
                8 | 9 => [text, "K 73 DE SP9XYZ K"],
                _ => ["K 73DE SP9XYZ K"; 2],
            };
            assert_eq!([old.as_str(), new.as_str()], [had, has], "{k}");
            // with it the second part reads the callsign whole, so it gets its space also where "DES" or "DESP" stood at the border
            let waited = if matches!(k, 8 | 9) {
                "K 73 DE SP9XYZ K"
            } else {
                "K 73DE SP9XYZ K"
            };
            assert_eq!(read(&waits), waited, "{k}");
        }
    }

    /// In the mode of many channels the text of a conversation gets the spaces of a general call (T67.61), but no callsign is put together that a
    /// slow hand has cut (T67.74): that needs one station to be heard.
    #[test]
    fn one_of_many_channels_divides_a_glued_call_and_leaves_a_cut_callsign() {
        let reader = joining(true, &["SP9XYZ"], &["SP9XYZ"]);
        let rows = typed_by(&[(0.0, "CQCQCQDE"), (0.8, "SP"), (1.3, "9XYZ")]);
        for (many, want) in [(false, "CQ CQ CQ DE SP9XYZ"), (true, "CQ CQ CQ DE SP 9XYZ")] {
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            s.one_of_many(many);
            let texts = overs_with(s, &rows, &[]);
            let text: String = texts.iter().map(|t| t.0.as_str()).collect();
            assert_eq!(text, want, "{many}");
        }
    }

    /// A general call in one go (T67.61), also when the border of two parts cuts it: only spaces change.
    #[test]
    fn a_general_call_that_was_sent_in_one_go_gets_its_spaces_wherever_the_text_is_cut() {
        let text = "CQCQCQDE K";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let rows = written(text);
        // the network is sure of its text, and nobody has its sound
        let sure: Vec<_> = rows.iter().map(|r| row(token(r), 0.99)).collect();
        let [with, without] = [true, false].map(|on| {
            let mut r = Arc::into_inner(talking(true, &["SP9XYZ"])).unwrap();
            r.cfg.general_calls = on;
            Arc::new(r)
        });
        for (sound, rows) in [(&sound[..], &rows), (&[], &sure)] {
            for (k, &cut) in gaps(rows).iter().enumerate() {
                let read = |r| texts_of(true, r, sound, rows, &[cut], End::Stream).concat();
                assert_eq!(read(&without), text, "{k}");
                assert_eq!(read(&with), "CQ CQ CQ DE K", "{k}");
            }
        }
    }

    /// The list of ordinary words is English: in another language a cut word that begins with `DE` is no callsign without its digit.
    #[test]
    fn a_foreign_word_that_the_border_of_two_parts_cuts_stays_whole() {
        let read = |knows_foreign: bool, text: &str, cut: &str| {
            // the network is sure of its text, and nobody has its sound
            let mut rows = written(text);
            for r in &mut rows {
                *r = row(token(r), 0.99);
            }
            let r = talking(true, &["K1ABC"]);
            if knows_foreign {
                let table = Arc::new(cw_lang::CharTable::every_letter());
                assert!(r.learn_foreign(table).unwrap());
            }
            // behind the last space, and behind its end
            let at = [cut.rfind(' ').unwrap(), cut.len() - 1];
            let cuts = at.map(|n| gaps(&rows)[n]);
            texts_of(true, &r, &[], &rows, &cuts, End::Stream).concat()
        };
        let text = "DZIEN DOBRY DZIEN DOBRY DEKUJI K";
        let cut = "DZIEN DOBRY DZIEN DOBRY DEK";
        assert_eq!(read(true, text, cut), text);
        // the same text while the language is not known: it is read as an English one
        assert_eq!(read(false, text, cut), text.replace("DEKUJI", "DE KUJI"));
        let text = "DZIEN DOBRY DZIEN DOBRY DEK1ABC K";
        let cut = "DZIEN DOBRY DZIEN DOBRY DEK1";
        assert_eq!(read(true, text, cut), text.replace("DEK1", "DE K1"));
    }

    #[test]
    fn a_word_that_the_borders_of_the_parts_cut_twice_gets_its_spaces() {
        let text = "K SP9XYZDEK1ABCDEK1ABC K";
        // the network is sure of its text, and nobody has its sound: so no reading hears the start of the word again
        let mut rows = written(text);
        for r in &mut rows {
            *r = row(token(r), 0.99);
        }
        let [with, without] = [true, false].map(|on| talking(on, &["SP9XYZ", "K1ABC"]));
        let gaps = gaps(&rows);
        let (mut n, mut free, mut before) = (0, 0, 0);
        for (i, &one) in gaps.iter().enumerate() {
            for &two in &gaps[i + 1..] {
                let read = |r| texts_of(true, r, &[], &rows, &[one, two], End::Stream).concat();
                let (new, old) = (read(&with), read(&without));
                assert_eq!(new.replace(' ', ""), old.replace(' ', ""));
                let is_free = |t: &str| t == "K SP9XYZ DE K1ABC DE K1ABC K";
                n += 1;
                free += usize::from(is_free(&new));
                before += usize::from(is_free(&old));
            }
        }
        // a border right behind the first letters of a piece stays without its space: nobody knew yet what they were
        assert!(before < n / 20 && free > n / 2, "{before} {free} {n}");
    }

    #[test]
    fn a_callsign_that_a_space_has_cut_is_whole_also_over_the_border_of_two_parts() {
        // the network is sure of its text, and nobody has its sound
        let read = |on: bool, text: &str, pause: usize, before_space: bool| {
            let mut rows = written_with(text, 0.24);
            for r in &mut rows {
                *r = row(token(r), 0.99);
            }
            let space = rows.iter().rposition(|r| token(r) == SPACE).unwrap();
            let cut = if before_space { space - 1 } else { space + 1 };
            rows.splice(space + 1..space + 1, vec![row(BLANK, 1.0); pause]);
            texts_of(
                true,
                &talking(on, &["SP9XYZ"]),
                &[],
                &rows,
                &[cut],
                End::Stream,
            )
        };
        assert_eq!(read(true, "DE SP9 XYZ", 0, true), ["DE SP9", "XYZ"]);
        assert_eq!(read(false, "DE SP9 XYZ", 0, true), ["DE SP9", " XYZ"]);
        // the space stands in the text before: it stays
        assert_eq!(read(true, "DE SP9 XYZ", 0, false), ["DE SP9 ", "XYZ"]);
        // no callsign of the list, and a silence that ends a transmission
        assert_eq!(read(true, "DE SP9 XYA", 0, true), ["DE SP9", " XYA"]);
        assert_eq!(read(true, "DE SP9 XYZ", 100, true), ["DE SP9", " XYZ"]);
        // within one part
        let whole = |on: bool, text: &str| {
            let mut rows = written_with(text, 0.24);
            for r in &mut rows {
                *r = row(token(r), 0.99);
            }
            texts_of(
                true,
                &talking(on, &["SP9XYZ"]),
                &[],
                &rows,
                &[],
                End::Stream,
            )
            .concat()
        };
        assert_eq!(whole(true, "DE SP 9XYZ K"), "DE SP9XYZ K");
        assert_eq!(whole(false, "DE SP 9XYZ K"), "DE SP 9XYZ K");
        assert_eq!(whole(true, "BK?DESP9XYZ K"), "BK? DE SP9XYZ K");
    }

    #[test]
    fn the_space_of_the_network_belongs_to_one_of_the_parts() {
        let text = "K1ABC DL2XYZ";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let all = written(text);
        let gap = all.iter().position(|r| token(r) == SPACE).unwrap();
        let mut no_gap = all.clone();
        no_gap[gap] = row(BLANK, 1.0);
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        let texts =
            |rows: &[Vec<f32>], cut: usize| texts(&reader, &sound, rows, &[cut], End::Stream);
        assert_eq!(texts(&all, gap + 3), ["K1ABC ", "DL2XYZ"]);
        assert_eq!(texts(&all, gap - 3), ["K1ABC", " DL2XYZ"]);
        // one that it has not written comes with the part that hears it first
        assert_eq!(texts(&no_gap, gap), ["K1ABC ", "DL2XYZ"]);
        // one that is not there is not given, although the network has written it
        let inside = all.iter().rposition(|r| token(r) != BLANK).unwrap() - 20;
        let mut more = all.clone();
        more[inside] = row(SPACE, 0.9);
        for cut in [inside + 3, inside - 3] {
            assert_eq!(texts(&more, cut).concat(), text);
        }
    }

    #[test]
    fn a_word_that_is_cut_is_not_put_right() {
        // "EA4XYZ" is in the list, "A4XYZ" is not
        let reader = Arc::new(reader(SecondConfig::default(), &["EA4XYZ"]));
        let read = |text: &str, cuts: &dyn Fn(&[Vec<f32>]) -> Vec<usize>| {
            let mut rows = written_with(text, 0.24);
            for r in &mut rows {
                *r = row(token(r), 0.99);
            }
            texts(&reader, &[], &rows, &cuts(&rows), End::Silence)
        };
        let first = |rows: &[Vec<f32>]| vec![gaps(rows)[0]];
        assert_eq!(read("EA4XYZ", &first), ["E", "A4XYZ"]);
        assert_eq!(read("A4XYZ", &|_| vec![]), ["EA4XYZ"]);
        // after a space it is a word of its own, on whichever side of the cut the space is
        let n = |k: usize| move |rows: &[Vec<f32>]| vec![gaps(rows)[k]];
        assert_eq!(read("K A4XYZ", &n(0)), ["K", " EA4XYZ"]);
        assert_eq!(read("K A4XYZ", &n(1)), ["K ", "EA4XYZ"]);
        // the end of the word is missing
        assert_eq!(read("K A4XYZA", &n(6)), ["K A4XYZ", "A"]);
        assert_eq!(read("A4XYZ K", &n(4)), ["EA4XYZ", " K"]);
        // nor is it divided
        assert_eq!(read("EA4XYZ5NN K", &|_| vec![]), ["EA4XYZ 5NN K"]);
        assert_eq!(read("K EA4XYZ5NN K", &n(10)), ["K EA4XYZ 5NN", " K"]);
        assert_eq!(read("K EA4XYZ5NN14", &n(10)), ["K EA4XYZ5NN", "14"]);
        // where the two parts meet it is divided
        assert_eq!(read("TUEA4XYZ5NN K", &n(1)), ["TU", " EA4XYZ5NN K"]);
        assert_eq!(read("K EA4XYZ5NN", &n(7)), ["K EA4XYZ", " 5NN"]);
    }

    #[test]
    fn a_text_ends_with_the_space_of_the_network() {
        let sound = [audio("K1ABC", 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC"]));
        let whole = written("K1ABC");
        let c = whole.iter().rposition(|r| token(r) != BLANK).unwrap();
        let mut missed = whole.clone();
        missed[c] = row(BLANK, 1.0);
        for mut rows in [whole, missed] {
            let last = rows.iter().rposition(|r| token(r) != BLANK).unwrap();
            assert_eq!(texts(&reader, &sound, &rows, &[], End::Silence), ["K1ABC"]);
            // also when the second reading finds a character after it
            rows[last + 10] = row(SPACE, 0.9);
            for end in [End::Silence, End::Stream] {
                assert_eq!(texts(&reader, &sound, &rows, &[], end), ["K1ABC "]);
            }
        }
        // nothing but noise: a space of the network keeps the texts around it apart
        let noise = audio("", 0.05);
        let e = encode("E").unwrap()[0];
        let mut rows = vec![row(BLANK, 1.0); 130];
        rows[20] = row(e, 0.6);
        assert_eq!(texts(&reader, &noise, &rows, &[], End::Silence), [""]);
        rows[10] = row(SPACE, 0.6);
        assert_eq!(texts(&reader, &noise, &rows, &[], End::Silence), [" "]);
    }

    #[test]
    fn a_stretch_without_a_character_is_not_read() {
        // the network writes only a space, although a station sends
        let sound = [audio("K1ABC", 0.05), audio("", 0.05)].concat();
        let mut rows = written("K1ABC");
        for r in &mut rows {
            *r = row(BLANK, 1.0);
        }
        rows[60] = row(SPACE, 0.6);
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC"]));
        assert_eq!(texts(&reader, &sound, &rows, &[], End::Silence), [" "]);
        let mut s = Sound::new(reader, HeardCalls::default(), 1.0);
        s.push(&sound, 600.0, Some(0));
        let job = s.stretch(&rows.concat(), 0, rows.len() as u64 - 1, End::Silence, &[]);
        assert!(job.clip.is_none() && job.net.is_empty() && job.read(&[SPACE]).is_none());
    }

    #[test]
    fn a_transmission_begins_with_a_space_when_the_network_writes_one() {
        let sound = [audio("K1ABC", 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC"]));
        let text = |rows: &[Vec<f32>]| {
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            s.push(&sound, 600.0, Some(0));
            let job = s.stretch(&rows.concat(), 0, rows.len() as u64 - 1, End::Stream, &[]);
            decode(&job.read(&[]).unwrap().tokens)
        };
        let mut rows = written("K1ABC");
        assert_eq!(text(&rows), "K1ABC");
        rows[20] = row(SPACE, 0.9);
        assert_eq!(text(&rows), " K1ABC");
    }

    #[test]
    fn a_text_that_is_sure_changes_only_when_it_was_keyed_by_hand() {
        // the network has written a sign with the chance `p` during this sound
        let job = |sound: Vec<f32>, p: f32, by_hand: bool| {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            let r = Arc::new(reader(cfg, &["K1ABC"]));
            let mut s = Sound::new(r, HeardCalls::default(), 1.0);
            s.push(&[sound, audio("", 0.02)].concat(), 600.0, Some(0));
            let first = row(encode("E").unwrap()[0], p);
            let rows = [first, row(BLANK, 1.0).repeat(900)].concat();
            s.stretch(&rows, 0, 900, End::Stream, &[])
        };
        // the text in place of `had`
        let text = |sound: Vec<f32>, p: f32, had: &str, by_hand: bool| {
            let job = job(sound, p, by_hand);
            assert_eq!(job.clip.is_some(), p < 0.97 || by_hand);
            job.read(&row_of(had)).map(|t| decode(&t.tokens))
        };
        let (machine, hand) = (|| audio("K1ABC", 0.02), || audio_by_hand("K1ABC", 0.02));
        for by_hand in [false, true] {
            for sound in [machine(), hand()] {
                let read = text(sound, 0.6, "", by_hand);
                assert_eq!(read.as_deref(), Some("K1ABC"));
            }
        }
        // a hand sends no fewer letters than the network has heard: it is a fast station then
        let more = "K1ABC E K1AB ETA";
        assert_eq!(text(hand(), 0.6, more, true), None);
        assert_eq!(
            text(hand(), 0.6, "K1ABC EE", true).as_deref(),
            Some("K1ABC")
        );
        for (sound, by_hand) in [(hand(), false), (machine(), true), (machine(), false)] {
            assert_eq!(text(sound, 0.6, more, by_hand).as_deref(), Some("K1ABC"));
        }
        assert_eq!(
            text(audio("", 0.02), 0.6, "ETAE", true).as_deref(),
            Some("")
        );
        let sure = |sound, had| text(sound, 0.99, had, true);
        for had in ["K1 ABC", "K1ABD", "K1ABCE", "K1ABC"] {
            assert_eq!(sure(hand(), had).as_deref(), Some("K1ABC"), "{had}");
            assert_eq!(sure(machine(), had), None, "{had}");
            assert_eq!(text(hand(), 0.99, had, false), None, "{had}");
        }
        // the sound of another station
        assert_eq!(sure(hand(), "DL2XYZ"), None);
        // a letter may go, but not two: the network is sure of them
        assert_eq!(sure(hand(), "K1ABCEE"), None);
        // the text must not become much less likely
        let job = job(hand(), 0.99, true);
        let had = row_of("K1ABC");
        let reading = heard(&job, &had);
        for (found, is_better) in [("K1ABC", true), ("K1 ABC", false)] {
            assert_eq!(job.is_better(&had, &reading, &row_of(found)), is_better);
        }
        assert!(job.is_as_long(&row_of("AL"), &reading, &row_of("L")));
    }

    #[test]
    fn a_text_that_nobody_reads_again_gets_only_a_space_between_two_words() {
        // the network is not sure of `had`; `turns` = how many readings may run at the same time
        let text = |sound: Vec<f32>, by_hand: bool, turns: usize, had: &str| {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            let r = reader(cfg, &["K1ABC"]).in_turns(turns, Duration::ZERO);
            let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
            s.push(&[sound, audio("", 0.02)].concat(), 600.0, Some(0));
            let first = row(encode("E").unwrap()[0], 0.6);
            let rows = [first, row(BLANK, 1.0).repeat(900)].concat();
            let job = s.stretch(&rows, 0, 900, End::Stream, &[]);
            assert!(job.clip.is_some());
            job.read(&row_of(had))
                .map(|t| (decode(&t.tokens), t.second))
        };
        let (machine, hand) = (|| audio("K1ABC", 0.02), || audio_by_hand("K1ABC", 0.02));
        let read = Some(("K1ABC".to_string(), true));
        // nobody is sure of a text that stays
        let spaced = Some(("K1ABC 5NN".to_string(), false));
        for by_hand in [false, true] {
            for sound in [machine(), hand()] {
                assert_eq!(text(sound.clone(), by_hand, 0, "K1ABC5NN"), spaced);
                assert_eq!(text(sound, by_hand, 0, "K1ABC 5NN"), None);
            }
            assert_eq!(text(machine(), by_hand, 1, "K1ABC5NN"), read);
        }
        assert_eq!(text(hand(), false, 1, "K1ABC5NN"), read);
        // a reading by hand that is too short does not take its place
        assert_eq!(text(hand(), true, 1, "K1ABC5NN"), spaced);
        assert_eq!(text(hand(), true, 1, "K1ABC 5NN"), None);
    }

    #[test]
    fn a_text_by_hand_is_as_long_as_the_one_of_its_own_stretch() {
        let cfg = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let text = "K1ABC E71DX";
        let (key, marks) = keyed_by_hand(text);
        let rows = written_after(text, &marks, 25, [3.1, 6.5, 7.95]);
        let mut s = Sound::new(
            Arc::new(reader(cfg, &["K1ABC", "E71DX"])),
            HeardCalls::default(),
            1.0,
        );
        s.in_segments(true);
        s.push(
            &[sound_of(&key, 0.02, 21), audio("", 0.02)].concat(),
            600.0,
            Some(0),
        );
        // the second stretch begins after the space; its clip has the first one as well
        let cut = gaps(&rows)[5];
        let next = (cut..).find(|j| token(&rows[*j]) != BLANK).unwrap();
        let end = End::Inside(Some((next as u64, token(&rows[next]))));
        let first = s.stretch(&rows[..cut].concat(), 0, cut as u64 - 1, end, &[]);
        let (cut, last) = (cut as u64, rows.len() as u64 - 1);
        let second = s.stretch(&rows[cut as usize..].concat(), cut, last, End::Stream, &[]);
        // the second one waits until the first one is read
        let read = first.read(&row_of("K1ABC ")).map(|t| decode(&t.tokens));
        assert_eq!(read.as_deref(), Some("K1ABC "));
        for (had, want) in [("E71DE", Some("E71DX")), ("EE TT ES OM", None)] {
            let had = row_of(had);
            let read = second.again(&had, &heard(&second, &had));
            let read = read.map(|t| decode(&t.0.tokens));
            assert_eq!(read.as_deref(), want);
        }
    }

    #[test]
    fn the_station_is_at_the_tone_of_the_last_letter_or_at_that_of_the_first() {
        let e = encode("E").unwrap()[0];
        // a letter every 20 rows, and the tone of the channel (Hz) at each of them
        let tones = |at: &[i32]| {
            let mut s = sound();
            for j in 0..600u64 {
                // the network writes a character 12 rows after the sound of its row
                let i = (j.saturating_sub(202) / 20) as usize;
                let hz = at.get(i).or(at.last()).copied().unwrap_or(600);
                s.push(&[0.1; 128], f64::from(hz), Some(200));
                if j < 200 {
                    s.keep(&row(BLANK, 1.0), j);
                }
            }
            let mut rows = vec![row(BLANK, 1.0); 300];
            for i in 0..at.len() {
                rows[20 * i] = row(e, 0.8);
            }
            let job = s.stretch(&rows.concat(), 200, 499, End::Silence, &[]);
            let hz = |hz: f64| hz.round() as i32;
            job.clip.map(|c| (hz(c.tone_hz), c.other_hz.map(hz)))
        };
        assert_eq!(tones(&[600, 600]), Some((600, None)));
        // the channel comes from another station, or leaves for one
        assert_eq!(tones(&[620, 612, 600]), Some((600, Some(620))));
        // so little is within the search for the tone
        assert_eq!(tones(&[606, 604, 602]), Some((602, None)));
        // the last letters, or the first ones, are of another station
        assert_eq!(tones(&[600, 640]), Some((640, Some(600))));
        assert_eq!(tones(&[600, 640, 640]), Some((640, None)));
        assert_eq!(tones(&[600, 600, 640]), Some((600, None)));
        // most of them are of neither
        assert_eq!(tones(&[600, 700, 700, 700, 800]), None);
        assert_eq!(tones(&[]), None);
    }

    #[test]
    fn the_tones_are_forgotten_with_the_sound() {
        let mut s = sound();
        for j in 0..5000u64 {
            // an AFC that never rests
            let tone_hz = 600.0 + f64::from(u8::from(j % 100 >= 50));
            s.push(&[0.1; 128], tone_hz, None);
            s.keep(&row(BLANK, 1.0), j);
        }
        assert!(s.tones.len() < 8, "{}", s.tones.len());
        assert!(s.tones[0].0 <= s.gone && s.tones[1].0 > s.gone);
    }

    #[test]
    fn a_station_is_read_although_the_channel_listens_beside_it() {
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC"]));
        let rows = written("K1ABC");
        // the tone of the channel goes from the first one to the second one while K1ABC sends at 600 Hz
        let text = |[from, to]: [f64; 2], neighbour: Option<f64>| {
            let ours = audio("K1ABC", 0.01);
            let end = ours.len() as f64;
            let mut x = [ours, audio("", 0.01)].concat();
            if let Some(hz) = neighbour {
                // twice as strong, and it goes on when our station stops
                let (key, _) = keyed("TEST DL2XYZ DL2XYZ TEST", 21);
                let tone = cw_testkit::tone(hz, 0.2, x.len());
                for (i, (x, tone)) in x.iter_mut().zip(tone).enumerate() {
                    *x += if key[i / 16] { tone } else { 0.0 };
                }
            }
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            for (i, x) in x.chunks(1024).enumerate() {
                let part = ((i * 1024) as f64 / end).min(1.0);
                s.push(x, from + (to - from) * part, Some(0));
            }
            let job = s.stretch(&rows.concat(), 0, rows.len() as u64 - 1, End::Silence, &[]);
            job.read(&encode("K1ABC").unwrap())
                .map(|t| decode(&t.tokens))
        };
        // the operator has clicked beside it, and the AFC is on its way
        for hz in [600.0, 610.0, 625.0, 575.0, 640.0] {
            let to = 600.0 + (hz - 600.0) / 2.0;
            assert_eq!(text([hz, to], None).as_deref(), Some("K1ABC"), "{hz}");
        }
        for hz in [662.0, 538.0] {
            // the channel goes over to the neighbour, or comes from there
            for tones in [[600.0, hz], [hz, 600.0]] {
                let got = text(tones, Some(hz));
                assert_eq!(got.as_deref(), Some("K1ABC"), "{tones:?}");
            }
            assert_ne!(text([hz, hz], Some(hz)).as_deref(), Some("K1ABC"));
        }
    }

    /// The sound of a key at this tone, `from` samples of it after the start of `x`, on top of it.
    fn add(x: &mut [f32], key: &[bool], from: usize, hz: f64, level: f32) {
        let tone = cw_testkit::tone(hz, level.into(), x.len());
        for (i, (x, tone)) in x.iter_mut().zip(tone).enumerate().skip(from) {
            *x += match key.get((i - from) / 16) {
                Some(true) => tone,
                _ => 0.0,
            };
        }
    }

    /// The order for the whole of a sound with a station at 600 Hz.
    fn order_for(audio: &[f32], one_station: bool) -> Order<'_> {
        Order {
            audio: audio.into(),
            net: Vec::new().into(),
            text: Vec::new().into(),
            tone_hz: 600.0,
            other_hz: None,
            whole: [true, true],
            sure: false,
            one_station: one_station.then_some([0, audio.len() / 128]),
            tuned_hz: 600.0,
            apart_hz: None,
            chances: None,
            station: None,
        }
    }

    const OURS: &str = "CQ TEST DE K1ABC K1ABC TEST";

    #[test]
    fn two_stations_at_the_same_time_give_the_text_of_ours() {
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let (key, _) = keyed("UR 5NN 5NN QTH LONDON NAME JOHN JOHN", 21);
        for (hz, level) in [(610.0, 0.1), (625.0, 0.05), (582.0, 0.15), (555.0, 0.15)] {
            let mut x = audio(OURS, 0.01);
            add(&mut x, &key, 0, hz, level);
            let mixed = r.make(&order_for(&x, false)).unwrap();
            assert!(mixed.text != OURS || hz == 555.0, "{hz}");
            let reading = r.make(&order_for(&x, true)).unwrap();
            assert_eq!(reading.text, OURS, "{hz}");
            // the times are those of the whole sound, and the tone is that of ours
            let first = &reading.chars[0];
            assert!((first.start_s - 1.0).abs() < 0.05 && (first.tone_hz - 600.0).abs() < 1.0);
            // the channel has gone over to the other one: ours is where it was tuned to
            let mut order = order_for(&x, true);
            (order.tone_hz, order.one_station) = (hz, Some([200, x.len() / 128]));
            let late = r.make(&order).unwrap();
            assert!(OURS.ends_with(&late.text), "{hz}: {}", late.text);
            let last = |r: &Reading| r.chars.last().unwrap().end_s;
            assert!(late.chars.len() >= 15 && (last(&late) - last(&reading)).abs() < 0.03);
            assert!((late.apart_hz.unwrap()[0] - 600.0).abs() < 0.5, "{hz}");
        }
    }

    #[test]
    fn a_station_alone_is_read_with_the_same_work_as_without_the_rule() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        for sigma in [0.001, 0.02, 0.05] {
            for x in [
                audio(OURS, sigma),
                super::super::tests::audio_by_hand(OURS, sigma),
            ] {
                let [on, off] = [true, false].map(|on| r.make(&order_for(&x, on)).unwrap());
                assert_eq!(on, off);
                assert!(on.apart_hz.is_none() && on.weighed > 0);
            }
        }
    }

    #[test]
    fn what_a_station_sends_that_waits_for_ours_is_not_taken_out() {
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        for (hz, level) in [(620.0, 0.1), (572.0, 0.05), (606.5, 0.15)] {
            let (first, _) = keyed("CQ TEST K1ABC", 25);
            let mut x = [audio("CQ TEST K1ABC", 0.01), audio("", 0.01)].concat();
            x.extend(cw_testkit::noise(0.01, 8 * 8000, 77));
            add(
                &mut x,
                &keyed("DL2XYZ 5NN", 21).0,
                16 * first.len(),
                hz,
                level,
            );
            let [on, off] = [true, false].map(|on| r.make(&order_for(&x, on)));
            assert_eq!(on, off, "{hz}");
            assert!(on.unwrap().apart_hz.is_none());
        }
    }

    #[test]
    fn the_other_station_may_go_on_when_ours_is_over() {
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let mut x = audio("K1ABC K1ABC", 0.01);
        let over_s = x.len() as f64 / 8000.0 - 1.0;
        x.extend(cw_testkit::noise(0.01, 6 * 8000, 77));
        let (key, _) = keyed("UR 5NN 5NN QTH LONDON NAME JOHN JOHN", 21);
        add(&mut x, &key, 0, 622.0, 0.1);
        let reading = r.make(&order_for(&x, true)).unwrap();
        assert_eq!(reading.text, "K1ABC K1ABC");
        // in the next part ours is not there any more: nothing is taken out, and nothing is made up for ours
        let mut order = order_for(&x, true);
        order.apart_hz = reading.apart_hz;
        order.one_station = Some([(over_s / 0.016) as usize + 60, x.len() / 128]);
        assert!(r.make(&order).is_none_or(|r| r.apart_hz.is_none()));
    }

    /// The letters of a text.
    fn letters(text: &str) -> Vec<u8> {
        let text = encode(text).unwrap();
        text.into_iter().filter(|t| *t != SPACE).collect()
    }

    /// A reading with these letters.
    fn reading(text: &str) -> Vec<SecondChar> {
        let sign = |token| SecondChar {
            token,
            ..SecondChar::default()
        };
        letters(text).into_iter().map(sign).collect()
    }

    #[test]
    fn the_network_tells_which_of_two_stations_it_has_heard() {
        let is_other = |net: &str, one: &str, other: &str| {
            super::is_other(&letters(net), &reading(one), &reading(other))
        };
        // the one with more of its letters
        let net = "TU LY7T 5NN 5";
        assert!(!is_other(net, "TU LY7T 5NN 5", "WD5IW EE"));
        assert!(is_other(net, "HS 5I E5", "TU LY7T 5NN 5"));
        assert!(!is_other(net, "TU LY7T 5NN 5 EE", "TU LY7T 5NN 5"));
        // a stronger one covers it in the end: the network has more letters of that one
        let net = "R TU DK5FP/P G7FP/P";
        let (strong, ours) = ("SNB CQ DX DE G7FP/P G7FP/P", "R TU DB3MTD TEST");
        assert!(missing(&letters(net), &reading(strong)) < missing(&letters(net), &reading(ours)));
        assert!(is_other(net, strong, ours));
        // but not when the stronger one has the first letters as well
        assert!(!is_other(net, "R TU DK5FT/P G7FP/P", ours));
        // a text of a letter or two
        assert!(!is_other("K", "K", "TU") && is_other("K", "TU", "K"));
        assert!(!is_other("", "TU", "K"));
    }

    #[test]
    fn the_letters_that_a_reading_has_not_are_counted_wherever_it_begins() {
        let missing = |text: &str, of: &str| super::missing(&letters(text), &reading(of));
        assert_eq!(missing("LY7T 5NN5", "TU LY7T 5NN 5 EE"), 0);
        assert_eq!(missing("O4LHR TU", "YO4LHR TU SNN 2O"), 0);
        assert_eq!(missing("LY7T", "LY5T"), 1);
        assert_eq!(missing("LY7T", "LY T"), 1);
        assert_eq!(missing("LY7T", "6FW"), 4);
        assert_eq!(missing("LY7T", ""), 4);
        assert_eq!(missing(" ", "TEST"), 0);
    }

    #[test]
    fn a_character_that_comes_right_after_a_silence_is_written_once() {
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        let (first, second) = (keyed("K1ABC", 25), keyed("DL2XYZ", 25));
        let end = first.1.last().unwrap().1;
        // the stretch ends in the row before the one in which the network writes the "D", which it does up to a dot too late
        for late in [0.0, 0.02, 0.04] {
            let rows = written("K1ABC");
            let last = rows.iter().rposition(|r| token(r) != BLANK).unwrap() + 94;
            let d_end = second.1[2].1;
            let at = ((out_time(last as u64 + 1) - 0.15 - late) * 500.0) as usize - d_end;
            assert!(at > end);
            let mut key = first.0[..end].to_vec();
            key.resize(at, false);
            key.extend(&second.0);
            key.resize(key.len() + 600, false);
            let sound = super::super::tests::sound(&key, 0.05, 21);
            for sure in [false, true] {
                let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
                s.push(&sound, 600.0, Some(0));
                let one = [rows[..last - 93].concat(), row(BLANK, 1.0).repeat(94)].concat();
                let one = s.stretch(&one, 0, last as u64, End::Silence, &[]);
                let d_row = written("DL2XYZ").iter().position(|r| token(r) != BLANK);
                let mut two = written("DL2XYZ").split_off(d_row.unwrap());
                if sure {
                    two = two.iter().map(|r| row(token(r), 0.99)).collect();
                }
                let n = two.len() as u64;
                let from = last as u64 + 1;
                let two = s.stretch(&two.concat(), from, from + n - 1, End::Stream, &[]);
                let text = |job: &Job, text: &str| {
                    let network = encode(text).unwrap();
                    decode(&job.read(&network).map_or(network, |t| t.tokens))
                };
                assert_eq!(text(&one, "K1ABC"), "K1ABC", "{late} {sure}");
                assert_eq!(text(&two, "DL2XYZ").trim(), "DL2XYZ", "{late} {sure}");
            }
        }
    }

    #[test]
    fn only_a_part_that_goes_on_begins_its_clip_much_earlier() {
        let e = encode("E").unwrap()[0];
        let rows = |n: usize| [row(e, 0.8), row(BLANK, 1.0).repeat(n - 1)].concat();
        // a part with 59 blank rows at its end, and so many more before the next one
        let back_of = |segments: bool, parts: bool, silent: u64| {
            let mut s = sound();
            s.in_segments(segments);
            s.in_parts(parts);
            for j in 0..700u64 {
                s.push(&[0.1; 128], 600.0, None);
                s.keep(&row(BLANK, 1.0), j);
            }
            s.push(&[0.1; 128 * 400], 600.0, Some(700));
            s.stretch(&rows(60), 700, 759, End::Inside(None), &[]);
            let next = 760 + silent;
            for j in 760..next {
                s.keep(&row(BLANK, 1.0), j);
            }
            let job = s.stretch(&rows(100), next, next + 99, End::Silence, &[]);
            assert_eq!(job.net.len() / VOCAB, job.from + 100);
            (
                out_time(next) - job.clip.unwrap().first as f64 * 0.016,
                job.goes_on,
            )
        };
        let near = |(back, goes_on): (f64, bool), want: f64, on: bool| {
            assert!(
                (back - want).abs() < 0.017 && goes_on == on,
                "{back} {goes_on}"
            );
        };
        let back = |segments: bool, silent: u64| back_of(segments, false, silent);
        near(back(true, 0), SEGMENTS_BEFORE_S, true);
        near(back(true, 34), SEGMENTS_BEFORE_S, true);
        near(back_of(true, true, 0), SEGMENTS_BEFORE_S, true);
        near(back_of(true, true, 35), 2.08, false);
        // a silence of 1.5 s: another transmission
        near(back(true, 35), 2.08, false);
        near(back(false, 35), 2.08, false);
        // no further back than the rows go
        let most = BEFORE_ROWS as f64 * 0.016 + out_time(0);
        near(back(false, 0), most, true);
        assert!(PARTS_BEFORE_ROWS as f64 * 0.016 > SEGMENTS_BEFORE_S);
    }

    /// Two jobs of a short part and the one after it: the sound of `text`, cut in the middle of the gap `cut`, the second one sure or not.
    fn two_parts(text: &str, cut: usize, sure: bool, parts: bool) -> [Job; 2] {
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let reader = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let mut rows = written_with(text, 0.24);
        let cut = gaps(&rows)[cut];
        if sure {
            for r in &mut rows[cut..] {
                *r = row(token(r), 0.99);
            }
        }
        let mut s = Sound::new(Arc::new(reader), HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(parts);
        s.push(&sound, 600.0, Some(0));
        let next = (cut..).find(|j| token(&rows[*j]) != BLANK).unwrap();
        let end = End::Inside(Some((next as u64, token(&rows[next]))));
        let later = rows[cut..(cut + 40).min(rows.len())].concat();
        let (to, last) = (cut as u64, rows.len() as u64 - 1);
        let first = s.stretch(&rows[..cut].concat(), 0, to - 1, end, &later);
        assert_eq!(first.own_net().len() / VOCAB, cut);
        assert!(first.net.len() / VOCAB > cut);
        // it hears the rows after it, not only the next character
        let heard_s = first.clip.as_ref().unwrap().audio.len() as f64 / 8000.0;
        let to_s = out_time((to - 1 + 40).min(last).max(next as u64)) + AFTER_S;
        assert!((heard_s - to_s).abs() < 0.02, "{heard_s} {to_s}");
        let second = s.stretch(&rows[cut..].concat(), to, last, End::Stream, &[]);
        [first, second]
    }

    #[test]
    fn a_part_tells_the_next_one_how_fast_the_station_is() {
        let text = "K1ABC DL2XYZ";
        let [first, second] = two_parts(text, 5, false, true);
        assert_eq!(first.station_before(), None);
        first.read(&encode("K1ABC").unwrap()).unwrap();
        let told = second.station_before().unwrap();
        assert!(
            (told.wpm - 24.0).abs() < 1.5 && told.class == MACHINE,
            "{told:?}"
        );
        // the highest speed counts, and the last class; without a reading it stays
        let at = |wpm: f64, class: usize| Some(Station { wpm, class });
        assert_eq!(second.station(at(12.0, 3)), at(told.wpm, 3));
        assert_eq!(second.station(at(30.0, 3)), at(30.0, 3));
        assert_eq!(second.station(None), Some(told));
        let sound = second.clip.as_ref().unwrap();
        assert_eq!(second.order(sound, &[]).station, Some(told));
        // longer segments work as before
        let [first, second] = two_parts(text, 5, false, false);
        first.read(&encode("K1ABC").unwrap()).unwrap();
        assert_eq!(
            (second.station_before(), second.station(at(30.0, 3))),
            (None, None)
        );
    }

    #[test]
    fn what_is_known_of_the_station_ends_with_a_cut_of_the_sound() {
        let text = "K1ABC DL2XYZ K1ABC DL2XYZ";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        let rows = written_with(text, 0.24);
        let space = |n: usize| {
            let mut at = (0..rows.len()).filter(|j| token(&rows[*j]) == SPACE);
            let at = at.nth(n).unwrap();
            gaps(&rows).into_iter().rfind(|g| *g < at).unwrap()
        };
        let borders = [0, space(0), space(1), rows.len()];
        let known = |is_cut: bool| {
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            let mut jobs = Vec::new();
            for (i, b) in borders.windows(2).enumerate() {
                let to = if i == 2 { sound.len() } else { b[1] * 128 };
                let half = (b[0] * 128 + to) / 2;
                s.push(&sound[b[0] * 128..half], 600.0, Some(b[0] as u64));
                if is_cut && i == 1 {
                    s.cut();
                }
                s.push(&sound[half..to], 600.0, Some(b[0] as u64));
                let next = (b[1]..rows.len()).find(|j| token(&rows[*j]) != BLANK);
                let end = next.map_or(End::Stream, |j| {
                    End::Inside(Some((j as u64, token(&rows[j]))))
                });
                let part = rows[b[0]..b[1]].concat();
                jobs.push(s.stretch(&part, b[0] as u64, b[1] as u64 - 1, end, &[]));
            }
            assert!(jobs[1].goes_on && jobs[2].goes_on);
            jobs[0].read(&row_of("K1ABC")).unwrap();
            let second = jobs[1].station_before();
            jobs[1].read(&row_of(" DL2XYZ"));
            [second, jobs[2].station_before()]
        };
        assert!(known(false).iter().all(Option::is_some));
        // the first part has told about its station, but another one may have come
        assert_eq!(known(true), [None, None]);
    }

    #[test]
    fn a_part_that_nobody_reads_again_knows_when_its_letters_were_written() {
        let text = "K1ABC DL2XYZ";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
        let rows = written_with(text, 0.24);
        let cut = gaps(&rows)[2];
        let mut s = Sound::new(reader, HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(true);
        s.push(&sound, 600.0, Some(0));
        // the sound of the second part is not whole, and the network is not sure of it
        s.cut();
        s.stretch(
            &rows[..cut].concat(),
            0,
            cut as u64 - 1,
            End::Inside(None),
            &[],
        );
        let last = rows.len() as u64 - 1;
        let mut job = s.stretch(&rows[cut..].concat(), cut as u64, last, End::Stream, &[]);
        assert!(job.clip.is_none() && !job.sure && job.goes_on);
        let first = super::written(&rows[cut..].concat(), cut as u64, 1.0)[0].clone();
        let tail = Tail {
            written_s: first.time_s - 0.02,
            dot_s: 0.05,
            word: vec![first.token],
            ..Tail::of(&[])
        };
        job.known = OnceCell::from(tail);
        assert_eq!(job.twice(&[first.token, row_of("E")[0]], None), 1);
    }

    #[test]
    fn an_empty_part_hands_on_the_space_that_it_was_left() {
        let [_, mut job] = two_parts("K1ABC DL2XYZ", 5, true, true);
        let before = Tail {
            owes_space: true,
            ..Tail::of(&[])
        };
        job.known = OnceCell::from(before.clone());
        // the text of the network is empty, or a space, which is the one that was missing
        assert!(job.tail(&[]).owes_space);
        assert!(!job.tail(&[SPACE]).owes_space && job.tail(&[SPACE]).space);
        // nothing is left of a reading
        job.end = End::Inside(Some((job.rows[1] + 5, row_of("E")[0])));
        job.own.space = false;
        let (text, tail) = job.part(&[], job.rows[0], &before, false);
        assert!(text.tokens.is_empty() && tail.owes_space);
    }

    #[test]
    fn a_text_whose_only_letter_was_there_already_is_no_empty_second_opinion() {
        let [_, job] = two_parts("K1ABC DL2XYZ", 5, true, true);
        let left = |text: &str, n: usize| {
            let t = job.without(None, &row_of(text), n);
            (decode(&t.tokens), t.second)
        };
        assert!(job.sure);
        assert_eq!(left("C", 1), (String::new(), false));
        assert_eq!(left("C ", 1), (" ".to_string(), false));
        assert_eq!(left("CE", 1), ("E".to_string(), true));
    }

    #[test]
    fn a_reading_that_is_empty_because_the_part_before_has_its_letter_says_not_that_nobody_sent() {
        // the network writes only the last letter after the cut; `after_s` = when the text before ends, from there on
        let read = |after_s: Option<f64>, text: &str| {
            let [_, mut second] = two_parts("CQ K1ABC", 6, false, true);
            let own = second.own.written_s;
            let mut tail = second.before.clone();
            if let Some(after_s) = after_s {
                (tail.written_s, tail.dot_s) = (own + after_s, 0.05);
                tail.word = row_of("K1ABC");
            }
            second.known = OnceCell::from(tail);
            let t = second.read(&row_of(text)).unwrap();
            (decode(&t.tokens), t.second)
        };
        assert_eq!(read(None, "C"), ("C".to_string(), true));
        // the reading of the part before has taken it
        assert_eq!(read(Some(0.1), "C"), (String::new(), false));
        // the network has read another one there
        assert_eq!(read(Some(0.1), "N"), (String::new(), false));
        // more letters than that one: the others were noise
        assert_eq!(read(Some(0.1), "CEE"), (String::new(), true));
    }

    #[test]
    fn a_reading_of_two_letters_tells_nothing_about_the_station() {
        let reading = |text: &str| {
            let r = reader(SecondConfig::default(), &[]);
            let clip = r.prepare(&audio(text, 0.02), 600.0).unwrap();
            r.read(&clip, &[], "", None).unwrap()
        };
        assert_eq!(station_of(&reading("TU")), None);
        assert!(station_of(&reading("TEST")).is_some());
        assert_eq!(station_of(&Reading::default()), None);
    }

    #[test]
    fn the_space_between_two_parts_is_in_the_second_one() {
        let text = "K1ABC DL2XYZ";
        let all = written_with(text, 0.24);
        // the last gap before the space of the network: the cut lies between two words
        let cut = gaps(&all)
            .iter()
            .position(|g| *g > (0..).find(|j| token(&all[*j]) == SPACE).unwrap())
            .unwrap()
            - 1;
        for sure in [false, true] {
            let [first, second] = two_parts(text, cut, sure, true);
            let one = first.read(&encode("K1ABC").unwrap()).unwrap();
            assert_eq!(decode(&one.tokens), "K1ABC", "{sure}");
            // the network has written it there, too: there is one, not two
            let two = second.read(&row_of(" DL2XYZ"));
            let two = two.map_or(" DL2XYZ".to_string(), |t| decode(&t.tokens));
            assert_eq!(two, " DL2XYZ", "{sure}");
        }
        // the network wrote none, and nobody reads the second one again: the first one has heard it
        let [first, second] = two_parts(text, cut, true, true);
        first.known.get_or_init(|| first.before.clone());
        let tail = Tail {
            owes_space: true,
            ..Tail::of(&[])
        };
        second.known.set(tail).unwrap();
        assert!(second.is_owed(&row_of("DL2XYZ")) && !second.is_owed(&row_of(" DL2XYZ")));
        let two = second.read(&row_of("DL2XYZ")).unwrap();
        assert_eq!(decode(&two.tokens), " DL2XYZ");
        assert_eq!(two.times.len(), two.tokens.len());
        // together with the spaces beside a `=`
        let two = second.read(&row_of("DL2XYZ=TU")).unwrap();
        assert_eq!(decode(&two.tokens), " DL2XYZ = TU");
        assert_eq!(two.times.len(), two.tokens.len());
    }

    #[test]
    fn a_reading_with_a_break_in_a_word_gets_its_spaces_and_their_times() {
        let text = "TU=K1ABC";
        let sound = audio(text, 0.05);
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let clip = r.prepare(&sound, 600.0).unwrap();
        assert_eq!(r.read(&clip, &[], "", None).unwrap().text, text);
        let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
        s.push(&sound, 600.0, Some(0));
        let rows = written(text).concat();
        let last = (rows.len() / VOCAB) as u64 - 1;
        let job = s.stretch(&rows, 0, last, End::Stream, &[]);
        assert!(job.clip.is_some());
        let read = job.read(&row_of("TU=K1")).unwrap();
        assert_eq!(decode(&read.tokens), "TU = K1ABC");
        assert!(read.second && read.times.len() == read.tokens.len());
        assert!(read.times.is_sorted());
    }

    #[test]
    fn a_letter_that_the_part_before_has_taken_comes_once() {
        // the network writes the S after the cut; `told` = the text before with the time of its last letter, and its dot
        let again = |parts: bool, told: &str, after_s: f64, dot_s: f64, text: &str| {
            let [_, mut second] = two_parts("K1ABC DL2XYZ", 5, true, true);
            second.parts = parts;
            let rows = second.own_net()[second.from * VOCAB..].to_vec();
            let first = super::written(&rows, second.rows[0], 1.0);
            let first = first.iter().find(|c| c.token != SPACE).unwrap();
            let tail = Tail {
                written_s: first.time_s + after_s,
                dot_s,
                word: row_of(told),
                ..Tail::of(&[])
            };
            let letters = first.token;
            second.known = OnceCell::from(tail);
            let text = text.replace('_', &decode(&[letters]));
            let n = second.twice(&row_of(&text), None);
            let left = second.without(None, &row_of(&text), n);
            assert!(left.times.len() == left.tokens.len() || left.times.is_empty());
            (decode(&[letters]), decode(&left.tokens))
        };
        let (d, _) = again(true, "X", 0.0, 0.05, "_");
        let taken = format!("K{d}");
        assert_eq!(again(true, &taken, -0.02, 0.05, "_E").1, "E");
        // with the space of the network before it
        assert_eq!(again(true, &taken, -0.02, 0.05, " _E").1, "E");
        // another letter, the same one sent again, a text that no reading has told, and a segment
        assert_eq!(again(true, "KE", -0.02, 0.05, "_E").1, format!("{d}E"));
        assert_eq!(again(true, &taken, -0.6, 0.05, "_E").1, format!("{d}E"));
        assert_eq!(again(true, &taken, -0.02, 0.0, "_E").1, format!("{d}E"));
        assert_eq!(again(false, &taken, -0.02, 0.05, "_E").1, format!("{d}E"));
    }

    #[test]
    fn the_trust_in_the_rows_is_that_of_the_stretch() {
        let mut rows = written_with("K1ABC DL2XYZ", 0.24);
        for (j, r) in rows.iter_mut().enumerate() {
            *r = row(token(r), if j % 3 == 0 { 0.8 } else { 0.95 });
        }
        let mut trust = Trust::new(1.3);
        assert!(trust.until(1000) == 0.0);
        for (r, j) in rows.iter().zip(7..) {
            trust.push(j, r);
        }
        for cut in gaps(&rows) {
            let want = mean(&super::written(&rows[..cut].concat(), 7, 1.3));
            assert!((trust.until(7 + cut as u64) - want).abs() < 1e-9, "{cut}");
        }
        // after a cut the rest counts
        let cut = gaps(&rows)[4];
        trust.restart(7 + cut as u64, &rows[cut..].concat());
        let last = 7 + rows.len() as u64;
        let mut rest = super::written(&rows[cut..].concat(), 7 + cut as u64, 1.3);
        if token(&rows[rows.len() - 1]) != BLANK {
            // the last character is not over
            rest.pop();
        }
        assert!((trust.until(last) - mean(&rest)).abs() < 1e-9);
    }

    #[test]
    fn a_text_by_hand_is_read_as_a_part_only_when_a_segment_is_divided_and_the_network_is_unsure() {
        let e = encode("E").unwrap()[0];
        let short = |by_hand: bool, parts: bool, early: bool, p: f32| {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            let mut s = Sound::new(Arc::new(reader(cfg, &[])), HeardCalls::default(), 1.0);
            assert_eq!(s.trust().is_some(), by_hand);
            s.in_parts(parts);
            s.is_early(early);
            s.push(&[0.1; 128 * 200], 600.0, Some(0));
            let rows = [row(e, p), row(BLANK, 1.0).repeat(50)].concat();
            let next = End::Inside(Some((80, e)));
            s.stretch(&rows, 0, 50, next, &row(BLANK, 1.0)).short
        };
        assert!(short(true, true, true, 0.8));
        for (by_hand, parts, early, p) in [
            (true, true, true, 0.99),
            (true, true, false, 0.8),
            (true, false, true, 0.8),
            (false, false, false, 0.8),
        ] {
            assert!(
                !short(by_hand, parts, early, p),
                "{by_hand} {parts} {early} {p}"
            );
        }
        // outside conversations every part is one
        assert!(short(false, true, false, 0.8) && short(false, true, true, 0.99));
    }

    #[test]
    fn the_sound_is_kept_since_a_little_before_the_transmission() {
        let mut s = sound();
        let blank = row(BLANK, 1.0);
        // a minute of silence: the rows come half a second after their sound
        for j in 0..3750u64 {
            s.push(&[0.1; 128], 600.0, None);
            if j >= 31 {
                s.keep(&blank, j - 31);
            }
        }
        assert_eq!(s.end(), 3750 * 128);
        assert_eq!(s.before.len(), BEFORE_ROWS * VOCAB);
        // the oldest sound is that of the oldest row that is kept, one push later
        assert_eq!(s.gone / 128, 3750 - 31 - 1 - BEFORE_ROWS as u64);
        assert!(s.bytes() < 400_000, "{}", s.bytes());
        // while a transmission goes on nothing after its start is forgotten
        let start = 3719;
        for _ in 0..3000 {
            s.push(&[0.2; 128], 601.0, Some(start));
        }
        assert_eq!(s.gone, (start - BEFORE_ROWS as u64) * 128);
        let e = encode("E").unwrap()[0];
        let rows = [row(e, 0.8), blank.repeat(99)].concat();
        let job = s.stretch(&rows, start, start + 99, End::Silence, &[]);
        let c = job.clip.as_ref().unwrap();
        // a row for every 16 ms: it begins 2 s and a dot before the time of the first one
        let (from_s, want) = (c.first as f64 * 0.016, out_time(start) - 2.08);
        assert!((from_s - want).abs() <= 0.0161, "{from_s} {want}");
        let to = from_s + c.audio.len() as f64 / 8000.0;
        assert!((to - out_time(start + 99) - AFTER_S).abs() < 1e-3);
        // that of the time at which the network wrote its only letter, a moment before the channel moved
        assert!((c.tone_hz - 600.0).abs() < 1e-9 && c.other_hz.is_none());
        assert_eq!(job.from as u64, start - c.first);
        assert_eq!(job.net.len() / VOCAB, job.from + 100);
        assert!(job.net[job.from * VOCAB..] == rows[..]);
        // when its rows have come, the room is given back
        for j in start + 100..start + 3000 {
            s.keep(&blank, j);
        }
        s.push(&[0.1; 128], 600.0, None);
        assert!(s.bytes() < 400_000, "{}", s.bytes());
        assert_eq!(s.done, Some(start + 99));
    }

    #[test]
    fn the_sound_is_not_read_when_the_network_is_sure_or_when_it_was_cut() {
        let e = encode("E").unwrap()[0];
        let rows = |p: f32| [row(e, p), row(BLANK, 1.0).repeat(94)].concat();
        let after = |p: f32, cut: Option<u64>| {
            let mut s = sound();
            for j in 0..400u64 {
                if cut == Some(j) {
                    s.cut();
                }
                s.push(&[0.1; 128], 600.0, (j > 200).then_some(200));
                if j < 200 {
                    s.keep(&row(BLANK, 1.0), j);
                }
            }
            s.stretch(&rows(p), 200, 294, End::Stream, &[])
        };
        let first = |j: Job| j.clip.map(|c| c.first);
        let all = first(after(0.96, None)).unwrap();
        assert!(first(after(0.98, None)).is_none());
        // it was cut inside the transmission, or when its first character had begun
        for cut in [250, 195] {
            let job = after(0.96, Some(cut));
            assert!(job.net.is_empty() && job.read(&[e]).is_none());
            assert!(first(job).is_none());
        }
        // a cut before it: the clip does not go further back
        assert_eq!(first(after(0.96, Some(50))), Some(all));
        assert_eq!(first(after(0.96, Some(170))), Some(170));
        assert!(all < 100);
        // the rows of a text that is sure are enough, with or without the sound
        let job = after(0.98, Some(250));
        assert_eq!((job.from, job.net.len()), (200, 295 * VOCAB));
        assert!(job.read(&[e]).is_none());
    }

    #[test]
    fn a_part_after_a_cut_is_read_when_its_own_sound_is_whole() {
        let e = encode("E").unwrap()[0];
        let rows = |blanks: usize| [row(e, 0.8), row(BLANK, 1.0).repeat(blanks)].concat();
        // the last character before the second part stands in the row 500; the sound is cut before the row `cut` comes
        let first = |cut: u64| {
            let mut s = sound();
            s.in_segments(true);
            for j in 0..700u64 {
                if j == cut {
                    s.cut();
                }
                s.push(&[0.1; 128], 600.0, Some(0));
            }
            let part = [rows(499), rows(59)].concat();
            s.stretch(&part, 0, 559, End::Inside(None), &[]);
            let second = s.stretch(&rows(99), 560, 659, End::Silence, &[]);
            assert!(second.goes_on);
            second.clip.map(|c| c.first)
        };
        let whole = first(5000).unwrap();
        assert!((180..200).contains(&whole), "{whole}");
        assert_eq!(first(100), Some(whole));
        assert_eq!(first(400), Some(400));
        assert_eq!([505, 600].map(first), [None, None]);
    }

    #[test]
    fn a_callsign_counts_as_heard_when_all_of_it_is_sure() {
        let calls = ["K1ABC", "K1AB", "DL2XYZ", "XYZ1A"];
        let reader = Arc::new(reader(SecondConfig::default(), &calls));
        // the parts of a transmission: the text, and how sure the network is
        let heard = |parts: &[(&str, f32)]| {
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            let mut at = 0;
            for (i, (text, p)) in parts.iter().enumerate() {
                let rows: Vec<f32> = row_of(text)
                    .iter()
                    .flat_map(|t| [row(*t, *p), row(BLANK, 1.0).repeat(9)].concat())
                    .collect();
                let n = (rows.len() / VOCAB) as u64;
                let end = parts.get(i + 1).map_or(End::Silence, |next| {
                    End::Inside(Some((at + n, row_of(next.0)[0])))
                });
                s.stretch(&rows, at, at + n - 1, end, &[]);
                at += n;
            }
            let known = |c: &&str| s.heard.knows(&s.reader.calls, &encode(c).unwrap());
            calls.into_iter().filter(known).collect::<Vec<_>>()
        };
        assert_eq!(heard(&[("K1ABC DE DL2XYZ", 0.99)]), ["K1ABC", "DL2XYZ"]);
        assert!(heard(&[("K1ABC DE DL2XYZ", 0.9)]).is_empty());
        // "K1AB" is only the start of a callsign
        assert_eq!(heard(&[("DE K1AB", 0.99), ("C DE", 0.99)]), ["K1ABC"]);
        assert!(heard(&[("DE K1AB", 0.99), ("C DE", 0.9)]).is_empty());
        assert!(heard(&[("DE A", 0.9), ("K1ABC DE", 0.99)]).is_empty());
        // a word in three parts
        let three = [("DE K", 0.99), ("1AB", 0.99), ("C TU", 0.99)];
        assert_eq!(heard(&three), ["K1ABC"]);
        // the space comes with the next part: the word was over
        for p in [0.99, 0.9] {
            assert_eq!(heard(&[("DE K1AB", 0.99), (" C DE", p)]), ["K1AB"]);
        }
    }

    #[test]
    fn a_callsign_in_a_text_that_is_sure_is_put_right() {
        // "A4XYZ" at 30 WPM, a second after the start of the rows
        let mut rows: Vec<Vec<f32>> = vec![row(BLANK, 1.0); 300];
        let (mut at, mut first) = (1.0, None);
        for t in encode("A4XYZ").unwrap() {
            at += 0.04 * (dots(t) + 3.0);
            let j = ((at - 0.189) / 0.016_f64).round() as usize;
            rows[j] = row(t, 0.99);
            first = first.or(Some(j));
        }
        let first = first.unwrap();
        let r = Arc::new(reader(SecondConfig::default(), &["EA4XYZ"]));
        let mut s = Sound::new(r, HeardCalls::default(), 1.0);
        for (j, r) in rows[..first].iter().enumerate() {
            s.keep(r, j as u64);
        }
        let job = s.stretch(
            &rows[first..].concat(),
            first as u64,
            299,
            End::Silence,
            &[],
        );
        assert!(job.clip.is_none());
        let read = job.read(&row_of(" A4XYZ ")).unwrap();
        assert_eq!(read.tokens, row_of(" EA4XYZ "));
        // every letter has the time of the first one that the network has written
        assert_eq!(read.times.len(), read.tokens.len());
        let want = out_time(first as u64);
        assert!(read.times.iter().all(|t| (t - want).abs() < 1e-9));
        assert!(job.read(&row_of("EA4XYZ")).is_none());
        // a word that is divided; the rows do not have the report
        let read = job.read(&row_of(" EA4XYZ5NN")).unwrap();
        assert_eq!(read.tokens, row_of(" EA4XYZ 5NN"));
        assert!(read.times.len() == read.tokens.len() && read.second);
        // the same when its sound is read, too, and has nothing better
        let cfg = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let r = Arc::new(reader(cfg, &["EA4XYZ"]));
        let mut s = Sound::new(r, HeardCalls::default(), 1.0);
        for (j, r) in rows[..first].iter().enumerate() {
            s.push(&[0.0; 128], 600.0, None);
            s.keep(r, j as u64);
        }
        s.push(&vec![0.0; 40_000], 600.0, Some(first as u64));
        let job = s.stretch(
            &rows[first..].concat(),
            first as u64,
            299,
            End::Silence,
            &[],
        );
        assert!(job.clip.is_some());
        let read = job.read(&row_of(" A4XYZ ")).unwrap();
        assert_eq!(read.tokens, row_of(" EA4XYZ "));
    }

    #[test]
    fn behind_a_filter_the_noise_before_a_text_that_is_sure_is_no_start_of_a_sign() {
        use crate::second::receiver::tests::filtered;
        // the network hears any sign easily in the noise before "A4XYZ" (30 WPM)
        let mut noise = vec![-6.0; VOCAB];
        noise[usize::from(BLANK)] = -0.13;
        let mut rows: Vec<Vec<f32>> = vec![noise; 300];
        let (mut at, mut first) = (2.0, None);
        for t in encode("A4XYZ").unwrap() {
            at += 0.04 * (dots(t) + 3.0);
            let j = ((at - 0.189) / 0.016_f64).round() as usize;
            rows[j] = row(t, 0.99);
            first = first.or(Some(j));
        }
        let first = first.unwrap();
        let sound = &audio("TEST EA4XYZ EA4XYZ TEST", 0.05)[..300 * 128];
        let read = |sound: &[f32], cut: f64| {
            let cfg = SecondConfig {
                cut,
                ..SecondConfig::default()
            };
            let r = Arc::new(reader(cfg, &["EA4XYZ"]));
            let mut s = Sound::new(r, HeardCalls::default(), 1.0);
            let (before, after) = sound.split_at(first * 128);
            for (r, (j, x)) in rows.iter().zip(before.chunks(128).enumerate()) {
                s.push(x, 600.0, None);
                s.keep(r, j as u64);
            }
            s.push(after, 600.0, Some(first as u64));
            let job = s.stretch(
                &rows[first..].concat(),
                first as u64,
                299,
                End::Silence,
                &[],
            );
            assert!(job.sure && job.clip.is_none());
            job.read(&row_of("A4XYZ")).map(|t| decode(&t.tokens))
        };
        // a lost start that costs so much needs the voice of the network
        let behind = filtered(sound, 475.0, 725.0);
        assert_eq!(read(sound, 21.0).as_deref(), Some("EA4XYZ"));
        assert_eq!(read(&behind, 21.0), None);
        // and one that costs as much as usual does not
        assert_eq!(read(&behind, 4.6).as_deref(), Some("EA4XYZ"));
        // but behind a filter so narrow that the sound tells nothing the text stays
        let narrow = filtered(sound, 550.0, 650.0);
        assert_eq!(read(&narrow, 4.6), None);
    }

    #[test]
    fn the_words_of_a_text_that_is_sure_have_the_times_of_the_rows() {
        let rows = written("TEST K1ABC").concat();
        let at = |n: usize| {
            let first = |c: &DecodedChar| (c.token != SPACE).then_some(c.time_s);
            let all = super::written(&rows, 1000, 1.0);
            all.iter().filter_map(first).nth(n).unwrap()
        };
        assert!(at(0) > out_time(1000) && at(4) > at(0) + 1.0);
        let text = |s: &str| encode(s).unwrap();
        // " TEST K1ABC " in other letters: the space between two words belongs to the second
        let tokens = [&[SPACE][..], &text("TOST EK1ABC"), &[SPACE]].concat();
        let times = word_times(&rows, 1000, &tokens);
        let want = [vec![at(0); 5], vec![at(4); 8]].concat();
        assert_eq!(times.len(), want.len());
        assert!(times.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-9));
        // words of the rows that are several in the text, one word or other ones; also when a letter came or went somewhere
        for (s, want) in [
            ("TE ST K1ABC", &[0, 2, 4][..]),
            ("ATE ST K1ABC", &[0, 2, 4]),
            ("TE ST K1 ABC", &[0, 2, 4, 6]),
            ("ST K1 ABC", &[2, 4, 6]),
            ("TES K1ABC", &[0, 4]),
            ("TESTK1ABC", &[0]),
            ("TESTK1 ABC", &[0, 6]),
            ("TEST DK1AB", &[0, 4]),
            ("TEST E1ABC", &[0, 4]),
            // a word that has no letter of the rows comes after the ones before it
            ("5 TEST K1ABC", &[0, 0, 4]),
            ("TEST 5 K1ABC", &[0, 4, 4]),
            ("TEST K1ABC 5", &[0, 4, 8]),
        ] {
            let got = word_times(&rows, 1000, &text(s));
            let word = |n: &usize| at(*n);
            let words: Vec<f64> = want.iter().map(word).collect();
            let (mut k, mut all) = (0, Vec::new());
            for c in s.chars() {
                k += usize::from(c == ' ');
                all.push(words[k]);
            }
            assert_eq!(got.len(), all.len(), "{s}");
            let same = |(a, b): (&f64, &f64)| (a - b).abs() < 1e-9;
            assert!(got.iter().zip(&all).all(same), "{s}: {got:?} {all:?}");
        }
        assert!(word_times(&rows, 1000, &[]).is_empty());
        assert!(word_times(&rows, 1000, &[SPACE]).is_empty());
        assert!(word_times(&row(BLANK, 1.0), 0, &text("K1ABC")).is_empty());
    }

    #[test]
    fn a_word_that_two_texts_make_together_is_divided_between_them() {
        let calls = ["K1ABC", "DL2XYZ", "W1AW", "W1A", "WK1ABC"];
        let reader = Arc::new(reader(spaces_silence(), &calls));
        // the text of the second one, when its first character comes so many rows after the last one of the first
        let read = |[a, b]: [&str; 2], p: f32, rows_between: usize| {
            let mut s = Sound::new(Arc::clone(&reader), HeardCalls::default(), 1.0);
            let of = |text: &str| -> Vec<Vec<f32>> {
                let chars = row_of(text);
                let gap = |t: &u8| [row(*t, p), row(BLANK, 1.0).repeat(9)].concat();
                let rows: Vec<f32> = chars.iter().flat_map(gap).collect();
                rows.chunks(VOCAB).map(<[f32]>::to_vec).collect()
            };
            let (mut one, two) = (of(a), of(b));
            one.resize(one.len() - 9 + rows_between, row(BLANK, 1.0));
            let last = one.len() - rows_between + 94;
            let first = s.stretch(&one[..last].concat(), 0, last as u64 - 1, End::Silence, &[]);
            first.read(&row_of(a));
            for (j, r) in one.iter().enumerate().skip(last) {
                s.keep(r, j as u64);
            }
            let from = one.len() as u64;
            let to = from + two.len() as u64 - 1;
            let job = s.stretch(&two.concat(), from, to, End::Silence, &[]);
            assert!(job.clip.is_none());
            job.read(&row_of(b)).map(|t| {
                assert_eq!(t.times.len(), if t.second { t.tokens.len() } else { 0 });
                assert!(t.times.iter().all(|s| *s >= out_time(from) - 1e-9));
                // the space beside a `=` belongs to the words, also after a silence: the final text has it
                assert!(!t.apart || !a.ends_with('=') && !b.starts_with('='));
                (decode(&t.tokens), t.second)
            })
        };
        for (texts, want) in [
            (["5NN TU", "K1ABC TEST"], Some(" K1ABC TEST")),
            (["K1ABC", "DL2XYZ 5NN"], Some(" DL2XYZ 5NN")),
            (["CQ K1ABC", "5NN14"], Some(" 5NN14")),
            // the second one is divided itself, too
            (["K1ABC", "TUDL2XYZ"], Some(" TU DL2XYZ")),
            // `=` ends a word, in it and between the two
            (["CQ TU=K1ABC", "5NN14"], Some(" 5NN14")),
            (["CQ ", "K1ABC5NN=TNX"], Some("K1ABC 5NN = TNX")),
            // there is a space
            (["5NN TU ", "K1ABC TEST"], None),
            (["5NN TU", " K1ABC TEST"], None),
            // no callsign, no word that is sent next to one, or several ways
            (["CQ", "TEST"], None),
            (["R", "K1ABD"], None),
            (["W1A", "WK1ABC"], None),
            // it is divided elsewhere
            (["K1", "ABC5NN"], None),
        ] {
            // the network is sure of the second one, or it is not and nobody reads it again
            for (p, second) in [(0.99, true), (0.9, false)] {
                let want = want.map(|w| (w.to_string(), second));
                assert_eq!(read(texts, p, 100), want, "{texts:?} {p}");
            }
        }
        // only the silence lies between them: it makes no letter more certain
        for p in [0.99, 0.9] {
            assert_eq!(read(["K1ABC", "R"], p, 100), Some((" R".into(), false)));
            assert_eq!(read(["R", "K1ABC"], p, 100), Some((" K1ABC".into(), false)));
        }
        // `=` is no part of a word, in it and between the two; such spaces confirm no letter, however sure the network is
        for (texts, want) in [
            (["CQ", "FUN=TNX"], Some("FUN = TNX")),
            (["R FUN=", "TNX"], Some(" TNX")),
            (["R FUN", "=TNX"], Some(" = TNX")),
            (["R FUN =", "="], Some(" =")),
            (["R FUN = ", "TNX ="], None),
            (["R FUN", " = TNX"], None),
        ] {
            for p in [0.99, 0.9] {
                let want = want.map(|w| (w.to_string(), false));
                assert_eq!(read(texts, p, 100), want, "{texts:?} {p}");
            }
        }
        assert!(read(["R FUN=", "TNX"], 0.99, 186).is_some());
        assert!(read(["R FUN=", "TNX"], 0.99, 188).is_none());
        // after a longer silence a new line begins
        let texts = ["5NN TU", "K1ABC TEST"];
        assert!(read(texts, 0.99, 186).is_some());
        assert!(read(texts, 0.99, 188).is_none());
    }

    /// What is shown of a text when the network is sure of these letters, each with the seconds that it comes after the one before.
    fn shown(reader: &Arc<SecondReader>, letters: &[(char, f64)]) -> String {
        let mut rows = vec![row(BLANK, 1.0); 100];
        for (c, after_s) in letters {
            let n = (after_s / 0.016).round() as usize;
            rows.resize(rows.len() + n - 1, row(BLANK, 1.0));
            rows.push(row(row_of(&c.to_string())[0], 0.99));
        }
        rows.resize(rows.len() + 60, row(BLANK, 1.0));
        cut_by_silences(reader, &[], &rows).0
    }

    /// The letters of a word sent at a speed (WPM), the first one `gap_s` after the letter before it is over; the others with gaps of
    /// `spread` dots.
    fn at_speed(word: &str, wpm: f64, gap_s: f64, spread: f64) -> Vec<(char, f64)> {
        let dot_s = 1.2 / wpm;
        let one = |(i, c): (usize, char)| {
            let gap_s = if i == 0 { gap_s } else { spread * dot_s };
            (c, dots(row_of(&c.to_string())[0]) * dot_s + gap_s)
        };
        word.chars().enumerate().map(one).collect()
    }

    #[test]
    fn a_silence_that_is_long_for_the_station_lies_between_two_words() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "SP9XYZ"]));
        let two = |gap_s: f64| {
            let texts = [
                at_speed("UR5NN", 25.0, 0.5, 3.0),
                at_speed("RTU", 25.0, gap_s, 3.0),
            ];
            shown(&reader, &texts.concat())
        };
        // no transmission is over before 1.5 s of silence; after 3 s a new line begins, and the space is that of the line
        assert_eq!(two(1.0), "UR5NNRTU");
        assert_eq!(two(1.7), "UR5NN RTU");
        assert_eq!(two(2.5), "UR5NN RTU");
        assert_eq!(two(3.5), "UR5NNRTU");
        // nobody knows how the station spaces its letters
        let few = [
            at_speed("UR5", 25.0, 0.5, 3.0),
            at_speed("TU", 25.0, 2.0, 3.0),
        ];
        assert_eq!(shown(&reader, &few.concat()), "UR5TU");
        // a silence of 1.6 s is not twice as long as the usual distance
        let far = [
            at_speed("UR5NN", 25.0, 0.5, 18.0),
            at_speed("TU", 25.0, 1.6, 18.0),
        ];
        assert_eq!(shown(&reader, &far.concat()), "UR5NNTU");
    }

    /// A long sign of a slow station alone takes more than the silence that ends a transmission.
    #[test]
    fn a_slow_station_gets_no_space_before_a_long_sign() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC"]));
        for wpm in [8.0, 10.0, 12.0, 14.0, 17.0, 20.0] {
            for word in ["TEST0", "EES0J1T", "NAMEJOHN", "ITIS10", "QTHOJ0AB"] {
                let letters = at_speed(word, wpm, 0.5, 3.0);
                assert_eq!(shown(&reader, &letters), word, "{wpm}");
            }
        }
    }

    /// How long a silence must be depends on the letter after it and on the station.
    #[test]
    fn a_silence_is_long_beside_the_letter_after_it() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC"]));
        for (wpm, gap_s, word, want) in [
            // the silence and the sign take more than 1.5 s together, and less than twice as long as usual
            (25.0, 1.0, "0", "TEST0"),
            (25.0, 1.6, "0", "TEST 0"),
            (25.0, 1.4, "5", "TEST 5"),
            (12.0, 1.4, "5", "TEST5"),
            (12.0, 1.6, "E", "TEST E"),
        ] {
            let texts = [
                at_speed("TEST", wpm, 0.5, 3.0),
                at_speed(word, wpm, gap_s, 3.0),
            ];
            assert_eq!(shown(&reader, &texts.concat()), want, "{wpm} {gap_s}");
        }
    }

    /// The letters of a learner stand far apart, and nothing of a fast station before says so.
    #[test]
    fn a_learner_after_a_fast_station_keeps_the_words_whole() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "SP9XYZ"]));
        let fast = |text: &str| at_speed(text, 30.0, 0.5, 3.0);
        for (gap_s, first, spreads) in [
            (2.0, "K1ABC 5NN ", [24.0, 28.0, 32.0]),
            // two seconds are not twice as long as the distances of this one
            (2.0, "K1ABC UR", [16.0, 17.0, 18.0]),
            // but the report of the fast one is a word by itself
            (2.0, "K1ABC 5NN ", [16.0, 17.0, 18.0]),
            // a new line
            (4.0, "K1ABC 5NN", [18.0, 24.0, 32.0]),
        ] {
            for spread in spreads {
                let slow = at_speed("DEJ0E1ST", 18.0, gap_s, spread);
                let got = shown(&reader, &[fast(first.trim()), slow].concat());
                assert_eq!(got, format!("{first}DEJ0E1ST"), "{gap_s} {spread}");
            }
        }
    }

    #[test]
    fn a_silence_inside_a_callsign_of_the_list_is_no_space() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "SP9XYZ"]));
        for (first, second, want) in [
            ("CQTESTDE SP9", "XYZ", "CQTESTDE SP9XYZ"),
            ("CQTESTDE SP9", "XYZ 5NN", "CQTESTDE SP9XYZ 5NN"),
            ("CQTESTDE SP9", "XYA", "CQTESTDE SP9 XYA"),
            // `=` ends the callsign
            ("CQTESTDE SP9", "XYZ=TU", "CQTESTDE SP9XYZ = TU"),
            // it is no callsign of the list together with other letters
            ("CQTESTDE R9", "XYZ", "CQTESTDE R9 XYZ"),
        ] {
            let texts = [
                at_speed(first, 25.0, 0.5, 3.0),
                at_speed(second, 25.0, 2.0, 3.0),
            ];
            assert_eq!(shown(&reader, &texts.concat()), want);
        }
    }

    #[test]
    fn the_distances_of_letters_are_those_of_one_line_and_one_station() {
        let t = encode("T").unwrap()[0];
        let word = [row(t, 0.99), row(BLANK, 1.0).repeat(19)]
            .concat()
            .repeat(5);
        let from = |s: &mut Sound, blanks: u64| {
            let start = s.next + blanks;
            for j in s.next..start {
                s.keep(&row(BLANK, 1.0), j);
            }
            start
        };
        let mut s = sound();
        let read = |s: &mut Sound, blanks: u64| {
            let start = from(s, blanks);
            let job = s.stretch(&word, start, start + 99, End::Inside(None), &[]);
            job.pause.is_some_and(|p| p.paces.is_some())
        };
        // nothing is known before the first text
        assert!(!read(&mut s, 200));
        assert_eq!(s.steps.len(), 4);
        // a part that goes on has no silence before it, and its first distance counts, too
        assert!(!read(&mut s, 0));
        assert_eq!(s.steps.len(), 9);
        assert!(s
            .steps
            .iter()
            .all(|x| (x.0 - 0.32).abs() < 1e-9 && x.1 == t));
        // a silence is no such distance
        assert!(read(&mut s, 100));
        assert_eq!(s.steps.len(), STEPS);
        assert!(s.steps.iter().all(|x| (x.0 - 0.32).abs() < 1e-9));
        // nor is one in which the network has written a space
        let (start, last) = (s.next, s.next + 69);
        let mut rows = row(BLANK, 1.0).repeat(70);
        rows[..VOCAB].copy_from_slice(&row(SPACE, 0.99));
        rows[69 * VOCAB..].copy_from_slice(&row(t, 0.99));
        for j in start..start + 60 {
            s.keep(&row(BLANK, 1.0), j);
        }
        s.stretch(&rows, start + 60, last + 60, End::Inside(None), &[]);
        assert_eq!((s.steps.len(), s.fresh), (STEPS, 0));
        // a new line
        assert!(!read(&mut s, 200));
        assert_eq!(s.steps.len(), 4);
        // another tone, or missing samples
        s.cut();
        assert!(!read(&mut s, 100));
        // a channel that is opened again
        assert!(sound().steps.is_empty());
    }

    /// Letters that only a reading has heard fill a silence of the network.
    #[test]
    fn a_silence_in_which_a_reading_has_found_letters_is_none() {
        let t = encode("T").unwrap()[0];
        let word = [row(t, 0.99), row(BLANK, 1.0).repeat(19)]
            .concat()
            .repeat(5);
        // the start of the word before the silence is known
        let first = [row(SPACE, 0.99), row(BLANK, 1.0), word.clone()].concat();
        let job = |told: Option<f64>| {
            let mut s = sound();
            s.stretch(&first, 0, 101, End::Silence, &[]);
            for j in 102..200 {
                s.keep(&row(BLANK, 1.0), j);
            }
            let (tell, listen) = channel();
            if let Some(written_s) = told {
                let tail = Tail {
                    written_s,
                    word: vec![t],
                    full_word: Some(vec![t]),
                    ..Tail::of(&[])
                };
                tell.send(tail).unwrap();
            }
            drop(tell);
            s.told = Some(listen);
            s.stretch(&word, 200, 299, End::Silence, &[])
        };
        let first_s = out_time(200);
        // the reading of the text before is late or missing: its text is that of the network
        assert!(job(None).is_paused(&[t], &[], false));
        assert!(job(Some(first_s - 1.9)).is_paused(&[t], &[first_s], false));
        // the text before went on, or this one began before
        assert!(!job(Some(first_s - 0.4)).is_paused(&[t], &[], false));
        assert!(!job(Some(first_s - 1.9)).is_paused(&[t], &[first_s - 1.5], false));
        // nobody knows where the last word before it began
        let mut late = job(None);
        late.before.full_word = None;
        assert!(!late.is_paused(&[t], &[], false));
        // a space is there already
        assert!(!job(None).is_paused(&[SPACE, t], &[], false));
    }

    /// What is shown of texts of which the network is sure, each a part or a transmission of its own: [`shown`] with the borders where these
    /// texts end. `cut` = the sound is cut before that text.
    fn shown_in_parts(
        reader: &Arc<SecondReader>,
        texts: &[Vec<(char, f64)>],
        cut: Option<usize>,
    ) -> String {
        // the row of each letter
        let mut at = Vec::new();
        let mut now = 99;
        for text in texts {
            at.push(Vec::new());
            for (c, after_s) in text {
                now += (after_s / 0.016).round() as u64;
                at.last_mut()
                    .unwrap()
                    .push((now, row_of(&c.to_string())[0]));
            }
        }
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        s.in_parts(true);
        let keep = |s: &mut Sound, to: u64| (s.next..to).for_each(|j| s.keep(&row(BLANK, 1.0), j));
        keep(&mut s, 60);
        let mut out = String::new();
        for (i, letters) in at.iter().enumerate() {
            if cut == Some(i) {
                s.cut();
            }
            let (first, last) = (letters[0].0, letters[letters.len() - 1].0);
            let (to, end) = match at.get(i + 1).map(|l| l[0]) {
                Some(next) if next.0 - last <= END_BLANK_FRAMES => {
                    ((last + next.0) / 2, End::Inside(Some(next)))
                }
                _ => (last + END_BLANK_FRAMES, End::Silence),
            };
            // after a silence the rows of a stretch begin with a letter
            if first - s.next > END_BLANK_FRAMES {
                keep(&mut s, first);
            }
            let start = s.next;
            let mut rows = vec![row(BLANK, 1.0); (to + 1 - start) as usize];
            for (j, token) in letters {
                rows[(j - start) as usize] = row(*token, 0.99);
            }
            let network: Vec<u8> = letters.iter().map(|l| l.1).collect();
            let job = s.stretch(&rows.concat(), start, to, end, &[]);
            out += &decode(&job.read(&network).map_or(network, |t| t.tokens));
        }
        out
    }

    /// A border of parts inside a callsign, before the silence or after it, hides no piece of it from the rule.
    #[test]
    fn a_silence_inside_a_callsign_that_lies_in_several_parts_is_no_space() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "SP9XYZ"]));
        let read = |texts: &[(&str, f64)], cut: Option<usize>| {
            let spaced = |(t, gap_s): &(&str, f64)| at_speed(t, 20.0, *gap_s, 3.0);
            shown_in_parts(&reader, &texts.iter().map(spaced).collect::<Vec<_>>(), cut)
        };
        let first = ("CQ CQ DE", 0.5);
        for (texts, want) in [
            // the border lies before the silence: only a piece of the word stands in the last part
            (
                vec![(" SP9", 0.2), ("XY", 0.2), ("Z 5NN", 2.0)],
                " SP9XYZ 5NN",
            ),
            (
                vec![(" SP", 0.2), ("9X", 0.2), ("Y", 0.2), ("Z 5NN", 2.0)],
                " SP9XYZ 5NN",
            ),
            // after it: the callsign goes on in the next part
            (vec![(" SP9", 0.2), ("X", 2.0), ("YZ", 0.2)], " SP9XYZ"),
            // on both sides
            (
                vec![(" SP", 0.2), ("9", 0.2), ("XY", 2.0), ("Z", 0.2)],
                " SP9XYZ",
            ),
            // no callsign of the list: a word that ends is one, and one that goes on may not become one
            (vec![(" SP9", 0.2), ("X 5NN", 2.0)], " SP9 X 5NN"),
            (vec![(" SP9", 0.2), ("K", 2.0), ("YZ", 0.2)], " SP9 KYZ"),
            (
                vec![(" SP9", 0.2), ("XY", 0.2), ("K 5NN", 2.0)],
                " SP9XY K 5NN",
            ),
        ] {
            let all = [vec![first], texts].concat();
            assert_eq!(read(&all, None), format!("CQ CQ DE{want}"));
        }
        // nobody knows where a word began that was cut
        let texts = [first, (" SP", 0.2), ("NAMEJO", 0.2), ("KA", 2.0)];
        assert_eq!(read(&texts, None), "CQ CQ DE SPNAMEJO KA");
        assert_eq!(read(&texts, Some(2)), "CQ CQ DE SPNAMEJOKA");
    }

    /// T67.31b and T67.23: `=` may be the last two letters of a callsign of the list, also of one that began some parts before.
    #[test]
    fn a_break_that_may_end_a_callsign_in_several_parts_is_not_divided() {
        let reader = Arc::new(reader(spaces_silence(), &["W1ABT", "SP9XYZ"]));
        for (texts, want) in [
            (vec![" W1A", "="], " W1A="),
            (vec![" W1", "A="], " W1A="),
            (vec![" W", "1", "A="], " W1A="),
            (vec![" W", "1A", "="], " W1A="),
            (vec![" W1", "A= TNX"], " W1A= TNX"),
            // another word, and one that ends with the part
            (vec![" K1", "A="], " K1A ="),
            (vec![" W1 ", "A="], " W1 A ="),
            (vec![" SP9", "XYZ=TNX"], " SP9XYZ = TNX"),
        ] {
            let spaced = |t: &&str| at_speed(t, 20.0, 0.2, 3.0);
            let first = at_speed("CQ CQ DE", 20.0, 0.5, 3.0);
            let all: Vec<_> = (std::iter::once(first))
                .chain(texts.iter().map(spaced))
                .collect();
            let shown = shown_in_parts(&reader, &all, None);
            assert_eq!(shown, format!("CQ CQ DE{want}"), "{texts:?}");
        }
    }

    /// Words that are sent next to a callsign may be written together with it.
    #[test]
    fn a_silence_inside_a_callsign_with_other_words_beside_it_is_no_space() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "SP9XYZ"]));
        for (texts, want) in [
            (vec!["QRZ SP9", "XYZ5NN14"], "QRZ SP9XYZ 5NN14"),
            (vec!["QRZ TESTSP9", "XYZ"], "QRZ TEST SP9XYZ"),
            (vec!["QRZ TESTSP9", "XYZ5NN14"], "QRZ TESTSP9XYZ5NN14"),
            (vec!["QRZ TESTSP9", "KYZ"], "QRZ TESTSP9 KYZ"),
            (vec!["DE SP9", "XYZ/P K"], "DE SP9XYZ/P K"),
            (vec!["DE SP9", "XYZ?"], "DE SP9XYZ?"),
            (vec!["DE SP9", "XYZ=TNX"], "DE SP9XYZ = TNX"),
            (vec!["TNX=SP9", "XYZ K"], "TNX = SP9XYZ K"),
            (vec!["DE SP9", "KYZ/P K"], "DE SP9 KYZ/P K"),
        ] {
            let gap_s = |i: usize| if i == 0 { 0.5 } else { 2.0 };
            let one = |(i, t): (usize, &&str)| at_speed(t, 25.0, gap_s(i), 3.0);
            let texts: Vec<_> = texts.iter().enumerate().map(one).collect();
            let shown = shown_in_parts(&reader, &texts, None);
            // where it is divided is the matter of other rules; a `=` always is a word of its own
            let together = |t: &str| {
                assert_eq!(t.contains('='), t.contains(" = "), "{t}");
                t.replace("TEST SP9", "TESTSP9")
                    .replace("XYZ 5NN", "XYZ5NN")
            };
            assert_eq!(together(&shown), together(want));
        }
    }

    /// Between two short texts nobody knows how the station spaces its letters, but a callsign of the list and a report are words by themselves.
    #[test]
    fn a_silence_beside_a_known_word_lies_between_two_words() {
        let reader = Arc::new(reader(
            spaces_silence(),
            &["K1ABC", "SP9XYZ", "K5ABH", "K5AB"],
        ));
        let read = |texts: [&str; 2], wpm: f64, gap_s: f64, spread: f64| {
            let gap = [0.5, gap_s];
            let one = |i: usize| at_speed(texts[i], wpm, gap[i], spread);
            [
                shown(&reader, &[one(0), one(1)].concat()),
                shown_in_parts(&reader, &[one(0), one(1)], None),
            ]
        };
        for (first, second) in [
            ("TU", "5NN15"),
            ("R", "SP9XYZ"),
            ("5NN", "TU"),
            ("5NN14", "TU"),
            ("SP9XYZ", "R"),
            ("E", "599"),
            // the number after a report, with a true gap before it
            ("5NN", "54"),
            ("599", "5"),
        ] {
            let want = format!("{first} {second}");
            for gap_s in [1.7, 2.4] {
                let got = read([first, second], 25.0, gap_s, 3.0);
                assert_eq!(got, [want.clone(), want.clone()], "{gap_s}");
            }
        }
        // no known word, a callsign that is not on the list, and one that is
        for texts in [["TU", "UR"], ["K5", "ABH"], ["K5AB", "H"]] {
            assert_eq!(read(texts, 25.0, 2.0, 3.0)[0], texts.concat());
        }
    }

    /// Long signs of a slow hand stand after a silence inside a word, also behind letters that are a known word by themselves.
    #[test]
    fn a_learner_keeps_a_report_with_its_number_and_a_callsign_that_is_not_on_the_list() {
        let reader = Arc::new(reader(spaces_silence(), &["K5AB", "K1ABC", "E5AB"]));
        for wpm in [8.0, 10.0, 12.0, 14.0, 16.0, 18.0] {
            for spread in [3.0, 6.0, 8.0, 10.0, 12.0, 14.0, 17.0] {
                for word in [
                    "5NN14", "5NN0", "ENN109", "K5ABY", "K5ABQ", "K5ABJ", "HE5ABY", "5NNT0",
                ] {
                    let letters = at_speed(word, wpm, 0.5, spread);
                    assert_eq!(shown(&reader, &letters), word, "{wpm} {spread}");
                }
            }
        }
    }

    /// When the letters of a text that begins 1.6 s after the start of the channel were written (s).
    fn ends_of(text: &[(char, f64)]) -> Vec<f64> {
        let mut s = 100.0 * 0.016;
        let end = |c: &(char, f64)| {
            s += c.1;
            s
        };
        text.iter().map(end).collect()
    }

    /// A job after a silence: the network wrote `first`, and `told` is the end of the text that its reading made of it; then it wrote `second`.
    fn after_silence(
        reader: &Arc<SecondReader>,
        [first, second]: [&[(char, f64)]; 2],
        told: impl Fn(Tail) -> Tail,
    ) -> Job {
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        let mut all = vec![row(BLANK, 1.0); 100];
        let mut ends = Vec::new();
        for text in [first, second] {
            for (c, after_s) in text {
                let n = (after_s / 0.016).round() as usize;
                all.resize(all.len() + n - 1, row(BLANK, 1.0));
                all.push(row(row_of(&c.to_string())[0], 0.99));
            }
            ends.push(all.len() as u64 - 1);
        }
        // the first text begins a line
        s.stretch(
            &all[..=ends[0] as usize].concat(),
            0,
            ends[0],
            End::Silence,
            &[],
        );
        let from = ends[0]
            + 1
            + all[ends[0] as usize + 1..]
                .iter()
                .take_while(|r| token(r) == BLANK)
                .count() as u64;
        for j in ends[0] + 1..from {
            s.keep(&row(BLANK, 1.0), j);
        }
        let network: Vec<u8> = first.iter().map(|c| row_of(&c.0.to_string())[0]).collect();
        let (tell, listen) = channel();
        let tail = Tail {
            written_s: out_time(ends[0]),
            word: network.clone(),
            full_word: Some(network),
            times: ends_of(first),
            ..Tail::of(&[])
        };
        tell.send(told(tail)).unwrap();
        s.told = Some(listen);
        s.stretch(
            &all[from as usize..=ends[1] as usize].concat(),
            from,
            ends[1],
            End::Silence,
            &[],
        )
    }

    /// The end of a text that a reading made: the last word `word`, its letters written `step_s` after each other, the last one `late_s` after
    /// that of the network.
    fn read_as(t: Tail, word: &str, step_s: f64, late_s: f64) -> Tail {
        let n = word.len();
        let last_s = t.written_s + late_s;
        Tail {
            written_s: last_s,
            word: row_of(word),
            full_word: Some(row_of(word)),
            times: (0..n)
                .map(|k| last_s - (n - 1 - k) as f64 * step_s)
                .collect(),
            ..t
        }
    }

    /// The first letter of the network after the silence may be a wrong and longer one.
    #[test]
    fn a_wrong_first_letter_of_the_network_hides_no_silence_beside_a_known_word() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC"]));
        let texts = [
            at_speed("UR K1ABC", 18.0, 0.5, 3.0),
            at_speed("0NN", 18.0, 1.0, 3.0),
        ];
        let is = |word: &str, now: &str| {
            let job = after_silence(&reader, [&texts[0], &texts[1]], |t| {
                read_as(t, word, 0.7, 0.0)
            });
            let first_s = job.pause.as_ref().unwrap().first.1;
            let times = [first_s, first_s + 0.6, first_s + 1.1];
            job.is_paused(&row_of(now), &times, true)
        };
        assert!(is("K1ABC", "5NN"));
        assert!(is("K1ABE", "5NN"));
        // it is only the word that tells it
        assert!(!is("K1ABE", "5NE"));
    }

    /// A reading has a known word whole of which the network has only a part, and has letters in the silence of the network: the times of the
    /// reading tell how long the silence is and how the letters stand in that word.
    #[test]
    fn the_times_of_a_reading_tell_a_silence_beside_a_known_word() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC", "K1ABD", "W5A"]));
        // the network has written one letter of each
        let texts = [at_speed("E", 25.0, 0.5, 3.0), at_speed("T", 25.0, 2.2, 3.0)];
        let is = |[before, after]: [&str; 2], step_s: f64, [late_s, early_s]: [f64; 2]| {
            let job = after_silence(&reader, [&texts[0], &texts[1]], |t| {
                read_as(t, before, step_s, late_s)
            });
            let first_s = job.pause.as_ref().unwrap().first.1 - early_s;
            let times: Vec<f64> = (0..after.len())
                .map(|k| first_s + k as f64 * step_s)
                .collect();
            job.is_paused(&row_of(after), &times, true)
        };
        // 0.9 s are left of 2.3 s
        for texts in [
            ["K1ABC", "TU"],
            ["UR", "K1ABD"],
            ["K1ABC", "5NN"],
            ["5NN", "54"],
        ] {
            assert!(is(texts, 0.3, [1.0, 0.4]), "{texts:?}");
            // the same as in the word
            assert!(!is(texts, 0.7, [1.0, 0.4]), "{texts:?}");
            assert!(!is(texts, 0.3, [1.6, 0.4]), "{texts:?}");
        }
        assert!(!is(["UR", "TU"], 0.3, [1.0, 0.4]));
        // a callsign that got its start back, which stands before the silence already
        assert!(is(["R", "K1ABD"], 0.3, [1.0, 0.4]) && !is(["K", "K1ABD"], 0.3, [1.0, 0.4]));
        // two unknown letters end an unknown callsign
        assert!(!is(["W5A", "ES"], 0.3, [1.0, 0.4]) && is(["W5A", "TU"], 0.3, [1.0, 0.4]));
    }

    /// The silences between the stations before are no distances of letters, and tell nothing about the word beside the next one.
    #[test]
    fn long_distances_before_a_known_word_hide_no_silence_beside_it() {
        let reader = Arc::new(reader(spaces_silence(), &["K1ABC"]));
        let mut one = at_speed("EE", 25.0, 0.5, 3.0);
        for word in ["TU", "K1ABC"] {
            // 1.4 s are no silence that ends a transmission
            one.push((' ', 0.3));
            one.extend(at_speed(word, 25.0, 1.1, 3.0));
        }
        let two = at_speed("R", 25.0, 1.8, 3.0);
        let got = shown(&reader, &[one, two].concat());
        assert_eq!(got, "EE TU K1ABC R");
    }

    #[test]
    fn a_word_is_over_when_the_silence_beside_it_is_longer_than_its_distances() {
        let is = |word: &str, times: &[f64], pause_s: f64, next: Option<&str>| {
            is_word_over((&row_of(word), times), pause_s, next.map(|n| row_of(n)[0]))
        };
        assert!(is("5NN", &[1.0, 1.4, 2.0], 0.91, None));
        assert!(!is("5NN", &[1.0, 1.4, 2.0], 0.89, None));
        // a silence lies in the word
        assert!(!is("K1ABC", &[1.0, 1.4, 3.4, 3.8, 4.2], 2.0, None));
        // nobody knows the times, all of them or one
        assert!(!is("5NN", &[], 2.0, None) && !is("5NN", &[1.0, 1.4], 2.0, None));
        assert!(!is("5NN", &[1.0, 1.0, 1.0], 2.0, None));
        // before a number only the gap counts: at 12 WPM a one alone takes 1.7 s
        let dot_s = 0.1;
        let n = dot_s * sign_dots(row_of("N")[0]);
        let one = dot_s * sign_dots(row_of("1")[0]);
        let times = [1.0, 1.0 + n, 1.0 + 2.0 * n];
        assert!(is("5NN", &times, one, None) && !is("5NN", &times, one, Some("1")));
        // the gaps of the report take 0.3 s
        assert!(!is("5NN", &times, one + 0.8, Some("1")));
        assert!(is("5NN", &times, one + 1.0, Some("1")));
    }

    /// Letters of the text that the network has not written have the time of the one before.
    #[test]
    fn letters_have_the_times_of_the_network() {
        let reader = Arc::new(reader(spaces_silence(), &[]));
        let texts = [
            at_speed("E", 25.0, 0.5, 3.0),
            at_speed("K1BC", 25.0, 2.0, 3.0),
        ];
        let job = after_silence(&reader, [&texts[0], &texts[1]], |t| t);
        let own: Vec<f64> = job.letters.iter().map(|c| c.1).collect();
        assert_eq!(own.len(), 4);
        let times = |text: &str| job.letter_times(&encode(text).unwrap());
        assert_eq!(times("K1BC"), own);
        assert_eq!(times("K1BD"), own);
        assert_eq!(times("K1 BC"), [own[0], own[1], own[1], own[2], own[3]]);
        assert_eq!(times("K1ABC"), [own[0], own[1], own[1], own[2], own[3]]);
        assert_eq!(
            times("E1ABCE"),
            [own[0], own[1], own[1], own[2], own[3], own[3]]
        );
        assert!(times("").is_empty());
    }

    /// A report and its number stay together when the station lets all letters stand far apart.
    #[test]
    fn the_number_of_a_report_comes_late_for_the_station() {
        let pause = |step_s: f64| Pause {
            first: (0, 0.0),
            paces: Some([Some(Spacing { step_s, dot_s: 0.1 }); 3]),
        };
        let [one, five] = ["1", "5"].map(|d| row_of(d)[0]);
        assert!(!pause(0.8).is_late_for(one, 3.9) && pause(0.8).is_late_for(one, 4.1));
        assert!(!pause(0.8).is_late_for(five, 2.3) && pause(0.8).is_late_for(five, 2.5));
        assert!(!pause(1.5).is_late_for(five, 2.9) && pause(1.5).is_late_for(five, 3.1));
        let unknown = Pause {
            first: (0, 0.0),
            paces: None,
        };
        assert!(unknown.is_late_for(one, 1.6));
    }

    /// A transmission that goes on while the dial is turned tells nothing about the station that is heard then.
    #[test]
    fn the_letters_around_a_cut_are_not_those_of_the_next_station() {
        let t = encode("T").unwrap()[0];
        let word = [row(t, 0.99), row(BLANK, 1.0).repeat(19)]
            .concat()
            .repeat(5);
        let mut s = sound();
        s.cut();
        s.stretch(&word, 0, 99, End::Silence, &[]);
        assert!(s.steps.is_empty());
        s.stretch(&word, 100, 199, End::Silence, &[]);
        assert_eq!(s.steps.len(), 5);
    }

    #[test]
    fn a_reading_tells_when_the_network_would_have_written_its_characters() {
        let text = "K1ABC DL2XYZ";
        let rows = written(text);
        let reader = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let mut s = Sound::new(Arc::new(reader), HeardCalls::default(), 1.0);
        // the channel has been listening for 5 s before it
        let (late, silence) = (320, vec![0.0; 320 * 128]);
        s.push(&silence, 600.0, None);
        for j in 0..late {
            s.keep(&row(BLANK, 1.0), j);
        }
        s.push(&[audio(text, 0.05), audio("", 0.05)].concat(), 600.0, None);
        let last = late + rows.len() as u64 - 1;
        let job = s.stretch(&rows.concat(), late, last, End::Stream, &[]);
        let read = job.read(&[]).unwrap();
        assert_eq!(decode(&read.tokens), text);
        assert_eq!(read.times.len(), read.tokens.len());
        let network = super::written(&rows.concat(), late, 1.0);
        for (i, c) in network.iter().enumerate().filter(|c| c.1.token != SPACE) {
            assert_eq!(c.token, read.tokens[i]);
            let off = read.times[i] - c.time_s;
            assert!(off.abs() < 0.1, "{i}: {off}");
        }
        assert!(read.times.is_sorted());
    }

    #[test]
    fn readings_take_turns_and_one_that_waits_too_long_is_left_out() {
        let turns = Turns::new(2, Duration::from_millis(1));
        let (a, b) = (turns.take(Duration::ZERO), turns.take(Duration::ZERO));
        assert!(a.is_some() && b.is_some() && turns.take(Duration::ZERO).is_none());
        drop(a);
        assert!(turns.take(Duration::ZERO).is_some());
        // the turn that was not kept is free again
        assert!(turns.take(Duration::ZERO).is_some());
        drop(b);
        // one that waits gets the turn as soon as it is free
        let turns = Turns::new(1, Duration::from_secs(60));
        let first = turns.take(Duration::ZERO);
        std::thread::scope(|s| {
            let second = s.spawn(|| turns.take(Duration::ZERO).is_some());
            std::thread::sleep(Duration::from_millis(20));
            drop(first);
            assert!(second.join().unwrap());
        });
        // of one of many channels it waits longer
        let turns = Turns::new(1, Duration::ZERO);
        let first = turns.take(Duration::ZERO);
        std::thread::scope(|s| {
            let second = s.spawn(|| turns.take(MANY_WAIT).is_some());
            std::thread::sleep(Duration::from_millis(20));
            drop(first);
            assert!(second.join().unwrap());
        });
        // no reading at all
        let e = encode("E").unwrap()[0];
        let r = reader(SecondConfig::default(), &[]).in_turns(0, Duration::ZERO);
        let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
        s.push(&[0.1; 20_000], 600.0, None);
        let rows = [row(e, 0.6), row(BLANK, 1.0).repeat(94)].concat();
        let job = s.stretch(&rows, 0, 94, End::Stream, &[]);
        assert!(job.read(&[e]).is_none());
    }

    #[test]
    fn a_reading_may_be_made_elsewhere_and_come_later() {
        let text = "CQ DE K1ABC K";
        let audio = audio(text, 0.05);
        let had = row_of("CQ DE K1");
        // a job of a channel whose readings are ordered at `desk`
        let job = |desk: Option<&Arc<Desk>>| {
            let r = reader(SecondConfig::default(), &["K1ABC"]);
            let r = match desk {
                Some(desk) => r.with_desk(Arc::clone(desk)),
                None => r,
            };
            let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
            s.push(&audio, 600.0, None);
            let rows = written("CQ DE K1").concat();
            let last = (rows.len() / VOCAB) as u64 - 1;
            s.stretch(&rows, 0, last, End::Stream, &[])
        };
        let result = |found: Option<Text>| found.map(|t| (t.tokens, t.times, t.second));
        let here = result(job(None).read(&had));
        assert!(here.is_some());
        let desk = Arc::new(Desk::default());
        let there = reader(SecondConfig::default(), &["K1ABC"]);
        // a closed desk: the reading is made at once
        let Step::Done(at_once) = job(Some(&desk)).begin(had.clone()) else {
            panic!("it waits");
        };
        assert_eq!(result(at_once), here);
        desk.set_open(true);
        let begin = || match job(Some(&desk)).begin(had.clone()) {
            Step::Waits(wait) => wait,
            Step::Done(_) => panic!("it does not wait"),
        };
        // the answer comes later
        let mut wait = begin();
        assert!(wait(Call::Look).is_none() && wait(Call::Look).is_none());
        desk.answer(there.answer(&desk.take().unwrap()));
        assert_eq!(result(wait(Call::Look).unwrap()), here);
        // it is needed before the answer is there
        assert_eq!(result(begin()(Call::Now).unwrap()), here);
        // there is no time for it: the text of the network stays
        assert!(begin()(Call::Without).unwrap().is_none());
        // nobody answers any more
        let mut wait = begin();
        assert!(wait(Call::Look).is_none());
        desk.set_open(false);
        assert_eq!(result(wait(Call::Look).unwrap()), here);
        // ... and there is no time to make it here either
        desk.set_open(true);
        let mut wait = begin();
        desk.set_open(false);
        assert!(wait(Call::Without).unwrap().is_none());
        // a refusal is no answer, and one that is there is taken in any case
        desk.set_open(true);
        let mut wait = begin();
        let order = desk.take().unwrap();
        assert!(!desk.answer(there.answer(&order[..20])));
        assert!(wait(Call::Without).unwrap().is_none());
        let mut wait = begin();
        desk.answer(there.answer(&desk.take().unwrap()));
        assert_eq!(result(wait(Call::Without).unwrap()), here);
    }

    /// The first reading tells that the conversation is in another language: the sound is read once more, unless there is no time for it.
    #[test]
    fn the_reading_in_another_language_has_the_time_of_the_first_one() {
        let table = |text: &str| {
            let mut counts = cw_lang::NgramModel::new();
            for _ in 0..50 {
                counts.train(&encode(text).unwrap());
            }
            Arc::new(cw_lang::CharTable::witten_bell(&counts, 0.05).unwrap())
        };
        let learnt = || {
            let r = reader(SecondConfig::default(), &["K1ABC"]);
            let r = r.with_talk(table("THE WEATHER IS NICE"), Arc::default());
            assert!(r.learn_foreign(table("DZIEN DOBRY")).unwrap());
            r
        };
        let audio = audio("DZIEN DOBRY", 0.05);
        let had = row_of("DZIEN DOBR");
        let there = learnt();
        // a job whose readings are ordered at the desk, and its channel
        let begin = |many: bool| {
            let desk = Arc::new(Desk::default());
            desk.set_open(true);
            let r = learnt().with_desk(Arc::clone(&desk));
            let r = r.in_turns(1, Duration::from_secs(1));
            let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
            s.in_parts(true);
            s.one_of_many(many);
            s.in_time(Some(30.0));
            s.push(&audio, 600.0, None);
            let rows = written("DZIEN DOBR").concat();
            let last = (rows.len() / VOCAB) as u64 - 1;
            let Step::Waits(wait) = s
                .stretch(&rows, 0, last, End::Stream, &[])
                .begin(had.clone())
            else {
                panic!("it does not wait");
            };
            (desk, s, wait)
        };
        let answer = |desk: &Desk| assert!(desk.answer(there.answer(&desk.take().unwrap())));
        let tokens = |found: Option<Text>| found.map(|t| t.tokens);
        // the second reading is made elsewhere, too
        let (desk, s, mut wait) = begin(false);
        answer(&desk);
        assert!(wait(Call::Look).is_none() && wait(Call::Look).is_none());
        answer(&desk);
        let whole = tokens(wait(Call::Look).unwrap());
        assert_eq!(whole.as_deref(), Some(&encode("DZIEN DOBRY").unwrap()[..]));
        assert_eq!((s.foreign_readings(), desk.left_out()), (1, 0));
        // it is needed now: it is made here, and nothing is ordered
        for ordered in [false, true] {
            let (desk, s, mut wait) = begin(false);
            if ordered {
                answer(&desk);
                assert!(wait(Call::Look).is_none());
            }
            assert_eq!(tokens(wait(Call::Now).expect("a text")), whole);
            assert!(s.foreign_readings() > 0);
        }
        // there is no time for it: the first one stays
        for early in [false, true] {
            let (desk, mut s, mut wait) = begin(false);
            answer(&desk);
            if early {
                assert!(wait(Call::Without).unwrap().is_some());
                assert!(desk.take().is_none());
                continue;
            }
            assert!(wait(Call::Look).is_none());
            s.push(&vec![0.0; 31 * 8000], 600.0, None);
            assert!(wait(Call::Look).unwrap().is_some());
            assert_eq!(desk.left_out(), 1);
        }
        // one of many channels has no language
        let (desk, s, mut wait) = begin(true);
        answer(&desk);
        assert!(wait(Call::Look).is_some() && desk.take().is_none());
        assert_eq!(s.foreign_readings(), 0);
    }

    #[test]
    fn a_reading_on_the_air_is_left_out_when_its_time_is_over() {
        let text = "CQ DE K1ABC K";
        let audio = audio(text, 0.05);
        let had = row_of("CQ DE K1");
        let job = |turns: bool, limit_s: f64| {
            let r = reader(SecondConfig::default(), &["K1ABC"]);
            let r = match turns {
                true => r.in_turns(1, Duration::from_secs(1)),
                false => r,
            };
            let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
            s.in_time(Some(limit_s));
            assert_eq!(s.is_in_time(), turns);
            s.push(&audio, 600.0, None);
            let rows = written("CQ DE K1").concat();
            let last = (rows.len() / VOCAB) as u64 - 1;
            s.stretch(&rows, 0, last, End::Stream, &[])
        };
        assert!(job(true, 100.0).read(&had).is_some());
        assert!(job(true, 0.1).read(&had).is_none());
        // a file or a measurement waits for every reading
        assert!(job(false, 0.1).read(&had).is_some());
        // it began in time and took too long: its text is not shown any more
        let slow = job(true, audio.len() as f64 / 8000.0 - out_time(0) + 0.05);
        let late = slow.in_time(|| {
            std::thread::sleep(Duration::from_millis(80));
            Some(Reading::default())
        });
        assert!(late.is_none());
    }

    #[test]
    fn behind_a_filter_that_leaves_no_noise_beside_the_station_the_text_of_the_network_stays() {
        use crate::second::receiver::tests::{filtered, levelled};
        let had = row_of("CQ DE K1");
        let read = |lo: f64, hi: f64| {
            let mut s = sound();
            let audio = levelled(&filtered(&audio("CQ DE K1ABC K", 0.05), lo, hi));
            s.push(&audio, 600.0, None);
            let rows = written("CQ DE K1").concat();
            let last = (rows.len() / VOCAB) as u64 - 1;
            let found = s.stretch(&rows, 0, last, End::Stream, &[]).read(&had);
            found.map(|t| decode(&t.tokens))
        };
        assert!(read(475.0, 725.0).is_some_and(|t| t.starts_with("CQ DE K1")));
        assert!(read(550.0, 650.0).is_none());
    }

    #[test]
    fn behind_a_filter_that_leaves_no_noise_beside_the_station_no_word_is_divided() {
        use crate::second::receiver::tests::filtered;
        // nobody has time to read a text again
        let r = reader(SecondConfig::default(), &["K1ABC"]).in_turns(0, Duration::ZERO);
        let r = Arc::new(r);
        let sound = &audio("TEST K1ABC 5NN K1ABC 5NN TEST", 0.05)[..400 * 128];
        let sounds = [(475.0, 725.0), (550.0, 650.0)].map(|(lo, hi)| filtered(sound, lo, hi));
        // the second one of two texts whose signs the network writes with the chance `p`
        let read = |sound: &[f32], [a, b]: [&str; 2], p: f32, is_whole: bool| {
            let mut s = Sound::new(Arc::clone(&r), HeardCalls::default(), 1.0);
            s.push(sound, 600.0, Some(0));
            if !is_whole {
                s.cut();
            }
            let mut from = 0;
            let jobs = [a, b].map(|text| {
                let sign = |t: u8| [row(t, p), row(BLANK, 1.0).repeat(9)].concat();
                let rows: Vec<f32> = row_of(text).into_iter().flat_map(sign).collect();
                let rows = [rows, row(BLANK, 1.0).repeat(94)].concat();
                let last = from + (rows.len() / VOCAB) as u64 - 1;
                let job = s.stretch(&rows, from, last, End::Silence, &[]);
                from = last + 1;
                (job, row_of(text))
            });
            assert!(from <= 400);
            let [_, found] = jobs.map(|(job, text)| {
                assert_eq!(job.clip.is_some(), is_whole && !job.sure);
                job.read(&text)
            });
            found.map(|t| decode(&t.tokens))
        };
        for (texts, want) in [
            (["TEST ", "K1ABC5NN"], "K1ABC 5NN"),
            (["K1ABC", "5NN14"], " 5NN14"),
            (["TEST ", "TU=TEST"], "TU = TEST"),
        ] {
            // the network is sure of it, it is not, or a part of the sound is missing, too
            for (p, is_whole) in [(0.99, true), (0.9, true), (0.9, false)] {
                let [wide, narrow] = sounds.each_ref().map(|x| read(x, texts, p, is_whole));
                assert_eq!(wide.as_deref(), Some(want), "{p} {is_whole}");
                assert_eq!(narrow, None, "{texts:?} {p} {is_whole}");
            }
        }
    }

    #[test]
    fn the_sound_of_the_letters_tells_whether_there_is_a_filter() {
        use crate::second::receiver::tests::filtered;
        // an ordinary passband ends close to a station at 550 Hz, not to one at 600 Hz
        let sound = filtered(&cw_testkit::noise(0.1, 40_000, 14), 300.0, 2700.0);
        // the channel listens at the first tone while the letters come, and at the second one after them
        let behind = |tones: [f64; 2]| {
            let mut s = self::sound();
            let (letters, rest) = sound.split_at(100 * 128);
            s.push(letters, tones[0], Some(0));
            s.push(rest, tones[1], Some(0));
            let mut rows = vec![row(BLANK, 1.0); 161];
            for (i, t) in row_of("TEST").into_iter().enumerate() {
                rows[10 + 20 * i] = row(t, 0.9);
            }
            s.stretch(&rows.concat(), 0, 160, End::Silence, &[]).behind
        };
        let tones = [[550.0, 550.0], [550.0, 600.0], [600.0, 600.0]];
        assert_eq!(tones.map(behind), [true, true, false]);
    }

    /// A stretch of 2.7 s behind a filter from `lo` to `hi` Hz, or without one, ended by a silence: with the chance `p` the network has
    /// written the signs of `text` in it, half a second apart.
    fn by_hand_behind(filter: Option<(f64, f64)>, text: &str, p: f32) -> Job {
        use crate::second::receiver::tests::filtered;
        let cfg = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let noise = cw_testkit::noise(0.1, 40_000, 14);
        let sound = filter.map_or(noise.clone(), |(lo, hi)| filtered(&noise, lo, hi));
        let mut s = Sound::new(Arc::new(reader(cfg, &[])), HeardCalls::default(), 1.0);
        s.push(&sound, 600.0, Some(0));
        let mut rows = vec![row(BLANK, 1.0); 161];
        for (i, t) in row_of(text).into_iter().enumerate() {
            rows[10 + 30 * i] = row(t, p);
        }
        s.stretch(&rows.concat(), 0, 160, End::Silence, &[])
    }

    /// The job of a stretch of a conversation that ends inside a word, after a text that ends with a space, with `carried` waiting for it.
    fn job_inside_a_word(carried: Option<Carried>) -> Job {
        job_inside(SecondConfig::talk(), "DESP", carried)
    }

    /// The same with these settings and these letters of the network (at most six).
    fn job_inside(cfg: SecondConfig, letters: &str, carried: Option<Carried>) -> Job {
        use crate::second::WordTree;
        let table = Arc::new(cw_lang::CharTable::every_letter());
        let words = Arc::new(WordTree::new(["THE"], &table, 0.5));
        let r = reader(cfg, &[]).with_talk(table, words);
        let mut s = Sound::new(Arc::new(r), HeardCalls::default(), 1.0);
        s.in_parts(true);
        let mut rows = vec![row(BLANK, 1.0); 161];
        for (i, t) in row_of(letters).into_iter().enumerate() {
            rows[10 + 26 * i] = row(t, 0.9);
        }
        let end = End::Inside(Some((170, row_of("9")[0])));
        let mut job = s.stretch(&rows.concat(), 0, 160, end, &[]);
        job.known = OnceCell::from(Tail {
            space: true,
            dot_s: 0.06,
            carried,
            ..Tail::of(&[])
        });
        job
    }

    #[test]
    fn a_word_with_a_space_of_the_network_inside_waits_only_past_a_part() {
        for (part, waits) in [(true, true), (false, false)] {
            // the network has written "S P", the reading hears one word
            let mut job = job_inside(SecondConfig::talk(), "DE S P", None);
            job.part = part;
            let mut found = Text {
                tokens: row_of("DE SP"),
                times: vec![0.4, 0.9, 1.2, 1.9, 2.8],
                ..Text::default()
            };
            let mut tail = job.tail(&found.tokens);
            tail.dot_s = 0.06;
            job.leave_last_word(Some(&mut found), &mut tail, None, &row_of("DE S P"));
            assert_eq!(tail.carried.is_some(), waits, "{part}");
        }
    }

    #[test]
    fn a_word_that_has_waited_shortens_the_time_of_the_reading_and_no_word_waits_on_a_slow_machine()
    {
        let slow = |job: &mut Job, took_s: f64| {
            let pace = Arc::new(Pace::new(false));
            pace.sound(10.0);
            pace.took(10.0 - took_s, false);
            job.time = Some((pace, 100.0));
        };
        for (took_s, waits) in [(0.5, true), (2.0, false)] {
            let mut job = job_inside_a_word(None);
            slow(&mut job, took_s);
            let mut found = Text {
                tokens: row_of("DE SP"),
                times: vec![0.6, 0.9, 1.0, 1.6, 2.2],
                ..Text::default()
            };
            let mut tail = job.tail(&found.tokens);
            tail.dot_s = 0.06;
            job.leave_last_word(Some(&mut found), &mut tail, None, &row_of("DE SP"));
            assert_eq!(tail.carried.is_some(), waits, "{took_s}");
            assert_eq!(found.tokens.len() < 5, waits, "{took_s}");
        }
        // the word began 4 s before the stretch: the text is due 4 s earlier
        let word = Carried {
            tokens: row_of("S"),
            times: vec![6.0],
            net: Vec::new(),
            raw: vec![(row_of("S")[0], 6.0)],
            full: Box::new(Tail::of(&[])),
            start_s: 6.0,
        };
        for (carried, due_s, is_made) in [
            (None, 3.0, true),
            (Some(word.clone()), 3.0, false),
            (Some(word), 10.0, true),
        ] {
            let mut job = job_inside_a_word(carried);
            job.rows = [625, 750];
            job.time = Some((Arc::new(Pace::new(false)), due_s));
            assert_eq!(
                job.in_time(|| Some(Reading::default())).is_some(),
                is_made,
                "{due_s}"
            );
        }
    }

    #[test]
    fn behind_a_filter_a_text_that_is_nearly_sure_stays_when_the_reading_is_less_likely() {
        let is_likely = |filter: Option<(f64, f64)>, p: f32, text: &str, found: &str| {
            by_hand_behind(filter, "TNX", p).is_likely(&row_of(text), &row_of(found))
        };
        let behind = Some((475.0, 725.0));
        assert!(!is_likely(behind, 0.96, "TNX", "TNU"));
        // the network hears what the context has put in its place
        assert!(is_likely(behind, 0.96, "TNU", "TNX"));
        assert!(is_likely(behind, 0.96, "TNX", " TNX "));
        // when it is less sure, or without a filter, the reading counts
        assert!(is_likely(behind, 0.93, "TNX", "TNU"));
        assert!(is_likely(None, 0.96, "TNX", "TNU"));
    }

    #[test]
    fn behind_a_filter_a_letter_that_the_text_before_has_taken_comes_once() {
        let sign = |s: &str, start_s: f64, end_s: f64| SecondChar {
            token: row_of(s)[0],
            start_s,
            end_s,
            wpm: 40.0,
            ..SecondChar::default()
        };
        let chars = vec![
            sign("O", 0.1, 0.4),
            sign("P", 0.5, 0.8),
            sign("E", 0.9, 0.93),
        ];
        // the network has written the text before until `own` (s); its job says that it ends at `told`
        let again = |filter: Option<(f64, f64)>, own: f64, told: f64| {
            let mut job = by_hand_behind(filter, "OPE", 0.9999);
            let until = |written_s: f64| Tail {
                written_s,
                ..Tail::of(&[])
            };
            job.before = until(own);
            job.known = OnceCell::from(until(told));
            let reading = Reading {
                chars: chars.clone(),
                class: 2,
                ..Reading::default()
            };
            let found = job.again(&row_of("OPE"), &reading);
            found.map(|(text, _)| decode(&text.tokens))
        };
        let behind = Some((475.0, 725.0));
        assert_eq!(again(behind, 0.0, 0.0).as_deref(), Some("OPE"));
        assert_eq!(again(behind, 0.0, 0.5).as_deref(), Some("PE"));
        assert_eq!(again(None, 0.0, 0.5).as_deref(), Some("PE"));
        // when the network itself has written it there, the text of the stretch is not that of the reading
        assert_eq!(again(behind, 0.5, 0.5), None);
        // and one that the text before has left comes back
        assert_eq!(again(behind, 0.5, 0.0).as_deref(), Some("OPE"));
    }

    #[test]
    fn behind_a_filter_a_silence_loses_no_space_and_cuts_no_sign() {
        // the last row stands for 2.75 s; a dot takes 60 ms
        let sign = |s: &str, start_s: f64, length: f64, starts_word: bool| SecondChar {
            token: row_of(s)[0],
            start_s,
            end_s: start_s + 0.06 * length,
            wpm: 20.0,
            starts_word,
            ..SecondChar::default()
        };
        let none = Tail::of(&[]);
        let part = |filter: Option<(f64, f64)>, more: &[SecondChar], spaced: bool| {
            let job = by_hand_behind(filter, "PA", 0.8);
            let mut chars = vec![sign("P", 0.4, 11.0, true), sign("A", 1.3, 5.0, false)];
            chars.extend(more);
            let (text, tail) = job.part(&chars, 0, &none, spaced);
            assert_eq!(tail.space, text.tokens.last() == Some(&SPACE));
            decode(&text.tokens)
        };
        let behind = Some((475.0, 725.0));
        // the context has put a space at the end, or the next word has begun in the sound of the clip
        assert_eq!(part(behind, &[], false), "PA");
        assert_eq!(part(behind, &[], true), "PA ");
        assert_eq!(part(None, &[], true), "PA");
        for (starts_word, want) in [(true, "PA "), (false, "PA")] {
            let next = sign("E", 2.6, 1.0, starts_word);
            for spaced in [false, true] {
                assert_eq!(part(behind, &[next], spaced), want);
                assert_eq!(part(None, &[next], spaced), "PA");
            }
        }
        // two dashes of a zero, and the start of the third one
        let zero = [sign("M", 2.0, 7.0, false), sign("T", 2.48, 3.0, false)];
        assert_eq!(part(behind, &zero, false), "PA");
        assert_eq!(part(None, &zero, false), "PAM");
        // a text in short parts has that care without a filter, too
        let mut job = by_hand_behind(None, "PA", 0.8);
        let known = [sign("P", 0.4, 11.0, true), sign("A", 1.3, 5.0, false)];
        for (parts, more, spaced, want) in [
            (false, &[][..], true, "PA"),
            (true, &[], true, "PA "),
            (false, &zero, false, "PAM"),
            (true, &zero, false, "PA"),
        ] {
            (job.parts, job.short) = (parts, parts);
            let (text, _) = job.part(&[&known, more].concat(), 0, &none, spaced);
            assert_eq!(decode(&text.tokens), want, "{parts} {spaced}");
        }
        // but there the reading counts, however likely it is
        assert!(job.with_care() && job.is_likely(&row_of("TNX"), &row_of("TNU")));
        // another sign comes after a longer gap
        let next = [sign("M", 2.0, 7.0, false), sign("T", 2.6, 3.0, false)];
        assert_eq!(part(behind, &next, false), "PAM");
    }

    #[test]
    fn a_channel_without_enough_sound_is_not_read() {
        let e = encode("E").unwrap()[0];
        let rows = [row(e, 0.6), row(BLANK, 1.0).repeat(94)].concat();
        let none = sound().stretch(&rows, 0, 94, End::Stream, &[]);
        assert!(none.clip.is_none() && none.read(&[e]).is_none());
        // the start of a channel: there is nothing before it
        let mut s = sound();
        s.push(&[0.1; 20_000], 600.0, None);
        let job = s.stretch(&rows, 0, 94, End::Stream, &[]);
        assert_eq!(job.clip.as_ref().map(|c| c.first), Some(0));
        assert_eq!(job.net.len(), 95 * VOCAB);
        let read = job.read(&[e]).unwrap();
        assert!(read.tokens.is_empty() && read.times.is_empty());
    }

    /// What a network writes for `text` keyed with `dot` steps of 2 ms: a letter inside a word `inner` dots after its end, the last letter
    /// of a word `last` dots after it, a space `space` dots after it.
    fn written_late(text: &str, dot: usize, late: [f64; 3]) -> Vec<Vec<f32>> {
        written_after(text, &keyed(text, dot).1, dot, late)
    }

    /// The same for a text whose marks begin and end at these steps.
    fn written_after(
        text: &str,
        marks: &[(usize, usize)],
        dot: usize,
        [inner, last, space]: [f64; 3],
    ) -> Vec<Vec<f32>> {
        let dot_s = dot as f64 / 500.0;
        let mut ends = marks.iter().map(|m| m.1 as f64 / 500.0);
        let over_s = marks[marks.len() - 1].1 as f64 / 500.0;
        let mut rows = vec![row(BLANK, 1.0); ((over_s + 1.0) / 0.016) as usize + 60];
        let tokens = encode(text).unwrap();
        let (mut end, mut free) = (0.0, 0);
        for (i, &t) in tokens.iter().enumerate() {
            let late = if t == SPACE {
                space
            } else {
                end = ends
                    .by_ref()
                    .take(morse::pattern(t).unwrap().len())
                    .last()
                    .unwrap();
                let ends_word = tokens.get(i + 1).is_none_or(|n| *n == SPACE);
                if ends_word {
                    last
                } else {
                    inner
                }
            };
            let j = ((end + late * dot_s - out_time(0)) / 0.016).round() as usize;
            let j = j.max(free);
            free = j + 2;
            rows[j] = row(t, 0.9);
        }
        rows
    }

    /// From 22 WPM up the network writes the last letter of a word only when the word is over: 6 to 7 dots after its end, not 3.
    #[test]
    fn the_last_letter_of_a_word_comes_once_although_the_network_writes_it_late() {
        let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC"]));
        let text = "TEST DE K1ABC";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let all = written_late(text, 25, [3.1, 6.5, 7.95]);
        for cut in gaps(&all) {
            // the network is sure of what comes after the border
            let mut rows = all.clone();
            for r in &mut rows[cut..] {
                *r = row(token(r), 0.99);
            }
            for short in [false, true] {
                let parts = texts_of(short, &reader, &sound, &rows, &[cut], End::Stream);
                assert_eq!(parts.concat(), text, "{parts:?}");
            }
        }
    }

    /// The gaps of a hand inside a word may be nearly as long as those between words, and the network writes a letter when it knows that the
    /// letter is over.
    #[test]
    fn a_letter_by_hand_comes_once_although_the_network_writes_it_late() {
        let cfg = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let reader = Arc::new(reader(cfg, &["K1ABC", "E71DX"]));
        let text = "K1ABC E71DX";
        let (key, marks) = keyed_by_hand(text);
        let sound = [sound_of(&key, 0.02, 21), audio("", 0.02)].concat();
        for late in [[3.1, 6.5, 7.95], [6.0, 7.0, 8.5], [7.0, 7.5, 9.0]] {
            let all = written_after(text, &marks, 25, late);
            for cut in gaps(&all) {
                for sure in [None, Some(0..cut), Some(cut..all.len()), Some(0..all.len())] {
                    let mut rows = all.clone();
                    for j in sure.clone().unwrap_or_default() {
                        rows[j] = row(token(&all[j]), 0.99);
                    }
                    for short in [false, true] {
                        let parts = texts_of(short, &reader, &sound, &rows, &[cut], End::Stream);
                        assert_eq!(parts.concat(), text, "{late:?} {cut} {sure:?} {parts:?}");
                    }
                }
            }
        }
    }

    /// A text of which the network is sure, cut by the silences in its rows: what is shown of it, the number of its transmissions, and
    /// what the channel keeps.
    fn cut_by_silences(
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
    ) -> (String, usize, Sound) {
        let at: Vec<usize> = (0..rows.len())
            .filter(|j| token(&rows[*j]) != BLANK)
            .collect();
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        if !sound.is_empty() {
            s.push(sound, 600.0, Some(0));
        }
        let (mut shown, mut from, mut parts) = (String::new(), at[0], 0);
        for (i, &j) in at.iter().enumerate() {
            let next = at.get(i + 1).copied().unwrap_or(rows.len());
            if next - j <= END_BLANK_FRAMES as usize && i + 1 < at.len() {
                continue;
            }
            let last = (j + END_BLANK_FRAMES as usize).min(rows.len() - 1);
            let part = rows[from..=last].concat();
            let network: Vec<u8> = super::written(&part, 0, 1.0)
                .iter()
                .map(|c| c.token)
                .collect();
            let job = s.stretch(&part, from as u64, last as u64, End::Silence, &[]);
            shown += &decode(&job.read(&network).map_or(network, |t| t.tokens));
            for (k, r) in rows[last + 1..next].iter().enumerate() {
                s.keep(r, (last + 1 + k) as u64);
            }
            (from, parts) = (next, parts + 1);
        }
        (shown, parts, s)
    }

    /// What a network that is sure writes for a slow station.
    fn written_slowly(text: &str, dot: usize) -> Vec<Vec<f32>> {
        let rows = written_late(text, dot, [3.1, 2.4, 7.8]);
        rows.iter().map(|r| row(token(r), 0.99)).collect()
    }

    /// At 17 WPM and less a long sign takes more than the 1.5 s that end a transmission.
    #[test]
    fn a_silence_inside_a_word_of_a_slow_station_doubles_no_letter() {
        let calls = ["W0EM", "K1ABC", "R7KBB"];
        let reader = Arc::new(reader(SecondConfig::default(), &calls));
        for (text, dot) in [("DE W0EM", 40), ("DE K1ABC", 40), ("DE R7KBB", 60)] {
            let (shown, parts, _) = cut_by_silences(&reader, &[], &written_slowly(text, dot));
            assert!(parts > 1);
            assert_eq!(shown, text);
        }
    }

    /// A hand waits before a word, and the network writes its first letter late, when a silence has ended the text before. With a reader of
    /// hands it comes after the silence, as the text before does not have it.
    #[test]
    fn a_letter_by_hand_is_not_lost_after_a_silence() {
        let cfg = SecondConfig {
            by_hand: true,
            ..SecondConfig::default()
        };
        let (words, dot) = (["K1ABC", "DL2XYZ"], 37);
        let reader = Arc::new(reader(cfg, &words));
        let [(mut key, mut marks), (key_after, marks_after)] = words.map(|w| keyed(w, dot));
        // sixteen dots from the end of the first word to the start of the second one
        key.resize(
            marks[marks.len() - 1].1 + 16 * dot - marks_after[0].0,
            false,
        );
        marks.extend(
            marks_after
                .iter()
                .map(|m| (m.0 + key.len(), m.1 + key.len())),
        );
        key.extend(key_after);
        let sound = [sound_of(&key, 0.02, 21), audio("", 0.02)].concat();
        let text = words.join(" ");
        let mut rows = written_after(&text, &marks, dot, [3.1, 4.0, 8.0]);
        let at: Vec<usize> = (0..rows.len())
            .filter(|j| token(&rows[*j]) != BLANK)
            .collect();
        // the network is sure of the first word; the first letter of the second one comes three dots later than the others
        for &j in &at[..6] {
            rows[j] = row(token(&rows[j]), 0.99);
        }
        rows.swap(at[6], at[6] + 3 * dot / 8);
        let (shown, parts, _) = cut_by_silences(&reader, &sound, &rows);
        assert_eq!((shown, parts), (text, 2));
    }

    /// The start of a callsign is no callsign that was heard, although a silence comes after it.
    #[test]
    fn a_callsign_with_a_silence_inside_counts_as_heard_when_it_is_over() {
        let calls = ["EA5AB", "EA5ABJ"];
        let reader = Arc::new(reader(SecondConfig::default(), &calls));
        let heard = |rows: &[Vec<f32>]| {
            let (_, parts, s) = cut_by_silences(&reader, &[], rows);
            assert!(parts > 1);
            calls.map(|c| s.heard.knows(&s.reader.calls, &encode(c).unwrap()))
        };
        assert_eq!(heard(&written_slowly("DE EA5ABJ K", 50)), [false, true]);
        // the space after a word that was over comes with the next transmission
        let mut rows = written_slowly("DE EA5AB", 50);
        rows.extend(vec![row(BLANK, 1.0); 100]);
        rows.push(row(SPACE, 0.99));
        rows.extend(written_slowly("CQ", 50));
        assert_eq!(heard(&rows), [true, false]);
    }

    /// The network writes the first sign of a callsign wrong and a space after it; the reading takes the space away.
    #[test]
    fn a_sign_before_a_wrong_space_comes_once() {
        for (text, wrong) in [("TEST DE K1ABC UR", "N"), ("TEST DE DL2XYZ UR", "N")] {
            let reader = Arc::new(reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]));
            let sound = [audio(text, 0.05), audio("", 0.05)].concat();
            let mut rows = written_late(text, 25, [3.1, 6.3, 7.9]);
            let at: Vec<usize> = (0..rows.len())
                .filter(|j| token(&rows[*j]) != BLANK)
                .collect();
            let (sign, next) = (at["TEST DE ".len()], at["TEST DE ".len() + 1]);
            rows[sign] = row(encode(wrong).unwrap()[0], 0.7);
            rows[sign + 5] = row(SPACE, 0.7);
            for r in &mut rows[sign + 6..] {
                *r = row(token(r), 0.99);
            }
            let parts = texts(
                &reader,
                &sound,
                &rows,
                &[(sign + 5 + next) / 2 + 1],
                End::Stream,
            );
            assert_eq!(parts.concat(), text, "{parts:?}");
        }
    }

    /// The network writes a space and nothing else for 1.5 s, while a callsign is sent: nobody reads that stretch.
    #[test]
    fn what_was_sent_after_a_lonely_space_is_read_with_the_next_stretch() {
        let (text, dot) = ("DL2ITA DL2ITA 5NN", 17);
        let sound = [sound_of(&keyed(text, dot).0, 0.05, 21), audio("", 0.05)].concat();
        let reader = Arc::new(reader(SecondConfig::default(), &["DL2ITA"]));
        let mut rows = written_late(text, dot, [3.1, 6.3, 7.9]);
        for r in &mut rows {
            *r = row(token(r), 0.7);
        }
        let at: Vec<usize> = (0..rows.len())
            .filter(|j| token(&rows[*j]) != BLANK)
            .collect();
        for &j in &at[..7] {
            rows[j] = row(BLANK, 1.0);
        }
        rows[at[0]] = row(SPACE, 0.7);
        let mut s = Sound::new(reader, HeardCalls::default(), 1.0);
        s.push(&sound, 600.0, Some(0));
        let mut read = |from: usize, to: usize, end: End| {
            let next = s.next as usize;
            for (j, r) in rows.iter().enumerate().take(from).skip(next) {
                s.keep(r, j as u64);
            }
            let job = s.stretch(&rows[from..=to].concat(), from as u64, to as u64, end, &[]);
            job.read(&[]).map(|t| decode(&t.tokens))
        };
        assert_eq!(read(at[0], at[0] + 94, End::Silence), None);
        assert_eq!(
            read(at[7], rows.len() - 1, End::Stream).as_deref(),
            Some(text)
        );
    }

    /// [`joining`] with the rule for a callsign with a stroke that was written apart (T67.81), or without it.
    fn stroking(strokes: bool, calls: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(joining(true, calls, calls)).unwrap();
        r.cfg.strokes = strokes;
        Arc::new(r)
    }

    /// The list has a callsign only without its stroke: the reading ends the word at the callsign that it knows and writes the rest as a word of its own. The rule
    /// joins them, also over the border of two texts.
    #[test]
    fn a_stroke_that_the_reading_writes_apart_is_put_back_to_its_callsign() {
        let text = "K DE SP9XYZ/P K";
        let apart = "K DE SP9XYZ /P K";
        let sound = [audio(text, 0.03), audio("", 0.03)].concat();
        let rows = written(text);
        let [on, off] = [true, false].map(|on| stroking(on, &["SP9XYZ"]));
        let listed = stroking(false, &["SP9XYZ", "SP9XYZ/P"]);
        let read = |r: &Arc<SecondReader>, cuts: &[usize]| {
            let texts = overs_of(r, &sound, &rows, cuts);
            texts.iter().map(|t| t.0.as_str()).collect::<String>()
        };
        assert_eq!(read(&off, &[]), apart);
        assert_eq!(read(&on, &[]), text);
        assert_eq!(read(&listed, &[]), text);
        let mut joined = 0;
        for cut in gaps(&rows) {
            let [had, has] = [&off, &on].map(|r| read(r, &[cut]));
            // only spaces change, and none is new
            assert_eq!(has.replace(' ', ""), had.replace(' ', ""), "{cut}");
            assert!(has == text || has == had, "{cut}: {has}");
            joined += usize::from(had == apart && has == text);
        }
        assert!(joined > 5, "{joined}");
    }

    /// The network writes the space itself: wherever the two texts are cut, the space goes unless it was given to the screen before the other word came.
    #[test]
    fn a_stroke_is_joined_over_the_border_of_two_texts() {
        let calls = ["SP9XYZ"];
        let [on, off] = [true, false].map(|on| stroking(on, &calls));
        for (apart, whole) in [
            ("K DE SP9XYZ /P K", "K DE SP9XYZ/P K"),
            ("K DE DL/ SP9XYZ K", "K DE DL/SP9XYZ K"),
        ] {
            for gap_s in [0.9, 1.3] {
                let words: Vec<(f64, &str)> = apart.split(' ').map(|w| (gap_s, w)).collect();
                let rows = typed_by(&words);
                assert_eq!(whole_of(&off, &rows, &[]), apart);
                assert_eq!(whole_of(&on, &rows, &[]), whole, "{gap_s}");
                // the space beside the stroke, as the sign of the rows
                let inside = apart.find(" /").or_else(|| apart.find("/ ").map(|k| k + 1));
                let inside = inside.unwrap();
                for (i, cut) in gaps(&rows).into_iter().enumerate() {
                    assert_eq!(whole_of(&off, &rows, &[cut]), apart);
                    // behind the space, and before the last sign of the word behind it
                    let is_given =
                        (inside..inside + if apart.contains("/P") { 2 } else { 6 }).contains(&i);
                    let want = if is_given { apart } else { whole };
                    assert_eq!(whole_of(&on, &rows, &[cut]), want, "{gap_s} {i}");
                }
            }
            // over 1.9 s a silence has ended the transmission between them, after the network had written the space: it is on the screen and stays
            let words: Vec<(f64, &str)> = apart.split(' ').map(|w| (1.9, w)).collect();
            assert_eq!(whole_of(&on, &typed_by(&words), &[]), apart);
        }
    }

    /// With many channels, in a contest and without the rule for the callsigns of a slow hand nothing is joined.
    #[test]
    fn a_stroke_is_joined_in_a_conversation_with_one_station_alone() {
        let calls = ["SP9XYZ"];
        let rows = typed_by(&[(0.0, "DE"), (0.9, "SP9XYZ"), (0.9, "/P"), (0.9, "K")]);
        let on = stroking(true, &calls);
        for (many, want) in [(false, "DE SP9XYZ/P K"), (true, "DE SP9XYZ /P K")] {
            let mut s = Sound::new(Arc::clone(&on), HeardCalls::default(), 1.0);
            s.in_segments(true);
            s.in_parts(true);
            s.one_of_many(many);
            let texts = overs_with(s, &rows, &[]);
            let text: String = texts.iter().map(|t| t.0.as_str()).collect();
            assert_eq!(text, want, "{many}");
        }
        let with = |change: &dyn Fn(&mut SecondReader)| {
            let mut r = Arc::into_inner(stroking(true, &calls)).unwrap();
            change(&mut r);
            whole_of(&Arc::new(r), &rows, &[])
        };
        // a contest has no words of a conversation
        assert_eq!(with(&|r| r.talk = None), "DE SP9XYZ /P K");
        assert_eq!(with(&|r| r.cfg.by_hand = false), "DE SP9XYZ /P K");
        assert_eq!(with(&|r| r.cfg.slow_calls = false), "DE SP9XYZ /P K");
        assert!(SecondConfig::talk().strokes && !SecondConfig::default().strokes);
    }

    /// The joined callsign is not one that the conversation has given: it has given the one without the stroke, as without the rule.
    #[test]
    fn a_joined_stroke_changes_nothing_of_what_the_conversation_has_given() {
        let calls = ["SP9XYZ"];
        let [on, off] = [true, false].map(|on| stroking(on, &calls));
        let words = ["DE", "SP9XYZ", "/P", "SP9XYS", "K"];
        let rows = typed_by(&words.map(|w| (0.9, w)));
        assert_eq!(whole_of(&off, &rows, &[]), "DE SP9XYZ /P SP9XYZ K");
        assert_eq!(whole_of(&on, &rows, &[]), "DE SP9XYZ/P SP9XYZ K");
    }

    /// [`overs_of`] with what each stretch tells the next one about its end. A stretch whose number is in `unread` is not read a second time.
    fn tails_of(
        reader: &Arc<SecondReader>,
        sound: &[f32],
        rows: &[Vec<f32>],
        cuts: &[usize],
        unread: &[usize],
    ) -> Vec<(String, Tail)> {
        let mut s = Sound::new(Arc::clone(reader), HeardCalls::default(), 1.0);
        s.in_segments(true);
        s.in_parts(true);
        s.push(sound, 600.0, Some(0));
        let mut tails = Vec::new();
        let texts = overs_by(s, rows, cuts, |k, job, network| {
            job.choose_tongue();
            let reading = (!unread.contains(&k))
                .then(|| job.reading(network))
                .flatten();
            let (told, tail) = job.outcome(network, reading);
            tails.push(tail.clone());
            job.tell((told, tail))
        });
        texts.into_iter().map(|t| t.0).zip(tails).collect()
    }

    /// The place to cut `rows` right before the `n`th row (from 0) that has the letter `c`.
    fn cut_before(rows: &[Vec<f32>], c: &str, n: usize) -> usize {
        let t = encode(c).unwrap()[0];
        let at = (0..rows.len()).filter(|j| token(&rows[*j]) == t).nth(n);
        let at = at.unwrap();
        gaps(rows).into_iter().rfind(|g| *g <= at).unwrap()
    }

    /// The callsigns of no list that a text end has noted, with their readings and whether the network has written one.
    fn noted(tail: &Tail) -> Vec<(String, u32, bool)> {
        let all = tail.own.iter();
        all.map(|o| (decode(&o.word), o.reads, o.net)).collect()
    }

    /// The text of the stretches, without the spaces at the ends.
    fn joined_text(stretches: &[(String, Tail)]) -> String {
        let all: String = stretches.iter().map(|x| x.0.as_str()).collect();
        all.trim().to_string()
    }

    /// T67.79 and T67.65: a callsign of no list that a border cuts waits. The stretch that it leaves notes no piece of it, and the next one reads it whole: it
    /// counts once, and the network has written it, although each of its two texts has only a piece.
    #[test]
    fn a_callsign_of_no_list_that_waits_is_noted_once_and_whole() {
        let text = "K DE SP9XYZ K";
        let sound = [audio(text, 0.03), audio("", 0.03)].concat();
        let rows = written(text);
        let reader = noting(true, &["K1ABC"], &[]);
        for (letter, piece) in [("Y", "SP9X"), ("Z", "SP9XY")] {
            let cut = cut_before(&rows, letter, 0);
            let got = tails_of(&reader, &sound, &rows, &[cut], &[]);
            assert_eq!(got.len(), 2, "{got:?}");
            // the piece has the form of a callsign, and would be noted if it did not wait
            assert!(super::super::calls::has_form(&row_of(piece)));
            assert!(got[0].1.carried.is_some(), "{letter}: {}", got[0].0);
            assert_eq!(noted(&got[0].1), [], "{letter}");
            assert_eq!(got[0].0.trim(), "K DE", "{letter}");
            assert_eq!(got[1].0.trim(), "SP9XYZ K", "{letter}");
            assert_eq!(
                noted(&got[1].1),
                [("SP9XYZ".to_string(), 1, true)],
                "{letter}"
            );
        }
    }

    /// T67.79 and T67.65: nobody reads the word again. It comes as it was read, and it is noted only when the network is sure of the stretch that brings it.
    #[test]
    fn a_word_that_nobody_reads_again_is_noted_only_when_the_network_is_sure() {
        let text = "K DE SP9XYZ K";
        let sound = [audio(text, 0.03), audio("", 0.03)].concat();
        let reader = noting(true, &["K1ABC"], &[]);
        let unsure = written(text);
        let cut = cut_before(&unsure, "Y", 0);
        for (sure, want) in [
            (false, vec![]),
            (true, vec![("SP9XYZ".to_string(), 1, true)]),
        ] {
            let mut rows = unsure.clone();
            if sure {
                for r in rows.iter_mut().skip(cut) {
                    *r = row(token(r), 0.99);
                }
            }
            let got = tails_of(&reader, &sound, &rows, &[cut], &[1]);
            assert!(got[0].1.carried.is_some(), "{sure}: {}", got[0].0);
            assert_eq!(noted(&got[0].1), [], "{sure}");
            assert_eq!(joined_text(&got), text, "{sure}");
            assert_eq!(noted(&got[1].1), want, "{sure}");
        }
    }

    /// A gap at which the rows were cut, and the texts and ends of the two stretches.
    type Cut = (usize, Vec<(String, Tail)>);

    /// The texts of `text` as the network writes it, read once whole and once cut at every gap, with what the first stretch leaves waiting. `change` = without
    /// the rule for the word that waits.
    fn cut_everywhere(reader: &Arc<SecondReader>, text: &str) -> (String, Vec<Cut>) {
        let sound = [audio(text, 0.03), audio("", 0.03)].concat();
        let rows = written(text);
        let whole = joined_text(&tails_of(reader, &sound, &rows, &[], &[]));
        let cut = gaps(&rows).into_iter();
        let all = cut.map(|c| (c, tails_of(reader, &sound, &rows, &[c], &[])));
        (whole, all.collect())
    }

    /// The reader of [`stroking`] without the rule for the word that waits (T67.79).
    fn without_waiting(calls: &[&str]) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(stroking(true, calls)).unwrap();
        r.cfg.carry_s = 0.0;
        Arc::new(r)
    }

    /// What T67.79 and T67.81 must hold together when `text` is cut anywhere: only spaces differ from the whole reading; the callsign `call` comes once; and
    /// the reading is the whole one or that without the word that waits, which differs from it only where the space beside the stroke was already given to the
    /// screen. Where the word that waits starts with `first`, the stretch that brings it has the joined word. Gives how often that happened.
    fn waits_and_joins(text: &str, call: &str, first: char, before: &str, brings: &str) -> usize {
        let calls = ["SP9XYZ"];
        let (whole, on) = cut_everywhere(&stroking(true, &calls), text);
        let (same, off) = cut_everywhere(&without_waiting(&calls), text);
        assert_eq!(whole, same);
        assert_eq!(whole, format!("{before} {brings}"));
        let mut waited = 0;
        for ((cut, got), (_, had)) in on.iter().zip(&off) {
            let [all, had] = [got, had].map(|x| joined_text(x));
            assert_eq!(all.replace(' ', ""), whole.replace(' ', ""), "{cut}: {all}");
            assert_eq!(all.matches(call).count(), 1, "{cut}: {all}");
            assert!(all == whole || all == had, "{cut}: {all} | {had}");
            let is_it = |c: &Carried| decode(&c.tokens).trim().starts_with(first);
            if got[0].1.carried.as_ref().is_some_and(is_it) {
                waited += 1;
                assert_eq!(got[0].0.trim(), before, "{cut}");
                assert_eq!(got[1].0.trim(), brings, "{cut}");
            }
        }
        waited
    }

    /// T67.79 and T67.81: the callsign waits at a border, and the next stretch goes on with the stroke behind it: one word, once.
    #[test]
    fn a_callsign_that_waits_is_joined_with_the_stroke_that_follows_it() {
        for text in ["K DE SP9XYZ /P K", "K DE SP9XYZ/P K"] {
            let n = waits_and_joins(text, "SP9XYZ", 'S', "K DE", "SP9XYZ/P K");
            assert!(n >= 5, "{text}: {n}");
        }
    }

    /// The same when the prefix waits and the callsign follows it.
    #[test]
    fn a_prefix_that_waits_is_joined_with_the_callsign_that_follows_it() {
        for text in ["K DE EA8/ SP9XYZ K", "K DE EA8/SP9XYZ K"] {
            let n = waits_and_joins(text, "SP9XYZ", 'E', "K DE", "EA8/SP9XYZ K");
            assert!(n >= 3, "{text}: {n}");
        }
    }

    /// The reader of [`noting`] with the callsigns of the list of the program: those that `MASTER.SCP` has and the list of ordinary traffic `active` says
    /// nobody heard (`* 0`) are left out of its tree, as the engine does (T67.70).
    fn with_book(scp: &[&str], active: &str) -> Arc<SecondReader> {
        let list = cw_lang::ActiveCalls::from_bytes(active.as_bytes()).unwrap();
        let book = cw_lang::CallBook::from_calls(scp.iter().map(|c| c.to_string())).joined(&list);
        let book = book.expected();
        let weights = book.weights().unwrap();
        let tree = super::super::CallTree::with_weights(book.iter().zip(weights.iter().copied()));
        let mut r = Arc::into_inner(noting(true, &["K1ABC"], &[])).unwrap();
        r.calls = Arc::new(tree.with_active(book.active()));
        Arc::new(r)
    }

    /// T67.70 and T67.65: a callsign that only `MASTER.SCP` has, with `* 0`, is one of no list and counts as given once it was read twice; one with a
    /// weight is not noted.
    #[test]
    fn a_callsign_that_nobody_heard_is_noted_as_one_of_no_list() {
        let reader = with_book(&["K1ABC", "SP9XYZ"], "* 0\nK1ABC 3\n");
        let text = "DE SP9XYZ SP9XYZ K1ABC K1ABC K";
        let rows = sure(text);
        let tail = told_of(true, &reader, &[], &rows, &[], End::Stream).1;
        assert_eq!(noted(&tail), [("SP9XYZ".to_string(), 2, true)]);
        assert_eq!(used_after(&reader, &[Ok(text)], |_| {}), ["SP9XYZ"]);
        // with a weight for the callsigns that are not in the list it is on the list
        let reader = with_book(&["K1ABC", "SP9XYZ"], "* 1\nK1ABC 3\n");
        let tail = told_of(true, &reader, &[], &rows, &[], End::Stream).1;
        assert_eq!(noted(&tail), []);
        assert!(used_after(&reader, &[Ok(text)], |_| {}).is_empty());
    }

    /// A conversation in parts, with the rule for the key that is still heard or without it (T67.79), and the callsigns of a slow hand (T67.74).
    fn hearing_the_key(keyed: bool, slow_calls: bool) -> Arc<SecondReader> {
        let mut r = Arc::into_inner(joining(slow_calls, &["SP9XYZ"], &["SP9XYZ"])).unwrap();
        r.cfg.keyed = keyed;
        Arc::new(r)
    }

    /// The number of transmissions of a context that reads these rows, the key heard at each of them, and their texts together.
    fn in_context(reader: Arc<SecondReader>, rows: &[Vec<f32>]) -> (usize, String) {
        let mut buf = crate::context::ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .rolling(true)
            .second(reader, HeardCalls::default(), 1.0)
            .in_parts(true)
            .inline(true);
        let (mut revs, mut blanks) = (Vec::new(), 0);
        for (j, r) in (0u64..).zip(rows) {
            blanks = if token(r) == BLANK { blanks + 1 } else { 0 };
            buf.heard_key(0);
            buf.frame(j, r, blanks);
            buf.take(&mut revs);
        }
        buf.finish();
        let mut txs = Vec::new();
        buf.take_transmissions(&mut txs);
        let text: String = txs.iter().map(|t| t.text.as_str()).collect();
        (txs.len(), text.trim().to_string())
    }

    /// T67.79 and T67.74: a slow hand pauses for 1.6 s inside its callsign while the key is still heard: one transmission, and the callsign is put together
    /// once inside its text.
    #[test]
    fn a_pause_in_a_callsign_while_the_key_is_heard_keeps_one_transmission() {
        let blank = |n: usize| vec![row(BLANK, 1.0); n];
        // 100 rows without a character (1.6 s) between the two pieces
        let mut rows = typed_by(&[(0.0, "K"), (0.9, "DE"), (0.9, "SP")]);
        rows.truncate(rows.len() - 60);
        rows.extend(blank(100));
        rows.push(row(SPACE, 0.99));
        rows.extend(typed_by(&[(0.0, "9XYZ"), (0.9, "K")]).split_off(40));
        let [usual, most] = [END_BLANK_FRAMES, crate::context::KEYED_BLANK_FRAMES];
        assert!((usual + 1..most).contains(&100), "{usual} {most}");
        let whole = "K DE SP9XYZ K".to_string();
        let got = in_context(hearing_the_key(true, true), &rows);
        assert_eq!(got, (1, whole.clone()));
        assert_eq!(got.1.matches("SP9XYZ").count(), 1);
        // without the rule of the key the pause ends the transmission
        assert_eq!(in_context(hearing_the_key(false, true), &rows).0, 2);
        // and without the rule of a slow hand the callsign stays apart
        let got = in_context(hearing_the_key(true, false), &rows);
        assert_eq!(got, (1, "K DE SP 9XYZ K".to_string()));
    }
}
